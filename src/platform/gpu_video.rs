//! Experimental GPU-native video: mpv renders into Vulkan-exported textures that GPUI samples.
//!
//! Opt-in with `GPUTUBE_GPU_VIDEO=1`. The render thread owns an offscreen EGL/OpenGL context
//! (the same physical GPU as GPUI's Vulkan renderer), imports two Vulkan image allocations as
//! OpenGL memory objects, renders libmpv into the attached framebuffers, and hands slots to the
//! UI thread through a small state machine. The native X11/Wayland windows remain the fallback.

use super::GpuFallback;
use crate::platform::VideoHost;
use crate::platform::libmpv::{GL_RGBA8, LibMpv, RENDER_UPDATE_FRAME, VideoParams};
use gpui::{
    Bounds, GpuTextureFactory, GpuTextureFree, GpuTextureId, Pixels, UnregisteredGpuTexture,
    Window, fill,
};
use libloading::Library;
use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::os::fd::{IntoRawFd, OwnedFd};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

type EglDisplay = *mut c_void;
type EglConfig = *mut c_void;
type EglContext = *mut c_void;
type EglSurface = *mut c_void;

const EGL_PLATFORM_DEVICE_EXT: u32 = 0x313F;
const EGL_OPENGL_API: u32 = 0x30A2;
const EGL_CONTEXT_MAJOR_VERSION: c_int = 0x3098;
const EGL_CONTEXT_MINOR_VERSION: c_int = 0x30FB;
const EGL_CONTEXT_OPENGL_PROFILE_MASK: c_int = 0x30FD;
const EGL_CONTEXT_OPENGL_CORE_PROFILE_BIT: c_int = 0x0001;
const EGL_NONE: c_int = 0x3038;
const EGL_DRM_RENDER_NODE_FILE_EXT: c_int = 0x3377;
const EGL_DEVICE_UUID_EXT: c_int = 0x335C;

type Gluint = c_uint;
type Glint = c_int;
type Glsizei = c_int;
type Glenum = c_uint;

const GL_TEXTURE_2D: Glenum = 0x0DE1;
const GL_TEXTURE_TILING_EXT: Glenum = 0x9580;
const GL_OPTIMAL_TILING_EXT: Glint = 0x9584;
const GL_FRAMEBUFFER: Glenum = 0x8D40;
const GL_COLOR_ATTACHMENT0: Glenum = 0x8CE0;
const GL_FRAMEBUFFER_COMPLETE: Glenum = 0x8CD5;
const GL_HANDLE_TYPE_OPAQUE_FD_EXT: Glenum = 0x9586;
const GL_LAYOUT_GENERAL_EXT: Glenum = 0x958D;
const GL_RENDERER: Glenum = 0x1F01;

type GlCreateMemoryObjects = unsafe extern "C" fn(Glsizei, *mut Gluint);
type GlImportMemoryFd = unsafe extern "C" fn(Gluint, u64, Glenum, Glint);
type GlTextureStorageMem2D =
    unsafe extern "C" fn(Gluint, Glsizei, Glint, Glsizei, Glsizei, Gluint, u64);
type GlDeleteMemoryObjects = unsafe extern "C" fn(Glsizei, *const Gluint);
type GlCreateTextures = unsafe extern "C" fn(Glenum, Glsizei, *mut Gluint);
type GlDeleteTextures = unsafe extern "C" fn(Glsizei, *const Gluint);
type GlBindTexture = unsafe extern "C" fn(Glenum, Gluint);
type GlTexParameteri = unsafe extern "C" fn(Glenum, Glenum, Glint);
type GlCreateFramebuffers = unsafe extern "C" fn(Glsizei, *mut Gluint);
type GlDeleteFramebuffers = unsafe extern "C" fn(Glsizei, *const Gluint);
type GlBindFramebuffer = unsafe extern "C" fn(Glenum, Gluint);
type GlFramebufferTexture2D = unsafe extern "C" fn(Glenum, Glenum, Glenum, Gluint, Glint);
type GlCheckFramebufferStatus = unsafe extern "C" fn(Glenum) -> Glenum;
type GlFinish = unsafe extern "C" fn();
type GlGetError = unsafe extern "C" fn() -> Glenum;
type GlGetString = unsafe extern "C" fn(Glenum) -> *const u8;
type GlGenSemaphores = unsafe extern "C" fn(Glsizei, *mut Gluint);
type GlDeleteSemaphores = unsafe extern "C" fn(Glsizei, *const Gluint);
type GlImportSemaphoreFd = unsafe extern "C" fn(Gluint, Glenum, Glint);
type GlSemaphoreOp =
    unsafe extern "C" fn(Gluint, Gluint, *const Gluint, Gluint, *const Gluint, *const Glenum);
type GlFlush = unsafe extern "C" fn();

struct Gl {
    create_memory_objects: GlCreateMemoryObjects,
    import_memory_fd: GlImportMemoryFd,
    texture_storage_mem_2d: GlTextureStorageMem2D,
    delete_memory_objects: GlDeleteMemoryObjects,
    create_textures: GlCreateTextures,
    delete_textures: GlDeleteTextures,
    bind_texture: GlBindTexture,
    tex_parameter_i: GlTexParameteri,
    create_framebuffers: GlCreateFramebuffers,
    delete_framebuffers: GlDeleteFramebuffers,
    bind_framebuffer: GlBindFramebuffer,
    framebuffer_texture_2d: GlFramebufferTexture2D,
    check_framebuffer_status: GlCheckFramebufferStatus,
    finish: GlFinish,
    get_error: GlGetError,
    get_string: GlGetString,
    gen_semaphores: GlGenSemaphores,
    delete_semaphores: GlDeleteSemaphores,
    import_semaphore_fd: GlImportSemaphoreFd,
    signal_semaphore: GlSemaphoreOp,
    flush: GlFlush,
}

struct Egl {
    _lib: Library,
    // Outlives every libmpv context on this render thread.
    render_node: Option<std::fs::File>,
    get_proc_address: unsafe extern "C" fn(*const c_char) -> *mut c_void,
    make_current: unsafe extern "C" fn(EglDisplay, EglSurface, EglSurface, EglContext) -> u32,
    destroy_context: unsafe extern "C" fn(EglDisplay, EglContext) -> u32,
    display: EglDisplay,
    context: EglContext,
    gl: Gl,
    renderer: String,
}

// SAFETY: EGL/GL handles are owned by the render thread after construction and are only used
// there; the function pointers and loaded library are immutable.
unsafe impl Send for Egl {}
unsafe impl Sync for Egl {}

struct ProcAddr(unsafe extern "C" fn(*const c_char) -> *mut c_void);

unsafe extern "C" fn get_proc_address(ctx: *mut c_void, name: *const c_char) -> *mut c_void {
    // SAFETY: `ctx` points at the live `ProcAddr` owned by the render thread for the lifetime of
    // libmpv's render context.
    let addr = unsafe { &*(ctx as *const ProcAddr) };
    unsafe { (addr.0)(name) }
}

fn drain_gl_errors(gl: &Gl) {
    unsafe {
        for _ in 0..8 {
            if (gl.get_error)() == 0 {
                break;
            }
        }
    }
}

fn gl_error_string(code: Glenum) -> String {
    format!("0x{code:04x}")
}

// Ask the selected EGL device for its own render node. Never guess renderD128
// on multi-GPU systems. Missing extension or permission keeps the copy path.
unsafe fn open_render_node(
    device: *mut c_void,
    query: *mut c_void,
) -> Option<std::fs::File> {
    use std::os::unix::ffi::OsStrExt;
    if query.is_null() {
        return None;
    }
    // SAFETY: the caller resolves eglQueryDeviceStringEXT and supplies a live EGLDevice.
    let query: unsafe extern "C" fn(*mut c_void, c_int) -> *const c_char =
        unsafe { std::mem::transmute(query) };
    let path = unsafe { query(device, EGL_DRM_RENDER_NODE_FILE_EXT) };
    if path.is_null() {
        return None;
    }
    // EGL owns the returned NUL-terminated device name.
    let bytes = unsafe { CStr::from_ptr(path) }.to_bytes();
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(std::ffi::OsStr::from_bytes(bytes))
        .ok()
}

impl Egl {
    fn load(expected_uuid: Option<[u8; 16]>) -> Result<Self, String> {
        unsafe {
            let lib = Library::new("libEGL.so.1").map_err(|e| format!("libEGL: {e}"))?;
            let get_proc_address: unsafe extern "C" fn(*const c_char) -> *mut c_void = *lib
                .get(b"eglGetProcAddress\0")
                .map_err(|e| format!("eglGetProcAddress: {e}"))?;
            let initialize: unsafe extern "C" fn(EglDisplay, *mut c_int, *mut c_int) -> u32 = *lib
                .get(b"eglInitialize\0")
                .map_err(|e| format!("eglInitialize: {e}"))?;
            let bind_api: unsafe extern "C" fn(u32) -> u32 = *lib
                .get(b"eglBindAPI\0")
                .map_err(|e| format!("eglBindAPI: {e}"))?;
            let create_context: unsafe extern "C" fn(
                EglDisplay,
                EglConfig,
                EglContext,
                *const c_int,
            ) -> EglContext = *lib
                .get(b"eglCreateContext\0")
                .map_err(|e| format!("eglCreateContext: {e}"))?;
            let make_current: unsafe extern "C" fn(
                EglDisplay,
                EglSurface,
                EglSurface,
                EglContext,
            ) -> u32 = *lib
                .get(b"eglMakeCurrent\0")
                .map_err(|e| format!("eglMakeCurrent: {e}"))?;
            let destroy_context: unsafe extern "C" fn(EglDisplay, EglContext) -> u32 = *lib
                .get(b"eglDestroyContext\0")
                .map_err(|e| format!("eglDestroyContext: {e}"))?;

            let query_devices_ptr = get_proc_address(c"eglQueryDevicesEXT".as_ptr());
            let get_display_ptr = get_proc_address(c"eglGetPlatformDisplayEXT".as_ptr());
            if query_devices_ptr.is_null() || get_display_ptr.is_null() {
                return Err("EGL device platform extension is unavailable".into());
            }
            let query_devices: unsafe extern "C" fn(c_int, *mut *mut c_void, *mut c_int) -> u32 =
                std::mem::transmute(query_devices_ptr);
            let get_platform_display: unsafe extern "C" fn(
                u32,
                *mut c_void,
                *const c_int,
            ) -> EglDisplay = std::mem::transmute(get_display_ptr);
            let query_binary_ptr = get_proc_address(c"eglQueryDeviceBinaryEXT".as_ptr());
            let query_binary: Option<
                unsafe extern "C" fn(*mut c_void, c_int, c_int, *mut c_void, *mut c_int) -> u32,
            > = if query_binary_ptr.is_null() {
                None
            } else {
                Some(std::mem::transmute(query_binary_ptr))
            };

            let mut devices = [std::ptr::null_mut(); 8];
            let mut count = 0;
            if query_devices(devices.len() as c_int, devices.as_mut_ptr(), &mut count) == 0
                || count == 0
            {
                return Err("no EGL devices".into());
            }
            count = count.min(devices.len() as c_int);
            let mut render_node = None;
            let mut display = std::ptr::null_mut();
            for device in devices.iter().take(count as usize) {
                if let Some(expected) = expected_uuid {
                    let Some(query_binary) = query_binary else {
                        return Err("EGL device UUID query is unavailable".into());
                    };
                    let mut uuid = [0u8; 16];
                    let mut size = 0;
                    let ok = query_binary(
                        *device,
                        EGL_DEVICE_UUID_EXT,
                        uuid.len() as c_int,
                        uuid.as_mut_ptr().cast(),
                        &mut size,
                    );
                    if ok == 0 || size != uuid.len() as c_int || uuid != expected {
                        continue;
                    }
                }
                let candidate =
                    get_platform_display(EGL_PLATFORM_DEVICE_EXT, *device, std::ptr::null());
                if candidate.is_null() {
                    continue;
                }
                let (mut major, mut minor) = (0, 0);
                if initialize(candidate, &mut major, &mut minor) != 0 {
                    display = candidate;
                    render_node = open_render_node(
                        *device,
                        get_proc_address(c"eglQueryDeviceStringEXT".as_ptr()),
                    );
                    break;
                }
            }
            if display.is_null() {
                return Err(match expected_uuid {
                    Some(_) => "no EGL device matches the Vulkan adapter".into(),
                    None => "no EGL device initialized".into(),
                });
            }
            if bind_api(EGL_OPENGL_API) == 0 {
                return Err("EGL desktop OpenGL API unavailable".into());
            }
            let mut context = std::ptr::null_mut();
            for (major, minor) in [(4, 5), (3, 3)] {
                let attrs = [
                    EGL_CONTEXT_MAJOR_VERSION,
                    major,
                    EGL_CONTEXT_MINOR_VERSION,
                    minor,
                    EGL_CONTEXT_OPENGL_PROFILE_MASK,
                    EGL_CONTEXT_OPENGL_CORE_PROFILE_BIT,
                    EGL_NONE,
                ];
                context = create_context(
                    display,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    attrs.as_ptr(),
                );
                if !context.is_null() {
                    break;
                }
            }
            if context.is_null() {
                return Err("no OpenGL 4.5/3.3 core EGL context".into());
            }
            if make_current(display, std::ptr::null_mut(), std::ptr::null_mut(), context) == 0 {
                destroy_context(display, context);
                return Err("eglMakeCurrent failed".into());
            }

            let proc = |name: &str| -> Result<*mut c_void, String> {
                let name = CString::new(name).map_err(|e| e.to_string())?;
                let ptr = get_proc_address(name.as_ptr());
                if ptr.is_null() {
                    Err(format!("missing OpenGL symbol {}", name.to_string_lossy()))
                } else {
                    Ok(ptr)
                }
            };
            macro_rules! glfn {
                ($name:literal, $ty:ty) => {{
                    let ptr = proc($name)?;
                    std::mem::transmute::<*mut c_void, $ty>(ptr)
                }};
            }
            let gl = Gl {
                create_memory_objects: glfn!("glCreateMemoryObjectsEXT", GlCreateMemoryObjects),
                import_memory_fd: glfn!("glImportMemoryFdEXT", GlImportMemoryFd),
                texture_storage_mem_2d: glfn!("glTextureStorageMem2DEXT", GlTextureStorageMem2D),
                delete_memory_objects: glfn!("glDeleteMemoryObjectsEXT", GlDeleteMemoryObjects),
                create_textures: glfn!("glCreateTextures", GlCreateTextures),
                delete_textures: glfn!("glDeleteTextures", GlDeleteTextures),
                bind_texture: glfn!("glBindTexture", GlBindTexture),
                tex_parameter_i: glfn!("glTexParameteri", GlTexParameteri),
                create_framebuffers: glfn!("glCreateFramebuffers", GlCreateFramebuffers),
                delete_framebuffers: glfn!("glDeleteFramebuffers", GlDeleteFramebuffers),
                bind_framebuffer: glfn!("glBindFramebuffer", GlBindFramebuffer),
                framebuffer_texture_2d: glfn!("glFramebufferTexture2D", GlFramebufferTexture2D),
                check_framebuffer_status: glfn!(
                    "glCheckFramebufferStatus",
                    GlCheckFramebufferStatus
                ),
                finish: glfn!("glFinish", GlFinish),
                get_error: glfn!("glGetError", GlGetError),
                get_string: glfn!("glGetString", GlGetString),
                gen_semaphores: glfn!("glGenSemaphoresEXT", GlGenSemaphores),
                delete_semaphores: glfn!("glDeleteSemaphoresEXT", GlDeleteSemaphores),
                import_semaphore_fd: glfn!("glImportSemaphoreFdEXT", GlImportSemaphoreFd),
                signal_semaphore: glfn!("glSignalSemaphoreEXT", GlSemaphoreOp),
                flush: glfn!("glFlush", GlFlush),
            };
            drain_gl_errors(&gl);
            let renderer_ptr = (gl.get_string)(GL_RENDERER);
            let renderer = if renderer_ptr.is_null() {
                "unknown EGL renderer".to_string()
            } else {
                CStr::from_ptr(renderer_ptr as *const c_char)
                    .to_string_lossy()
                    .into_owned()
            };
            Ok(Self {
                _lib: lib,
                render_node,
                get_proc_address,
                make_current,
                destroy_context,
                display,
                context,
                gl,
                renderer,
            })
        }
    }
}

impl Drop for Egl {
    fn drop(&mut self) {
        unsafe {
            (self.make_current)(
                self.display,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            (self.destroy_context)(self.display, self.context);
        }
    }
}

struct GlSlot {
    fbo: Gluint,
    texture: Gluint,
    memory: Gluint,
    ready: Gluint,
    free: GpuTextureFree,
}

fn cleanup_gl_slot(
    gl: &Gl,
    fbo: &mut Gluint,
    texture: &mut Gluint,
    memory: &mut Gluint,
    ready: &mut Gluint,
) {
    unsafe {
        if *fbo != 0 {
            (gl.delete_framebuffers)(1, fbo);
            *fbo = 0;
        }
        if *texture != 0 {
            (gl.delete_textures)(1, texture);
            *texture = 0;
        }
        if *memory != 0 {
            (gl.delete_memory_objects)(1, memory);
            *memory = 0;
        }
        if *ready != 0 {
            (gl.delete_semaphores)(1, ready);
            *ready = 0;
        }
    }
}

fn import_slot(gl: &Gl, import: SlotImport) -> Result<GlSlot, String> {
    let raw_fd = import.fd.into_raw_fd();
    let mut memory = 0;
    let mut texture = 0;
    let mut fbo = 0;
    let mut ready = 0;
    unsafe {
        (gl.create_memory_objects)(1, &mut memory);
        // GL takes ownership of the descriptor on a successful import.
        (gl.import_memory_fd)(memory, import.len, GL_HANDLE_TYPE_OPAQUE_FD_EXT, raw_fd);
        let err = (gl.get_error)();
        if err != 0 {
            // Ownership stays with the caller when the import fails.
            libc::close(raw_fd);
            (gl.delete_memory_objects)(1, &memory);
            return Err(format!(
                "glImportMemoryFdEXT failed: {}",
                gl_error_string(err)
            ));
        }
        (gl.create_textures)(GL_TEXTURE_2D, 1, &mut texture);
        (gl.bind_texture)(GL_TEXTURE_2D, texture);
        (gl.tex_parameter_i)(GL_TEXTURE_2D, GL_TEXTURE_TILING_EXT, GL_OPTIMAL_TILING_EXT);
        (gl.texture_storage_mem_2d)(
            texture,
            1,
            GL_RGBA8,
            import.width as c_int,
            import.height as c_int,
            memory,
            import.offset,
        );
        let err = (gl.get_error)();
        if err != 0 {
            cleanup_gl_slot(gl, &mut fbo, &mut texture, &mut memory, &mut ready);
            return Err(format!(
                "glTextureStorageMem2DEXT failed: {}",
                gl_error_string(err)
            ));
        }
        (gl.create_framebuffers)(1, &mut fbo);
        (gl.bind_framebuffer)(GL_FRAMEBUFFER, fbo);
        (gl.framebuffer_texture_2d)(
            GL_FRAMEBUFFER,
            GL_COLOR_ATTACHMENT0,
            GL_TEXTURE_2D,
            texture,
            0,
        );
        let status = (gl.check_framebuffer_status)(GL_FRAMEBUFFER);
        (gl.bind_framebuffer)(GL_FRAMEBUFFER, 0);
        if status != GL_FRAMEBUFFER_COMPLETE {
            cleanup_gl_slot(gl, &mut fbo, &mut texture, &mut memory, &mut ready);
            return Err(format!(
                "shared texture framebuffer incomplete: 0x{status:04x}"
            ));
        }
        (gl.gen_semaphores)(1, &mut ready);
        let err = (gl.get_error)();
        if err != 0 || ready == 0 {
            cleanup_gl_slot(gl, &mut fbo, &mut texture, &mut memory, &mut ready);
            return Err(format!(
                "glGenSemaphoresEXT failed: {}",
                gl_error_string(err)
            ));
        }
        let raw_ready = import.ready_fd.into_raw_fd();
        (gl.import_semaphore_fd)(ready, GL_HANDLE_TYPE_OPAQUE_FD_EXT, raw_ready);
        let err = (gl.get_error)();
        if err != 0 {
            libc::close(raw_ready);
            cleanup_gl_slot(gl, &mut fbo, &mut texture, &mut memory, &mut ready);
            return Err(format!(
                "glImportSemaphoreFdEXT (ready) failed: {}",
                gl_error_string(err)
            ));
        }
    }
    Ok(GlSlot {
        fbo,
        texture,
        memory,
        ready,
        free: import.free,
    })
}

fn destroy_gl_slots(gl: &Gl, slots: &mut [Option<GlSlot>; 2]) {
    unsafe {
        (gl.finish)();
        for slot in slots.iter_mut().flatten() {
            cleanup_gl_slot(
                gl,
                &mut slot.fbo,
                &mut slot.texture,
                &mut slot.memory,
                &mut slot.ready,
            );
        }
        (gl.finish)();
    }
    *slots = [None, None];
}

/// Destroy the current slot pair and any textures waiting for UI registration. A restart at the
/// same size must allocate a fresh pair: an unconsumed Ready slot cannot be claimed again.
fn retire_slots(
    gl: &Gl,
    factory: &Option<GpuTextureFactory>,
    slots: &mut [Option<GlSlot>; 2],
    slots_size: &mut Option<(u32, u32)>,
    shared: &Arc<Mutex<SharedState>>,
) {
    destroy_gl_slots(gl, slots);
    *slots_size = None;
    let pending = {
        let mut state = shared.lock().unwrap();
        state.ready = None;
        state.frame_wake = false;
        state.current = None;
        state.slot_size = None;
        state.wanted = None;
        // A UI registration already in progress must not resurrect a stopped clip.
        state.generation = state.generation.wrapping_add(1);
        state.gamma_deadline = None;
        state.pending_register.take()
    };
    if let (Some(pending), Some(factory)) = (pending, factory) {
        for texture in pending.textures {
            factory.destroy_texture(texture);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn stop_and_retire(
    gl: &Gl,
    lib: &Option<LibMpv>,
    playing: &mut Option<Playing>,
    factory: &Option<GpuTextureFactory>,
    slots: &mut [Option<GlSlot>; 2],
    slots_size: &mut Option<(u32, u32)>,
    shared: &Arc<Mutex<SharedState>>,
    pending: &mut bool,
) {
    if let Some(p) = playing.take() {
        stop_playing(lib.as_ref(), p);
    }
    *pending = false;
    retire_slots(gl, factory, slots, slots_size, shared);
}

struct SlotMeta {
    id: GpuTextureId,
    width: u32,
    height: u32,
    free: GpuTextureFree,
}

#[derive(Default, Clone, Copy)]
struct FrameTiming {
    requested: u64,
    render: u64,
    ready: u64,
}

impl FrameTiming {
    fn adopted(self, seq: u32) {
        if self.ready != 0 {
            use std::io::Write;
            let _ = writeln!(
                std::io::stderr(),
                "video-frame {seq} {} {} {} {}",
                self.requested, self.render, self.ready, gpui::video_trace_us(),
            );
        }
    }
}

#[derive(Default)]
struct SharedState {
    timing: FrameTiming,
    /// GL renderer name, set by the render thread once EGL is initialized.
    renderer: Option<String>,
    /// Physical pane extent after the window scale has been applied once.
    pane: Option<(u32, u32)>,
    /// Size of the aspect-preserving render targets requested by the producer.
    wanted: Option<(u32, u32)>,
    /// Only armed for a pending picture with dimensions but no transfer function.
    gamma_deadline: Option<std::time::Instant>,
    /// GPUI textures currently installed for the render thread.
    slots: [Option<SlotMeta>; 2],
    slot_size: Option<(u32, u32)>,
    /// Slot GPUI will paint on the next frame (last adopted slot).
    current: Option<usize>,
    /// Slot the render thread finished and GPUI has not adopted yet.
    ready: Option<usize>,
    /// An ordinary frame notification still awaits the UI receiver. A synchronous
    /// key dispatch can paint that frame before the receiver runs.
    frame_wake: bool,
    /// Textures the render thread allocated and imported into OpenGL, waiting for the UI
    /// thread to register them with the window's renderer.
    pending_register: Option<PendingRegister>,
    visible: bool,
    /// A reused player has confirmed the new file, but its slots may still
    /// contain the previous clip. Only the producer can safely retire them.
    refreshing: bool,
    generation: u64,
    error: Option<GpuFallback>,
    /// Set when the render thread has exited; lets the window's teardown join it.
    quit: bool,
    /// Set during shutdown so a producer waiting for a free slot can stop.
    stop: bool,
}

impl SharedState {
    fn retire_on_refresh(&self) -> bool {
        // A load can hide the player between adoption and submission. The
        // adopted slot is no longer in ready, but its binary semaphore still
        // has a signal that the hidden scene will never consume.
        self.ready.is_some()
            || self.pending_register.is_some()
            || self.slots.iter().flatten().any(|slot| slot.free.is_unsampled())
    }

    fn take_painted_wake(&mut self) -> bool {
        std::mem::take(&mut self.frame_wake)
            && self.ready.is_none()
            && self.current.is_some()
            && self.visible
            && !self.refreshing
            && !self.stop
            && !self.quit
            && self.error.is_none()
            && self.pending_register.is_none()
    }

    fn waiting_for_picture(&self) -> bool {
        self.visible
            && !self.stop
            && self.error.is_none()
            && (self.refreshing
                || (self.current.is_none()
                    && self.ready.is_none()
                    && !self.pending_register.as_ref().is_some_and(|pair| pair.filled)))
    }
}

struct SlotImport {
    fd: OwnedFd,
    ready_fd: OwnedFd,
    free: GpuTextureFree,
    len: u64,
    offset: u64,
    width: u32,
    height: u32,
}

/// Textures allocated on the render thread and imported into OpenGL, waiting for the UI
/// thread to register them with the window's renderer.
struct PendingRegister {
    /// Keep painting the old pair until slot zero of the new pair has a frame.
    filled: bool,
    textures: [UnregisteredGpuTexture; 2],
    width: u32,
    height: u32,
}

enum Msg {
    Start(Vec<(String, String)>, String),
    Stop,
    Command(Vec<String>),
    Update,
    Refresh,
    Retry,
    Resize,
    Factory(GpuTextureFactory),
    Quit,
}

// On the direct VAAPI path, reconstructing full-resolution chroma with Lanczos
// can cost more than a frame at 4K60. Keep the main scaler and dithering intact.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ChromaScaling {
    Unmanaged,
    Inherited,
    Bilinear,
}

impl ChromaScaling {
    fn new(options: &[(String, String)]) -> Self {
        let vaapi = options.iter().any(|(k, v)| k == "gpu-hwdec-interop" && v == "vaapi");
        let custom = options.iter().any(|(k, _)| {
            matches!(
                k.as_str(),
                "scale" | "cscale" | "dscale" | "profile" | "include" | "config" | "config-dir"
            ) || k.starts_with("cscale-")
        });
        if vaapi && !custom { Self::Inherited } else { Self::Unmanaged }
    }

    fn change(&mut self, (w, h): (u32, u32), (tw, th): (u32, u32)) -> Option<&'static str> {
        if *self == Self::Unmanaged {
            return None;
        }
        // Aspect fit uses the smaller scale factor, including panes with bars.
        let uhd = w.max(h) >= 3840 && w.min(h) >= 2160;
        let reduce = uhd && (tw <= w / 2 || th <= h / 2);
        let next = if reduce { Self::Bilinear } else { Self::Inherited };
        if *self == next {
            return None;
        }
        *self = next;
        // An empty cscale restores inheritance from scale. "0" is read-only output.
        Some(if reduce { "bilinear" } else { "" })
    }
}

struct Playing {
    handle: *mut c_void,
    render: *mut c_void,
    params: VideoParams,
    chroma: ChromaScaling,
    first_request: bool,
    first_followup: bool,
    hover_controls: bool,
    wake: Box<UpdateWake>,
}

struct UpdateWake {
    tx: Sender<Msg>,
    queued: AtomicBool,
}

unsafe extern "C" fn on_update(ctx: *mut c_void) {
    // SAFETY: both callbacks share a stable box through mpv_terminate_destroy.
    let wake = unsafe { &*ctx.cast::<UpdateWake>() };
    if !wake.queued.swap(true, Ordering::AcqRel) {
        let _ = wake.tx.send(Msg::Update);
    }
}

const MAX_GPU_VIDEO_DIMENSION: i64 = 8192;
const MAX_GPU_VIDEO_PIXELS: i64 = 8192 * 4320;

fn validate_dimensions(width: i64, height: i64) -> Result<(u32, u32), String> {
    if width <= 0 || height <= 0 {
        return Err(format!("invalid video dimensions {width}x{height}"));
    }
    if width > MAX_GPU_VIDEO_DIMENSION
        || height > MAX_GPU_VIDEO_DIMENSION
        || width * height > MAX_GPU_VIDEO_PIXELS
    {
        return Err(format!(
            "video dimensions {width}x{height} exceed the GPU texture limit"
        ));
    }
    Ok((width as u32, height as u32))
}

fn free_slot(current: Option<usize>, ready: Option<usize>) -> Option<usize> {
    // Only one frame may wait for the UI: overwriting `ready` would lose its semaphore signal.
    if ready.is_some() {
        return None;
    }
    (0..2).find(|slot| Some(*slot) != current)
}

/// Pick a stable bucket large enough for the letterboxed picture. The shorter
/// fit constraint wins. Keep source aspect exact and leave headroom for OSD text.
fn texture_size(source: (u32, u32), pane: (u32, u32), current: Option<(u32, u32)>) -> (u32, u32) {
    let (w, h) = source;
    // Downscaling adds a pass in mpv. For 1080p and below, only pay
    // for it when the two textures can lose at least 75% of their pixels.
    let small_source = u64::from(w) * u64::from(h) <= 1920 * 1080;
    for (num, den) in [
        (1, 8),
        (1, 6),
        (1, 5),
        (1, 4),
        (1, 3),
        (3, 8),
        (1, 2),
        (2, 3),
        (3, 4),
    ] {
        if small_source && num * 2 > den {
            break;
        }
        if w * num % den != 0 || h * num % den != 0 {
            continue;
        }
        let size = (w * num / den, h * num / den);
        if size.0.max(size.1) < 960 {
            continue;
        }
        // Grow immediately. After growing, require some clearance before
        // shrinking so dragging across a boundary doesn't thrash allocations.
        let shrinking = current.is_some_and(|(cw, ch)| cw > size.0 && cw * h == ch * w);
        let margin = if shrinking { 9 } else { 8 };
        if u64::from(pane.0) * margin <= u64::from(size.0) * 8
            || u64::from(pane.1) * margin <= u64::from(size.1) * 8
        {
            return size;
        }
    }
    source
}

fn fit_rect(pane: (i32, i32, u32, u32), video: (u32, u32)) -> (f32, f32, f32, f32) {
    let (x, y, w, h) = pane;
    let video_w = video.0.max(1) as f32;
    let video_h = video.1.max(1) as f32;
    let scale = (w as f32 / video_w).min(h as f32 / video_h);
    let draw_w = video_w * scale;
    let draw_h = video_h * scale;
    (
        x as f32 + (w as f32 - draw_w) * 0.5,
        y as f32 + (h as f32 - draw_h) * 0.5,
        draw_w,
        draw_h,
    )
}

fn stop_playing(lib: Option<&LibMpv>, p: Playing) {
    if let Some(lib) = lib {
        lib.render_free(p.render);
        lib.terminate_destroy(p.handle);
    }
}

fn start_playing(
    lib: &mut Option<LibMpv>,
    options: Vec<(String, String)>,
    url: &str,
    tx: Sender<Msg>,
    proc_addr: &ProcAddr,
    render_node: Option<&std::fs::File>,
) -> Result<Playing, String> {
    if lib.is_none() {
        *lib = Some(LibMpv::load()?);
    }
    let l = lib.as_ref().unwrap();
    // mpv generates the fruit dither matrix on the first GL draw. Keep
    // dithering and the output depth, but use a 32x32 tile instead of 64x64.
    // Apply this before the user's mpv options so they still win.
    let handle = l.create()?;
    if let Err(e) = l.set_option(handle, "dither-size-fruit", "5") {
        eprintln!("gputube: mpv option {e}");
    }
    for (name, value) in &options {
        if let Err(e) = l.set_option(handle, name, value) {
            eprintln!("gputube: mpv option {e}");
        }
    }
    l.set_option(handle, "vo", "libmpv")?;
    if let Err(e) = l.initialize(handle) {
        l.terminate_destroy(handle);
        return Err(e);
    }
    let wake = Box::new(UpdateWake {
        tx,
        queued: AtomicBool::new(false),
    });
    let render = match l.render_context(
        handle,
        get_proc_address,
        proc_addr as *const ProcAddr as *mut c_void,
        std::ptr::null_mut(),
        render_node,
    ) {
        Ok(r) => r,
        Err(e) => {
            l.terminate_destroy(handle);
            return Err(e);
        }
    };
    let data = (&*wake as *const UpdateWake).cast_mut().cast();
    l.render_set_update_callback(render, on_update, data);
    if let Err(e) = l
        .watch_video(handle, on_update, data)
        .and_then(|_| l.command_async(handle, &["loadfile", url]))
    {
        l.render_free(render);
        l.terminate_destroy(handle);
        return Err(e);
    }
    Ok(Playing {
        handle,
        render,
        params: VideoParams::default(),
        chroma: ChromaScaling::new(&options),
        first_request: true,
        first_followup: true,
        // library_options joins mpv script paths with ':' on Linux.
        hover_controls: options.iter().any(|(key, value)| {
            key == "scripts" && value.split(':').any(|path| path.ends_with("/controls.lua"))
        }),
        wake,
    })
}

// mpv can publish dimensions from the container while the decoder is still
// waiting for bytes. Bound that wait separately from incomplete frame metadata.
fn gamma_deadline(
    previous: Option<std::time::Instant>,
    decoded: bool,
    now: std::time::Instant,
) -> std::time::Instant {
    let limit = now + std::time::Duration::from_secs(if decoded { 1 } else { 10 });
    previous.map_or(limit, |deadline| deadline.min(limit))
}

fn hdr_fallback_error(gamma: &str) -> Option<String> {
    matches!(gamma, "pq" | "hlg")
        .then(|| format!("HDR video (gamma {gamma}) uses native playback"))
}

fn video_dimensions(params: &VideoParams) -> Result<Option<(u32, u32)>, GpuFallback> {
    let Some(gamma) = params.gamma.as_deref() else {
        return Ok(None);
    };
    if let Some(error) = hdr_fallback_error(gamma) {
        return Err(GpuFallback::Hdr(error));
    }
    match (params.width, params.height) {
        (Some(w), Some(h)) if w > 0 && h > 0 => validate_dimensions(w, h).map(Some).map_err(GpuFallback::Failure),
        _ => Ok(None),
    }
}

// Keep processing commands while Blade owns the texture. A release only
// schedules another attempt, so even late callbacks recheck the current pair.
struct SlotRetry {
    notify: Arc<dyn Fn() + Send + Sync>,
    deadline: Option<std::time::Instant>,
}

impl SlotRetry {
    fn new(tx: Sender<Msg>) -> Self {
        Self {
            notify: Arc::new(move || {
                let _ = tx.send(Msg::Retry);
            }),
            deadline: None,
        }
    }

    fn claim(&mut self, free: &GpuTextureFree) -> bool {
        if free.take_or_notify(&self.notify) {
            self.deadline = None;
            return true;
        }
        // A skipped draw can leave the sampled slot held. Don't postpone
        // recovery when another mpv update arrives during the same wait.
        self.deadline.get_or_insert_with(|| {
            std::time::Instant::now() + std::time::Duration::from_millis(50)
        });
        false
    }
}

fn try_render(
    gl: &Gl,
    lib: &Option<LibMpv>,
    playing: &mut Option<Playing>,
    slots: &mut [Option<GlSlot>; 2],
    slots_size: Option<(u32, u32)>,
    shared: &Arc<Mutex<SharedState>>,
    pending: &mut bool,
    slots_generation: u64,
    requested: u64,
    retry: &mut SlotRetry,
    wake: &async_channel::Sender<()>,
) {
    if !*pending {
        return;
    }
    let Some(lib) = lib.as_ref() else { return };
    let Some(playing) = playing.as_mut() else {
        return;
    };
    let Some((width, height)) = slots_size else {
        return;
    };
    let Some(slot) = (|| {
        let state = shared.lock().unwrap();
        if state.stop || state.error.is_some() || state.generation != slots_generation {
            return None;
        }
        // These are fresh GL imports. Their indices are independent of the
        // previous pair still being displayed by GPUI during this resize.
        if let Some(pair) = &state.pending_register {
            return (!pair.filled).then_some(0);
        }
        if !state.visible
            || state.wanted != Some((width, height))
            || state.slot_size != Some((width, height))
            || state.slots.iter().any(Option::is_none)
        {
            return None;
        }
        free_slot(state.current, state.ready)
    })() else {
        return;
    };
    let Some(gl_slot) = slots[slot].as_mut() else {
        return;
    };
    if !retry.claim(&gl_slot.free) {
        return;
    }
    let render = gpui::video_trace_us();
    if let Err(e) = lib.render_to(
        playing.render,
        gl_slot.fbo as c_int,
        width as c_int,
        height as c_int,
        GL_RGBA8,
        false,
    ) {
        gl_slot.free.set_free();
        shared.lock().unwrap().error = Some(GpuFallback::Failure(e));
        let _ = wake.try_send(());
        *pending = false;
        return;
    }
    unsafe {
        (gl.signal_semaphore)(
            gl_slot.ready,
            0,
            std::ptr::null(),
            1,
            &gl_slot.texture,
            &GL_LAYOUT_GENERAL_EXT,
        );
        (gl.flush)();
    }
    lib.render_report_swap(playing.render);
    gl_slot.free.set_ready();
    let ready = gpui::video_trace_us();
    {
        let mut state = shared.lock().unwrap();
        if state.generation == slots_generation {
            state.timing = FrameTiming { requested, render, ready };
            if let Some(pair) = &mut state.pending_register {
                debug_assert_eq!(slot, 0);
                pair.filled = true;
            } else {
                state.ready = Some(slot);
                state.frame_wake = true;
            }
        }
    }
    *pending = false;
    let _ = wake.try_send(());
}

/// Allocate the two GPU textures on the render thread, import them into OpenGL and hand the
/// renderer handles to the UI thread for registration.
#[allow(clippy::too_many_arguments)]
fn create_slots(
    gl: &Gl,
    factory: &GpuTextureFactory,
    slots: &mut [Option<GlSlot>; 2],
    slots_size: &mut Option<(u32, u32)>,
    slots_generation: &mut u64,
    shared: &Arc<Mutex<SharedState>>,
    wake: &async_channel::Sender<()>,
    width: u32,
    height: u32,
) {
    let first = match factory.create_texture(width, height) {
        Ok(t) => t,
        Err(e) => {
            shared.lock().unwrap().error = Some(GpuFallback::Failure(format!("create GPU texture: {e}")));
            let _ = wake.try_send(());
            return;
        }
    };
    let second = match factory.create_texture(width, height) {
        Ok(t) => t,
        Err(e) => {
            factory.destroy_texture(first.texture);
            shared.lock().unwrap().error = Some(GpuFallback::Failure(format!("create GPU texture: {e}")));
            let _ = wake.try_send(());
            return;
        }
    };
    destroy_gl_slots(gl, slots);
    let imports = [
        SlotImport {
            fd: first.fd,
            ready_fd: first.ready_fd,
            free: first.texture.free.clone(),
            len: first.len,
            offset: first.offset,
            width,
            height,
        },
        SlotImport {
            fd: second.fd,
            ready_fd: second.ready_fd,
            free: second.texture.free.clone(),
            len: second.len,
            offset: second.offset,
            width,
            height,
        },
    ];
    let textures = [first.texture, second.texture];
    let mut imported: [Option<GlSlot>; 2] = [None, None];
    let mut failure = None;
    for (i, import) in imports.into_iter().enumerate() {
        match import_slot(gl, import) {
            Ok(slot) => imported[i] = Some(slot),
            Err(e) => {
                failure = Some(e);
                break;
            }
        }
    }
    if let Some(e) = failure {
        destroy_gl_slots(gl, &mut imported);
        for texture in textures {
            factory.destroy_texture(texture);
        }
        *slots_size = None;
        shared.lock().unwrap().error = Some(GpuFallback::Failure(format!("import GPU texture: {e}")));
        let _ = wake.try_send(());
        return;
    }
    *slots = imported;
    *slots_size = Some((width, height));
    let mut state = shared.lock().unwrap();
    state.generation = state.generation.wrapping_add(1);
    *slots_generation = state.generation;
    state.ready = None;
    state.frame_wake = false;
    state.pending_register = Some(PendingRegister {
        filled: false,
        textures,
        width,
        height,
    });
    // try_render wakes GPUI after the first frame is available.
}

// mpv can hold its first state reply until the render callback is serviced.
// Prepare one frame behind the thumbnail. GPUI still waits for the current
// load to be confirmed before painting it or accepting frame replacements.
fn can_prepare_frame(state: &SharedState, has_pair: bool) -> bool {
    !state.stop && (state.visible || !has_pair)
}

fn slot_request(
    shared: &Arc<Mutex<SharedState>>,
    slots_size: Option<(u32, u32)>,
) -> Option<(u32, u32)> {
    let state = shared.lock().unwrap();
    // A mismatch means GPUI has taken a prepared pair but has not installed it yet.
    if state.error.is_some() || state.pending_register.is_some() || slots_size != state.slot_size {
        return None;
    }
    let wanted = state.wanted?;
    (slots_size != Some(wanted)).then_some(wanted)
}

/// Create the slot textures once the renderer's factory is available and the wanted size
/// differs from the imported slots.
#[allow(clippy::too_many_arguments)]
fn maybe_create_slots(
    gl: &Gl,
    factory: &Option<GpuTextureFactory>,
    slots: &mut [Option<GlSlot>; 2],
    slots_size: &mut Option<(u32, u32)>,
    slots_generation: &mut u64,
    shared: &Arc<Mutex<SharedState>>,
    wake: &async_channel::Sender<()>,
) {
    let Some(factory) = factory else { return };
    let Some((width, height)) = slot_request(shared, *slots_size) else {
        return;
    };
    create_slots(
        gl,
        factory,
        slots,
        slots_size,
        slots_generation,
        shared,
        wake,
        width,
        height,
    );
}

// glibc can retain hundreds of MiB of freed decoder buffers after repeated
// seeks. Wait for a quiet render queue, then trim once without holding locks.
// Normal frame traffic and a pending picture both defer the cleanup.
fn next_message(
    rx: &Receiver<Msg>,
    pending: bool,
    seeks: &mut u8,
    deadline: Option<std::time::Instant>,
) -> Option<Msg> {
    // Revisit a deferred resize or a skipped draw even when paused.
    if let Some(deadline) = deadline {
        return match rx.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now())) {
            Ok(msg) => Some(msg),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => None,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Some(Msg::Resize),
        };
    }
    if cfg!(target_env = "gnu") && !pending && *seeks >= 4 {
        match rx.recv_timeout(std::time::Duration::from_millis(750)) {
            Ok(msg) => return Some(msg),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return None,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                *seeks = 0;
                // SAFETY: glibc's thread-safe allocator operation takes no pointers.
                #[cfg(target_env = "gnu")]
                unsafe {
                    libc::malloc_trim(0);
                }
            }
        }
    }
    rx.recv().ok()
}

fn run_render_loop(
    egl: Egl,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    wake: async_channel::Sender<()>,
    wake_poll: async_channel::Sender<()>,
    shared: Arc<Mutex<SharedState>>,
    alive: Arc<AtomicBool>,
) {
    let proc_addr = ProcAddr(egl.get_proc_address);
    let gl = &egl.gl;
    let mut lib: Option<LibMpv> = None;
    let mut playing: Option<Playing> = None;
    let mut slots: [Option<GlSlot>; 2] = [None, None];
    let mut slots_size: Option<(u32, u32)> = None;
    let mut slots_generation = 0u64;
    let mut pending = false;
    let mut requested = 0;
    let mut factory: Option<GpuTextureFactory> = None;

    let mut seeks = 0u8;
    let mut resize_at = None;
    let mut last_pane = None;
    let mut retry = SlotRetry::new(tx.clone());
    while let Some(msg) = next_message(
        &rx,
        pending,
        &mut seeks,
        resize_at.into_iter().chain(retry.deadline).min(),
    ) {
        if !pending {
            requested = 0;
        }
        match msg {
            Msg::Quit => {
                if let Some(p) = playing.take() {
                    stop_playing(lib.as_ref(), p);
                }
                destroy_gl_slots(gl, &mut slots);
                break;
            }
            Msg::Start(options, url) => {
                resize_at = None;
                retry.deadline = None;
                stop_and_retire(
                    gl,
                    &lib,
                    &mut playing,
                    &factory,
                    &mut slots,
                    &mut slots_size,
                    &shared,
                    &mut pending,
                );
                match start_playing(
                    &mut lib,
                    options,
                    &url,
                    tx.clone(),
                    &proc_addr,
                    egl.render_node.as_ref(),
                ) {
                    Ok(p) => playing = Some(p),
                    Err(e) => {
                        alive.store(false, Ordering::SeqCst);
                        shared.lock().unwrap().error = Some(GpuFallback::Failure(format!("start mpv: {e}")));
                        let _ = wake.try_send(());
                    }
                }
            }
            Msg::Stop => {
                resize_at = None;
                retry.deadline = None;
                stop_and_retire(
                    gl,
                    &lib,
                    &mut playing,
                    &factory,
                    &mut slots,
                    &mut slots_size,
                    &shared,
                    &mut pending,
                );
            }
            Msg::Command(args) => {
                if let (Some(p), Some(l)) = (&playing, &lib) {
                    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
                    let _ = l.command_async(p.handle, &refs);
                }
                continue;
            }
            Msg::Update => {
                let (Some(p), Some(l)) = (&mut playing, &lib) else {
                    continue;
                };
                // Clear before draining so a callback racing the drain queues another turn.
                p.wake.queued.store(false, Ordering::Release);
                let frame = l.render_update(p.render) & RENDER_UPDATE_FRAME != 0;
                if frame {
                    if !pending {
                        requested = gpui::video_trace_us();
                    }
                    pending = true;
                }
                match l.drain_video_events(p.handle, &mut p.params, &wake_poll) {
                    Ok(count) => seeks = seeks.saturating_add(count),
                    Err(error) => {
                        shared.lock().unwrap().error = Some(GpuFallback::Failure(error));
                        let _ = wake.try_send(());
                        continue;
                    }
                }
                // mpv can wait for its first render before releasing the
                // properties we need to choose SDR or HDR. Check the load
                // while GL prepares the first picture.
                let first = frame && std::mem::take(&mut p.first_request);
                let acknowledge = if first {
                    matches!(video_dimensions(&p.params), Ok(None))
                } else if frame && slots_size.is_some() && std::mem::take(&mut p.first_followup) {
                    // A second request can block the IPC reply that reveals
                    // the first texture. Service it once, without touching
                    // that texture. Leave the redraw pending for visibility.
                    let state = shared.lock().unwrap();
                    !state.visible && !state.stop && state.current.is_none()
                } else {
                    false
                };
                if acknowledge && let Err(error) = l.acknowledge_frame(p.render) {
                    shared.lock().unwrap().error = Some(GpuFallback::Failure(error));
                    let _ = wake.try_send(());
                    continue;
                }
                if first {
                    let _ = wake_poll.try_send(());
                }
            }
            Msg::Refresh => {
                // A hidden player can still have an unsampled semaphore signal.
                // Never overwrite that slot. Reuse an already sampled pair.
                let retire = {
                    let state = shared.lock().unwrap();
                    if !state.visible || !state.refreshing {
                        continue;
                    }
                    state.retire_on_refresh()
                };
                if retire {
                    retire_slots(gl, &factory, &mut slots, &mut slots_size, &shared);
                }
                let mut state = shared.lock().unwrap();
                state.current = None;
                state.refreshing = false;
                pending = true;
            }
            Msg::Retry if !pending => continue,
            Msg::Retry | Msg::Resize => {}
            Msg::Factory(f) => factory = Some(f),
        }

        let Some(p) = playing.as_mut() else { continue };
        if retry.deadline.is_some_and(|at| std::time::Instant::now() >= at) {
            retry.deadline = None;
            // Recovery may share the bounded wake channel with an adopted frame.
            shared.lock().unwrap().frame_wake = false;
            let _ = wake.try_send(());
        }
        // Commands and redundant retries above must not consume a resize wake.
        if resize_at.is_some_and(|at| std::time::Instant::now() >= at) {
            resize_at = None;
        }
        // A paused first frame can arrive before metadata or the texture factory.
        // Keep it pending until all three are available, even without another frame.
        let dims = match video_dimensions(&p.params) {
            Ok(Some(dims)) => dims,
            Ok(None) => {
                let mut state = shared.lock().unwrap();
                if pending
                    && p.params.width.is_some_and(|w| w > 0)
                    && p.params.height.is_some_and(|h| h > 0)
                {
                    state.gamma_deadline = Some(gamma_deadline(
                        state.gamma_deadline,
                        p.params.has_pixel_format,
                        std::time::Instant::now(),
                    ));
                } else {
                    state.gamma_deadline = None;
                }
                continue;
            }
            Err(error) => {
                let mut state = shared.lock().unwrap();
                if state.error.is_none() {
                    state.error = Some(error);
                    let _ = wake.try_send(());
                }
                continue;
            }
        };
        let target = {
            let mut state = shared.lock().unwrap();
            state.gamma_deadline = None;
            let Some(pane) = state.pane else {
                let _ = wake.try_send(());
                continue;
            };
            // The native OSD covers the whole player, including the side bars.
            // Let mpv fit the picture into that same physical canvas. During
            // a drag keep drawing into the old pair until the split settles.
            if p.hover_controls && last_pane != Some(pane) && slots_size.is_some() {
                resize_at = Some(std::time::Instant::now() + std::time::Duration::from_millis(120));
            }
            last_pane = Some(pane);
            let target = if p.hover_controls {
                if resize_at.is_some() {
                    slots_size.unwrap_or(pane)
                } else if let Ok(size) = validate_dimensions(pane.0.into(), pane.1.into()) {
                    size
                } else {
                    texture_size(dims, pane, slots_size)
                }
            } else {
                texture_size(dims, pane, slots_size)
            };
            if state.wanted != Some(target) {
                state.wanted = Some(target);
                // Paused mpv has no next frame callback. Redraw its current
                // picture at the new size without seeking or resuming.
                pending |= slots_size.is_some();
            }
            if !pending || !can_prepare_frame(&state, slots_size.is_some()) {
                continue;
            }
            target
        };
        // Never block the render loop on mpv or queue a command per frame.
        if let Some(l) = &lib
            && let Some(value) = p.chroma.change(dims, target)
            && let Err(e) = l.command_async(p.handle, &["set", "cscale", value])
        {
            p.chroma = ChromaScaling::Unmanaged;
            eprintln!("gputube: cannot queue chroma scaling change: {e}");
        }
        maybe_create_slots(
            gl,
            &factory,
            &mut slots,
            &mut slots_size,
            &mut slots_generation,
            &shared,
            &wake,
        );
        try_render(
            gl,
            &lib,
            &mut playing,
            &mut slots,
            slots_size,
            &shared,
            &mut pending,
            slots_generation,
            requested,
            &mut retry,
            &wake,
        );
    }
    if let Some(p) = playing.take() {
        stop_playing(lib.as_ref(), p);
    }
    destroy_gl_slots(gl, &mut slots);
    let unregistered = shared.lock().unwrap().pending_register.take();
    if let (Some(pending), Some(factory)) = (unregistered, &factory) {
        for texture in pending.textures {
            factory.destroy_texture(texture);
        }
    }
    // Drop the factory before signalling completion so the renderer can rely on no Vulkan
    // handles being used once `quit` is visible.
    drop(factory);
    shared.lock().unwrap().quit = true;
}

/// Live render threads, so the window's renderer can join them before its Vulkan device dies.
static NEXT_LIVE_ID: AtomicU64 = AtomicU64::new(0);
static LIVE: Mutex<Vec<(u64, Arc<JoinHandle<()>>, Arc<Mutex<SharedState>>, Sender<Msg>)>> =
    Mutex::new(Vec::new());

/// Register a render thread so the window's teardown can join it.
fn register(
    id: u64,
    thread: Arc<JoinHandle<()>>,
    shared: Arc<Mutex<SharedState>>,
    tx: Sender<Msg>,
) {
    let mut live = LIVE.lock().unwrap();
    if !shared.lock().unwrap().quit {
        live.push((id, thread, shared, tx));
    }
}

/// Remove a render thread that exited so its handles are freed before window teardown.
fn forget_live(id: u64) {
    LIVE.lock().unwrap().retain(|entry| entry.0 != id);
}

/// Ask every live render thread to stop without waiting for it.
pub fn quit_live() {
    let mut live = LIVE.lock().unwrap();
    // The window's teardown runs before `GpuVideo::drop`, so nothing else sends Quit: send it
    // here, or the threads would never exit.
    for (_, _, shared, tx) in live.iter() {
        shared.lock().unwrap().stop = true;
        let _ = tx.send(Msg::Quit);
    }
    live.retain(|(_, thread, _, _)| !thread.is_finished());
}

/// Wait up to `timeout_ms` for the render threads signalled by `quit_live` to finish releasing
/// their GL slots and pending textures. Returns false if any is still running.
pub fn join_live(timeout_ms: u32) -> bool {
    // Window teardown and process exit can wait concurrently. Taking the registry
    // would let the second waiter miss a thread still inside mpv_render_context_free.
    // The worker removes itself after releasing its GL resources.
    let threads: Vec<_> = LIVE
        .lock()
        .unwrap()
        .iter()
        .map(|(_, thread, _, _)| Arc::clone(thread))
        .collect();
    let deadline =
        std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms as u64);
    for thread in threads {
        while !thread.is_finished() {
            if std::time::Instant::now() >= deadline {
                eprintln!("gputube: GPU video render thread still running after {timeout_ms} ms");
                return false;
            }
            std::thread::park_timeout(std::time::Duration::from_millis(1));
        }
    }
    true
}

/// Keep driver finalizers from racing libmpv teardown after the UI has closed.
pub fn finish_before_exit() {
    quit_live();
    if !join_live(5_000) {
        // The application has already finished its quit handlers. If a driver is
        // stuck, normal libc exit could unload GL under the active render thread.
        // SAFETY: Linux _exit terminates the process without running finalizers.
        unsafe { libc::_exit(1) }
    }
}

struct Host {
    tx: Sender<Msg>,
    alive: Arc<AtomicBool>,
}

impl VideoHost for Host {
    fn start(&self, options: Vec<(String, String)>, url: String) -> Result<(), String> {
        self.tx
            .send(Msg::Start(options, url))
            .map_err(|_| "the video thread is gone".to_string())?;
        self.alive.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn stop(&self) {
        self.alive.store(false, Ordering::SeqCst);
        let _ = self.tx.send(Msg::Stop);
    }

    fn alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    fn command(&self, args: Vec<String>) {
        let _ = self.tx.send(Msg::Command(args));
    }
}

/// The GPU-rendered video surface for one window.
pub struct GpuVideo {
    shared: Arc<Mutex<SharedState>>,
    tx: Sender<Msg>,
    host: Arc<Host>,
    thread: Option<Arc<std::thread::JoinHandle<()>>>,
    rect: (i32, i32, u32, u32),
    scale: f32,
    factory: Option<GpuTextureFactory>,
    frame_seq: u32,
}

impl GpuVideo {
    pub fn new(
        wake: async_channel::Sender<()>,
        wake_poll: async_channel::Sender<()>,
        gpu_uuid: Option<[u8; 16]>,
    ) -> Result<Self, String> {
        let expected_uuid = gpu_uuid.filter(|uuid| uuid.iter().any(|&b| b != 0));
        let shared = Arc::new(Mutex::new(SharedState::default()));
        let (tx, rx) = channel::<Msg>();
        // EGL initialization runs on the render thread and reports through `shared`; the UI
        // thread never waits for it.
        let thread_shared = shared.clone();
        let thread_tx = tx.clone();
        let alive = Arc::new(AtomicBool::new(false));
        let thread_alive = alive.clone();
        let panic_alive = thread_alive.clone();
        let thread_wake = wake.clone();
        let panic_shared = thread_shared.clone();
        let id = NEXT_LIVE_ID.fetch_add(1, Ordering::Relaxed);
        let thread = Arc::new(
            std::thread::Builder::new()
                .name("gpu-video".into())
                .spawn(move || {
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        match Egl::load(expected_uuid) {
                            Ok(egl) => {
                                let renderer = egl.renderer.clone();
                                let mut state = thread_shared.lock().unwrap();
                                state.renderer = Some(renderer);
                                drop(state);
                                run_render_loop(
                                    egl,
                                    thread_tx,
                                    rx,
                                    wake,
                                    wake_poll,
                                    thread_shared,
                                    thread_alive,
                                );
                            }
                            Err(e) => {
                                let mut state = thread_shared.lock().unwrap();
                                if state.renderer.is_none() && state.error.is_none() {
                                    state.error = Some(GpuFallback::Failure(e));
                                }
                                // No render loop runs, so this is the only place `quit` is
                                // set; `register` checks it to skip an already-exited thread.
                                state.quit = true;
                            }
                        }
                    }));
                    if result.is_err() {
                        let mut state =
                            panic_shared.lock().unwrap_or_else(|e| e.into_inner());
                        if state.error.is_none() {
                            state.error = Some(GpuFallback::Failure("GPU video render thread panicked".into()));
                        }
                        state.quit = true;
                        drop(state);
                        panic_alive.store(false, Ordering::SeqCst);
                        let _ = thread_wake.try_send(());
                    }
                    forget_live(id);
                })
                .map_err(|e| format!("video thread: {e}"))?,
        );
        register(id, Arc::clone(&thread), shared.clone(), tx.clone());
        let host = Arc::new(Host {
            tx: tx.clone(),
            alive,
        });
        Ok(Self {
            shared,
            tx,
            host,
            thread: Some(thread),
            rect: (0, 0, 16, 9),
            scale: 1.,
            factory: None,
            frame_seq: 0,
        })
    }

    pub fn host(&self) -> Arc<dyn VideoHost> {
        self.host.clone()
    }

    pub fn place(&mut self, x: i32, y: i32, w: u32, h: u32, scale: f32) {
        self.rect = (x, y, w, h);
        self.scale = scale;
    }

    pub fn set_visible(&mut self, visible: bool) {
        let mut state = self.shared.lock().unwrap();
        if state.visible != visible {
            state.visible = visible;
            // Do not expose a frame from before the load, even for one paint.
            // A newly created host can already have its first frame prepared.
            state.refreshing = visible && state.current.is_some();
            let message = if state.refreshing { Msg::Refresh } else { Msg::Retry };
            drop(state);
            let _ = self.tx.send(message);
        }
    }

    pub fn bounds(&self) -> (i32, i32, u32, u32) {
        self.rect
    }

    fn video_size(&self) -> (u32, u32) {
        let state = self.shared.lock().unwrap();
        state.slot_size.or(state.wanted).unwrap_or((16, 9))
    }

    fn display_rect(&self) -> (f32, f32, f32, f32) {
        fit_rect(self.rect, self.video_size())
    }

    pub fn video_point(&self, x: f32, y: f32, scale: f32) -> (i32, i32) {
        let (ox, oy, dw, dh) = self.display_rect();
        let (vw, vh) = self.video_size();
        let sx = x * scale - ox;
        let sy = y * scale - oy;
        (
            ((sx / dw) * vw as f32).round() as i32,
            ((sy / dh) * vh as f32).round() as i32,
        )
    }

    pub fn window_point(&self, at: (f64, f64)) -> (f64, f64) {
        let (ox, oy, dw, dh) = self.display_rect();
        let (vw, vh) = self.video_size();
        (
            ox as f64 + at.0 / vw as f64 * dw as f64,
            oy as f64 + at.1 / vh as f64 * dh as f64,
        )
    }

    pub fn error(&self) -> Option<GpuFallback> {
        // The existing player tick checks this even when a paused clip sends no
        // more frames. Never leave it black forever or assume an unknown source is SDR.
        let mut state = self.shared.lock().unwrap();
        if state.error.is_none()
            && state
                .gamma_deadline
                .is_some_and(|deadline| std::time::Instant::now() >= deadline)
        {
            state.error = Some(GpuFallback::Failure("video gamma unavailable; using native playback".into()));
        }
        state.error.clone()
    }

    fn destroy_unregistered(&self, window: &Window, texture: UnregisteredGpuTexture) {
        if let Some(factory) = &self.factory {
            factory.destroy_texture(texture);
        } else if let Some(factory) = window.gpu_texture_factory() {
            factory.destroy_texture(texture);
        }
    }

    fn poll_pending(&mut self, window: &mut Window) {
        let (pending, generation, old_slots) = {
            let mut state = self.shared.lock().unwrap();
            let Some(pending) = state.pending_register.take_if(|pair| pair.filled) else {
                return;
            };
            // Block producer access while registering outside the shared lock.
            state.slot_size = None;
            state.current = None;
            (pending, state.generation, std::mem::take(&mut state.slots))
        };
        for slot in old_slots.into_iter().flatten() {
            window.destroy_gpu_texture(slot.id);
        }
        let [first, second] = pending.textures;
        let free0 = first.free.clone();
        let free1 = second.free.clone();
        let id0 = match window.register_gpu_texture(first) {
            Ok(id) => id,
            Err(texture) => {
                self.destroy_unregistered(window, texture);
                self.destroy_unregistered(window, second);
                self.shared.lock().unwrap().error =
                    Some(GpuFallback::Failure("GPU textures are not supported by this window".into()));
                return;
            }
        };
        let id1 = match window.register_gpu_texture(second) {
            Ok(id) => id,
            Err(texture) => {
                self.destroy_unregistered(window, texture);
                window.destroy_gpu_texture(id0);
                self.shared.lock().unwrap().error =
                    Some(GpuFallback::Failure("GPU textures are not supported by this window".into()));
                return;
            }
        };
        {
            let mut state = self.shared.lock().unwrap();
            if state.generation != generation || state.stop {
                drop(state);
                window.destroy_gpu_texture(id0);
                window.destroy_gpu_texture(id1);
                return;
            }
            state.slots = [
                Some(SlotMeta {
                    id: id0,
                    width: pending.width,
                    height: pending.height,
                    free: free0,
                }),
                Some(SlotMeta {
                    id: id1,
                    width: pending.width,
                    height: pending.height,
                    free: free1,
                }),
            ];
            state.slot_size = Some((pending.width, pending.height));
            state.current = None;
            state.ready = Some(0);
        }
        // paint adopts the prepared frame and requests the next one.
    }

    fn ensure_textures(&mut self, window: &mut Window) {
        self.poll_pending(window);
        if self.factory.is_some() {
            return;
        }
        if self.shared.lock().unwrap().error.is_some() {
            return;
        }
        // The renderer's GPU context allocates the textures on the render thread, so the UI
        // thread never waits on the driver.
        match window.gpu_texture_factory() {
            Some(factory) => {
                let _ = self.tx.send(Msg::Factory(factory.clone()));
                self.factory = Some(factory);
            }
            None => {
                self.shared.lock().unwrap().error =
                    Some(GpuFallback::Failure("GPU textures are not supported by this window".into()));
            }
        }
    }

    /// True if this wake needs no further UI update. Only advance ownership
    /// if the window actually accepts the replacement.
    /// The normal paint path handles initial registration and all geometry changes.
    pub fn replace_frame(&mut self, window: &mut Window) -> bool {
        let mut state = self.shared.lock().unwrap();
        if state.take_painted_wake() {
            drop(state);
            let at = gpui::video_trace_us();
            if at != 0 {
                use std::io::Write;
                let _ = writeln!(std::io::stderr(), "video-wake-painted {} {at}", self.frame_seq);
            }
            return true;
        }
        if !state.visible
            || state.refreshing
            || state.stop
            || state.error.is_some()
            || state.pending_register.is_some()
        {
            return false;
        }
        let (Some(current), Some(ready)) = (state.current, state.ready) else {
            return false;
        };
        let (Some(old), Some(new)) = (&state.slots[current], &state.slots[ready]) else {
            return false;
        };
        let seq = self.frame_seq.wrapping_add(1).max(1);
        if current == ready || !window.replace_gpu_texture_frame(old.id, new.id, seq) {
            return false;
        }
        self.frame_seq = seq;
        state.current = Some(ready);
        state.ready = None;
        let timing = state.timing;
        drop(state);
        let _ = self.tx.send(Msg::Retry);
        timing.adopted(seq);
        true
    }

    pub fn waiting_for_picture(&self) -> bool {
        self.shared.lock().unwrap().waiting_for_picture()
    }

    pub fn paint(&mut self, window: &mut Window, bounds: Bounds<Pixels>) {
        if self.thread.is_none() {
            return;
        }
        let scale = window.scale_factor();
        let physical = |px: Pixels| (f32::from(px) * scale).round();
        let pane = (
            physical(bounds.size.width) as u32,
            physical(bounds.size.height) as u32,
        );
        if pane.0 == 0 || pane.1 == 0 {
            return;
        }
        self.place(
            physical(bounds.origin.x) as i32,
            physical(bounds.origin.y) as i32,
            pane.0,
            pane.1,
            scale,
        );
        {
            let mut state = self.shared.lock().unwrap();
            if state.pane != Some(pane) {
                state.pane = Some(pane);
                let _ = self.tx.send(Msg::Resize);
            }
        }
        self.ensure_textures(window);
        let (frame, adopted, timing) = {
            let mut state = self.shared.lock().unwrap();
            if !state.visible || state.refreshing {
                return;
            }
            let mut changed = false;
            if let Some(ready) = state.ready {
                if state
                    .slots
                    .get(ready)
                    .and_then(|slot| slot.as_ref())
                    .is_some()
                {
                    if state.current != Some(ready) {
                        if let Some(old) = state.current {
                            if let Some(slot) = state.slots.get(old).and_then(|s| s.as_ref()) {
                                slot.free.release_if_ready();
                            }
                        }
                        state.current = Some(ready);
                        changed = true;
                    }
                    state.ready = None;
                }
            }
            let frame = state.current.and_then(|slot| {
                state.slots[slot]
                    .as_ref()
                    .map(|m| (m.id, (m.width, m.height)))
            });
            (frame, changed, state.timing)
        };
        if adopted {
            self.frame_seq = self.frame_seq.wrapping_add(1).max(1);
        }
        if let Some((id, size)) = frame {
            // Cover the poster in the bars only once we can paint the picture too.
            window.paint_quad(fill(bounds, gpui::black()));
            // A UI change may redraw between replace_frame and presentation.
            // Keep the sequence until Blade has consumed its semaphore.
            window.paint_gpu_texture(bounds, id, size, self.frame_seq);
            if adopted {
                let _ = self.tx.send(Msg::Retry);
                timing.adopted(self.frame_seq);
            }
        }
    }

    pub fn diagnostic(&self) -> String {
        let state = self.shared.lock().unwrap();
        let slots = state
            .slot_size
            .map_or("no slots".to_string(), |(w, h)| format!("slots {w}x{h}"));
        match &state.renderer {
            Some(renderer) => format!("gpu-texture [{renderer}; {slots}]"),
            None => format!("gpu-texture [initializing; {slots}]"),
        }
    }

    /// Signal the render thread to stop and return the work needed after it exits.
    pub fn begin_shutdown(&mut self) -> GpuShutdown {
        self.host.alive.store(false, Ordering::SeqCst);
        self.shared.lock().unwrap().stop = true;
        let _ = self.tx.send(Msg::Quit);
        let mut ids = Vec::new();
        {
            let mut state = self.shared.lock().unwrap();
            for slot in state.slots.iter_mut().flatten() {
                ids.push(slot.id);
            }
            state.slots = [None, None];
            state.slot_size = None;
            state.current = None;
            state.ready = None;
        }
        // A pending registration was never registered: the render thread destroys those
        // textures when it exits.
        ids.sort_by_key(|id| id.0);
        ids.dedup_by_key(|id| id.0);
        GpuShutdown {
            thread: self.thread.take(),
            ids,
        }
    }
}

/// Work left after a GPU video stops: destroy its GPUI textures once the render thread has
/// exited and no longer holds the exported descriptors. Poll [`GpuShutdown::finished`].
pub struct GpuShutdown {
    thread: Option<Arc<JoinHandle<()>>>,
    ids: Vec<GpuTextureId>,
}

impl GpuShutdown {
    pub fn finished(&self) -> bool {
        self.thread
            .as_ref()
            .is_none_or(|thread| thread.is_finished())
    }

    pub fn destroy(mut self, window: &mut Window) {
        if let Some(thread) = self.thread.take() {
            let _ = Arc::try_unwrap(thread).map(|handle| handle.join());
        }
        for id in self.ids.drain(..) {
            window.destroy_gpu_texture(id);
        }
    }
}

impl Drop for GpuVideo {
    fn drop(&mut self) {
        self.host.alive.store(false, Ordering::SeqCst);
        self.shared.lock().unwrap().stop = true;
        let _ = self.tx.send(Msg::Quit);
        // The window's teardown asks live threads to quit and waits for them before destroying
        // the renderer, so joining here is unnecessary.
        drop(self.thread.take());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    macro_rules! fake_gl_fn {
        ($name:ident($($arg:ty),*) -> ()) => {
            unsafe extern "C" fn $name($(_: $arg),*) {}
        };
        ($name:ident($($arg:ty),*) -> $ret:ty) => {
            unsafe extern "C" fn $name($(_: $arg),*) -> $ret {
                0 as $ret
            }
        };
    }

    fake_gl_fn!(fake_create_memory_objects(Glsizei, *mut Gluint) -> ());
    fake_gl_fn!(fake_import_memory_fd(Gluint, u64, Glenum, Glint) -> ());
    fake_gl_fn!(fake_texture_storage_mem_2d(Gluint, Glsizei, Glint, Glsizei, Glsizei, Gluint, u64) -> ());
    fake_gl_fn!(fake_delete_memory_objects(Glsizei, *const Gluint) -> ());
    fake_gl_fn!(fake_create_textures(Glenum, Glsizei, *mut Gluint) -> ());
    fake_gl_fn!(fake_delete_textures(Glsizei, *const Gluint) -> ());
    fake_gl_fn!(fake_bind_texture(Glenum, Gluint) -> ());
    fake_gl_fn!(fake_tex_parameter_i(Glenum, Glenum, Glint) -> ());
    fake_gl_fn!(fake_create_framebuffers(Glsizei, *mut Gluint) -> ());
    fake_gl_fn!(fake_delete_framebuffers(Glsizei, *const Gluint) -> ());
    fake_gl_fn!(fake_bind_framebuffer(Glenum, Gluint) -> ());
    fake_gl_fn!(fake_framebuffer_texture_2d(Glenum, Glenum, Glenum, Gluint, Glint) -> ());
    fake_gl_fn!(fake_check_framebuffer_status(Glenum) -> Glenum);
    fake_gl_fn!(fake_finish() -> ());
    fake_gl_fn!(fake_get_error() -> Glenum);
    fake_gl_fn!(fake_get_string(Glenum) -> *const u8);
    fake_gl_fn!(fake_gen_semaphores(Glsizei, *mut Gluint) -> ());
    fake_gl_fn!(fake_delete_semaphores(Glsizei, *const Gluint) -> ());
    fake_gl_fn!(fake_import_semaphore_fd(Gluint, Glenum, Glint) -> ());
    fake_gl_fn!(fake_signal_semaphore(Gluint, Gluint, *const Gluint, Gluint, *const Gluint, *const Glenum) -> ());
    fake_gl_fn!(fake_flush() -> ());

    fn fake_gl() -> Gl {
        Gl {
            create_memory_objects: fake_create_memory_objects,
            import_memory_fd: fake_import_memory_fd,
            texture_storage_mem_2d: fake_texture_storage_mem_2d,
            delete_memory_objects: fake_delete_memory_objects,
            create_textures: fake_create_textures,
            delete_textures: fake_delete_textures,
            bind_texture: fake_bind_texture,
            tex_parameter_i: fake_tex_parameter_i,
            create_framebuffers: fake_create_framebuffers,
            delete_framebuffers: fake_delete_framebuffers,
            bind_framebuffer: fake_bind_framebuffer,
            framebuffer_texture_2d: fake_framebuffer_texture_2d,
            check_framebuffer_status: fake_check_framebuffer_status,
            finish: fake_finish,
            get_error: fake_get_error,
            get_string: fake_get_string,
            gen_semaphores: fake_gen_semaphores,
            delete_semaphores: fake_delete_semaphores,
            import_semaphore_fd: fake_import_semaphore_fd,
            signal_semaphore: fake_signal_semaphore,
            flush: fake_flush,
        }
    }

    #[test]
    fn hidden_player_can_prime_only_the_first_pair() {
        let mut state = SharedState::default();
        assert!(can_prepare_frame(&state, false));
        assert!(!can_prepare_frame(&state, true));
        state.visible = true;
        assert!(can_prepare_frame(&state, true));
        state.stop = true;
        assert!(!can_prepare_frame(&state, false));
        assert!(!can_prepare_frame(&state, true));
    }

    #[test]
    fn refresh_retires_adopted_frame_hidden_before_submission() {
        let free = GpuTextureFree::new();
        let mut state = SharedState::default();
        state.slots[1] = Some(SlotMeta {
            id: GpuTextureId(1),
            width: 320,
            height: 240,
            free: free.clone(),
        });
        state.current = Some(1);
        assert!(free.take_if_free());
        free.set_ready();
        assert!(state.retire_on_refresh());
        assert!(!free.take_if_free()); // Never recycle a signaled semaphore.
        free.mark_sampled();
        assert!(!state.retire_on_refresh());
        free.release_sampled();
        assert!(!state.retire_on_refresh());
        state.ready = Some(0);
        assert!(state.retire_on_refresh());
    }

    #[test]
    fn stop_retires_ready_slot_so_same_size_restart_can_render() {
        let gl = fake_gl();
        let free1 = GpuTextureFree::new();
        free1.set_ready();
        let old_ready = free1.clone();
        let mut slots = [
            Some(GlSlot {
                fbo: 1,
                texture: 2,
                memory: 3,
                ready: 4,
                free: GpuTextureFree::new(),
            }),
            Some(GlSlot {
                fbo: 5,
                texture: 6,
                memory: 7,
                ready: 8,
                free: free1,
            }),
        ];
        let mut slots_size = Some((320, 240));
        let shared = Arc::new(Mutex::new(SharedState {
            current: Some(0),
            ready: Some(1),
            slot_size: Some((320, 240)),
            wanted: Some((320, 240)),
            gamma_deadline: Some(std::time::Instant::now()),
            ..Default::default()
        }));
        let lib: Option<LibMpv> = None;
        let mut playing: Option<Playing> = None;
        let factory: Option<GpuTextureFactory> = None;
        let mut pending = true;
        stop_and_retire(
            &gl,
            &lib,
            &mut playing,
            &factory,
            &mut slots,
            &mut slots_size,
            &shared,
            &mut pending,
        );
        assert!(slots.iter().all(Option::is_none));
        assert_eq!(slots_size, None);
        assert!(!pending);
        {
            let state = shared.lock().unwrap();
            assert_eq!(state.ready, None);
            assert_eq!(state.current, None);
            assert_eq!(state.slot_size, None);
            assert_eq!(state.wanted, None);
            assert_eq!(state.gamma_deadline, None);
        }
        // The old Ready slot was stranded; the retired pair must not be reused.
        assert!(!old_ready.take_if_free());
        // A retry before the new player reports dimensions must not allocate another pair.
        assert_eq!(slot_request(&shared, slots_size), None);
        // Once the new same-size frame arrives, a fresh pair is requested.
        shared.lock().unwrap().wanted = Some((320, 240));
        assert_eq!(slot_request(&shared, slots_size), Some((320, 240)));
        let fresh = [GpuTextureFree::new(), GpuTextureFree::new()];
        let slot = free_slot(None, None).unwrap();
        assert!(fresh[slot].take_if_free());
        fresh[slot].set_ready();
        assert!(fresh[1 - slot].take_if_free());
    }

    #[test]
    fn container_dimensions_allow_slow_decode_without_extending_the_deadline() {
        use std::time::{Duration, Instant};
        let now = Instant::now();
        let startup = gamma_deadline(None, false, now);
        let later = now + Duration::from_secs(3);
        assert!(startup > later);
        assert_eq!(gamma_deadline(Some(startup), false, later), startup);
        let decoded = gamma_deadline(Some(startup), true, later);
        assert_eq!(decoded, later + Duration::from_secs(1));
        assert_eq!(gamma_deadline(Some(decoded), true, decoded), decoded);
    }

    #[test]
    fn video_metadata_waits_for_format_and_rechecks_same_size_hdr() {
        let mut params = VideoParams {
            width: Some(1920),
            height: Some(1080),
            gamma: None,
            has_pixel_format: false,
        };
        assert_eq!(video_dimensions(&params), Ok(None));
        params.gamma = Some("bt.1886".into());
        assert_eq!(video_dimensions(&params), Ok(Some((1920, 1080))));
        params.height = None;
        assert_eq!(video_dimensions(&params), Ok(None));
        params.height = Some(1080);
        params.gamma = Some("pq".into());
        assert!(matches!(video_dimensions(&params), Err(GpuFallback::Hdr(_))));
        params.gamma = Some("bt.1886".into());
        params.width = Some(99999);
        assert!(matches!(video_dimensions(&params), Err(GpuFallback::Failure(_))));
    }

    #[test]
    fn burst_of_updates_queues_one_wake_and_rearms_after_drain() {
        let (tx, rx) = channel();
        let wake = UpdateWake {
            tx,
            queued: AtomicBool::new(false),
        };
        let data = (&wake as *const UpdateWake).cast_mut().cast();
        for _ in 0..100 {
            // SAFETY: the UpdateWake lives for the entire test.
            unsafe { on_update(data) };
        }
        assert!(matches!(rx.try_recv(), Ok(Msg::Update)));
        assert!(rx.try_recv().is_err());
        wake.queued.store(false, Ordering::Release);
        unsafe { on_update(data) };
        assert!(matches!(rx.try_recv(), Ok(Msg::Update)));
    }

    #[test]
    fn hdr_gamma_uses_native_fallback() {
        assert_eq!(hdr_fallback_error("bt.1886"), None);
        assert_eq!(
            hdr_fallback_error("pq"),
            Some("HDR video (gamma pq) uses native playback".into())
        );
        assert_eq!(
            hdr_fallback_error("hlg"),
            Some("HDR video (gamma hlg) uses native playback".into())
        );
    }

    #[test]
    fn busy_texture_allows_commands_and_retries_once_after_last_sample() {
        let (tx, rx) = channel();
        let mut retry = SlotRetry::new(tx.clone());
        let free = GpuTextureFree::new();
        assert!(retry.claim(&free));
        free.set_ready();
        free.mark_sampled();
        free.mark_sampled();
        assert!(!retry.claim(&free));
        let deadline = retry.deadline.unwrap();
        assert!(!retry.claim(&free));
        assert_eq!(retry.deadline, Some(deadline));
        tx.send(Msg::Command(vec!["pause".into()])).unwrap();
        let mut seeks = 0;
        assert!(matches!(
            next_message(&rx, true, &mut seeks, retry.deadline),
            Some(Msg::Command(_))
        ));
        free.release_sampled();
        assert!(rx.try_recv().is_err());
        free.release_sampled();
        assert!(matches!(rx.try_recv(), Ok(Msg::Retry)));
        assert!(retry.claim(&free));
        assert!(retry.deadline.is_none());
        free.set_free();
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn unsampled_and_aborted_frames_wake_a_waiting_producer() {
        let (tx, rx) = channel();
        let mut retry = SlotRetry::new(tx);
        let free = GpuTextureFree::new();
        assert!(retry.claim(&free));
        free.set_ready();
        assert!(!retry.claim(&free));
        free.release_if_ready();
        assert!(matches!(rx.try_recv(), Ok(Msg::Retry)));
        assert!(retry.claim(&free));
        assert!(!retry.claim(&free));
        free.release_if_ready();
        assert!(rx.try_recv().is_err());
        free.set_free();
        assert!(matches!(rx.try_recv(), Ok(Msg::Retry)));
        assert!(retry.claim(&free));
    }

    #[test]
    fn poster_stays_until_the_first_or_replacement_picture() {
        let mut state = SharedState { visible: true, ..Default::default() };
        assert!(state.waiting_for_picture());
        state.ready = Some(0);
        assert!(!state.waiting_for_picture());
        state.current = state.ready.take();
        assert!(!state.waiting_for_picture());
        state.refreshing = true;
        state.ready = Some(1);
        assert!(state.waiting_for_picture());
        state.visible = false;
        assert!(!state.waiting_for_picture());
        state.visible = true;
        state.stop = true;
        assert!(!state.waiting_for_picture());
    }

    #[test]
    fn paint_before_wake_skips_only_the_consumed_frame() {
        let mut state = SharedState {
            visible: true,
            current: Some(0),
            frame_wake: true,
            ..Default::default()
        };
        assert!(state.take_painted_wake());
        assert!(!state.take_painted_wake());

        state.frame_wake = true;
        state.ready = Some(1);
        assert!(!state.take_painted_wake());
        state.ready = None;
        assert!(!state.take_painted_wake());

        state.frame_wake = true;
        state.refreshing = true;
        assert!(!state.take_painted_wake());
        state.refreshing = false;
        state.frame_wake = true;
        state.error = Some(GpuFallback::Failure("test".into()));
        assert!(!state.take_painted_wake());
    }

    #[test]
    fn free_slot_never_overwrites_current_or_ready() {
        assert_eq!(free_slot(None, None), Some(0));
        assert_eq!(free_slot(Some(0), None), Some(1));
        assert_eq!(free_slot(Some(1), None), Some(0));
        assert_eq!(free_slot(None, Some(0)), None);
        assert_eq!(free_slot(Some(0), Some(1)), None);
        assert_eq!(free_slot(Some(1), Some(0)), None);
    }

    #[test]
    fn paused_resize_wakes_without_a_frame_and_preserves_queued_commands() {
        let (tx, rx) = channel();
        let mut seeks = 0;
        tx.send(Msg::Retry).unwrap();
        let deadline = Some(std::time::Instant::now());
        assert!(matches!(next_message(&rx, false, &mut seeks, deadline), Some(Msg::Retry)));
        assert!(matches!(next_message(&rx, false, &mut seeks, deadline), Some(Msg::Resize)));
        drop(tx);
        assert!(next_message(&rx, false, &mut seeks, deadline).is_none());
    }

    #[test]
    fn texture_buckets_cover_the_visible_picture_without_upscaling_the_source() {
        let uhd = (3840, 2160);
        assert_eq!(texture_size(uhd, (640, 360), None), (960, 540));
        assert_eq!(texture_size(uhd, (1280, 900), None), (1280, 720));
        assert_eq!(texture_size(uhd, (2000, 720), None), (1280, 720));
        assert_eq!(texture_size(uhd, (3840, 2160), None), uhd);
        assert_eq!(texture_size((2160, 3840), (720, 1920), None), (720, 1280));
        assert_eq!(texture_size((320, 240), uhd, None), (320, 240));
        assert_eq!(texture_size((2560, 1440), (640, 360), None), (960, 540));
        assert_eq!(texture_size((1280, 720), (640, 360), None), (1280, 720));
        assert_eq!(texture_size((3839, 2159), (640, 360), None), (3839, 2159));
    }

    #[test]
    fn small_panes_can_quarter_hd_texture_memory_without_undersampling() {
        let hd = (1920, 1080);
        let half = (960, 540);
        assert_eq!(texture_size(hd, (640, 360), None), half);
        assert_eq!(texture_size(hd, (1300, 540), None), half);
        assert_eq!(texture_size(hd, (960, 900), None), half);
        assert_eq!(texture_size((1080, 1920), (540, 1200), None), (540, 960));
        assert_eq!(texture_size(hd, (961, 541), Some(half)), hd);
        assert_eq!(texture_size(hd, (950, 535), Some(hd)), hd);
        assert_eq!(texture_size(hd, (900, 480), Some(hd)), half);
        assert_eq!(texture_size(hd, hd, Some(half)), hd);
    }

    #[test]
    fn pane_grows_immediately_and_does_not_oscillate_at_a_bucket_edge() {
        let uhd = (3840, 2160);
        let small = (960, 540);
        let larger = texture_size(uhd, (961, 600), Some(small));
        assert_eq!(larger, (1280, 720));
        assert_eq!(texture_size(uhd, (959, 600), Some(larger)), larger);
        assert_eq!(texture_size(uhd, (800, 600), Some(larger)), small);
    }

    #[test]
    fn do_not_allocate_again_while_the_ui_registers_a_pair() {
        let shared = Arc::new(Mutex::new(SharedState {
            wanted: Some((1280, 720)),
            ..Default::default()
        }));
        let producer = Some((960, 540));
        assert_eq!(slot_request(&shared, producer), None);
        shared.lock().unwrap().slot_size = producer;
        assert_eq!(slot_request(&shared, producer), Some((1280, 720)));
    }

    #[test]
    fn fit_rect_preserves_aspect_and_centers_in_wide_and_tall_panes() {
        assert_eq!(
            fit_rect((0, 0, 800, 600), (320, 240)),
            (0.0, 0.0, 800.0, 600.0)
        );
        let (x, y, w, h) = fit_rect((10, 20, 800, 800), (16, 9));
        assert_eq!((x, y, w, h), (10.0, 195.0, 800.0, 450.0));
        let (x, y, w, h) = fit_rect((0, 0, 400, 800), (16, 9));
        assert_eq!((x, y, w, h), (0.0, 287.5, 400.0, 225.0));
    }

    #[test]
    fn chroma_tracks_downscaled_uhd_without_per_frame_commands() {
        let mut policy = ChromaScaling::new(&[("gpu-hwdec-interop".into(), "vaapi".into())]);
        let hd = (1920, 1080);
        let uhd = (3840, 2160);
        assert_eq!(policy.change(hd, (827, 372)), None);
        assert_eq!(policy.change(uhd, (2560, 1440)), None);
        assert_eq!(policy.change(uhd, hd), Some("bilinear"));
        assert_eq!(policy.change(uhd, (827, 372)), None);
        assert_eq!(policy.change(uhd, uhd), Some(""));
        assert_eq!(policy.change(uhd, uhd), None);
        assert_eq!(policy.change((2160, 3840), (1920, 1080)), Some("bilinear"));
        assert_eq!(policy.change(hd, (827, 372)), Some(""));
    }

    #[test]
    fn chroma_leaves_other_decoders_and_user_options_alone() {
        let mut other = ChromaScaling::new(&[]);
        assert_eq!(other.change((3840, 2160), (827, 372)), None);
        for key in [
            "cscale", "scale", "dscale", "cscale-radius", "profile", "include", "config", "config-dir",
        ] {
            let mut policy = ChromaScaling::new(&[
                ("gpu-hwdec-interop".into(), "vaapi".into()),
                (key.into(), "custom".into()),
            ]);
            assert_eq!(policy.change((3840, 2160), (827, 372)), None, "{key}");
        }
    }

    #[test]
    fn frame_dimensions_are_bounded() {
        assert_eq!(validate_dimensions(1920, 1080), Ok((1920, 1080)));
        assert_eq!(validate_dimensions(7680, 4320), Ok((7680, 4320)));
        assert_eq!(validate_dimensions(8192, 4320), Ok((8192, 4320)));
        assert!(validate_dimensions(0, 1080).is_err());
        assert!(validate_dimensions(-1, 1080).is_err());
        assert!(validate_dimensions(8193, 1080).is_err());
        assert!(validate_dimensions(8192, 8192).is_err());
        assert!(validate_dimensions(1 << 40, 1).is_err());
    }

    #[test]
    fn timed_out_window_wait_keeps_worker_visible_to_process_exit() {
        let shared = Arc::new(Mutex::new(SharedState::default()));
        let (tx, rx) = channel();
        let id = NEXT_LIVE_ID.fetch_add(1, Ordering::Relaxed);
        let thread = Arc::new(std::thread::spawn(move || {
            let _ = rx.recv_timeout(std::time::Duration::from_secs(5));
            forget_live(id);
        }));
        register(id, Arc::clone(&thread), shared, tx.clone());
        assert!(!join_live(0));
        assert!(!join_live(0));
        tx.send(Msg::Quit).unwrap();
        assert!(join_live(1_000));
        assert!(!LIVE.lock().unwrap().iter().any(|entry| entry.0 == id));
    }

    #[test]
    fn live_registry_prunes_exited_threads() {
        let shared = Arc::new(Mutex::new(SharedState::default()));
        let (tx, _rx) = channel();
        let thread = Arc::new(std::thread::spawn(|| {}));
        while !thread.is_finished() {
            std::thread::yield_now();
        }
        let id = NEXT_LIVE_ID.fetch_add(1, Ordering::Relaxed);
        register(id, Arc::clone(&thread), shared.clone(), tx.clone());
        assert!(LIVE.lock().unwrap().iter().any(|entry| entry.0 == id));
        forget_live(id);
        assert!(!LIVE.lock().unwrap().iter().any(|entry| entry.0 == id));

        shared.lock().unwrap().quit = true;
        let id = NEXT_LIVE_ID.fetch_add(1, Ordering::Relaxed);
        register(id, thread, shared, tx);
        assert!(!LIVE.lock().unwrap().iter().any(|entry| entry.0 == id));
    }
}
