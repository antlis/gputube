//! mpv as a library (`libmpv`), loaded at run time: the player the app runs inside its own process.
//! Under Wayland it draws the video itself (see `embed_wayland.rs`), under X11 mpv draws into the
//! window it is given (`Inline`). Only what that needs is declared; the rest of the app still talks
//! to mpv over its IPC socket, as with the mpv program.

use libloading::Library;
use std::ffi::{CStr, CString, c_char, c_int, c_void};

pub const RENDER_PARAM_API_TYPE: c_int = 1;
pub const RENDER_PARAM_OPENGL_INIT_PARAMS: c_int = 2;
pub const RENDER_PARAM_OPENGL_FBO: c_int = 3;
pub const RENDER_PARAM_FLIP_Y: c_int = 4;
pub const RENDER_PARAM_WL_DISPLAY: c_int = 9;
const RENDER_PARAM_DRM_DISPLAY_V2: c_int = 16;

// mpv/render_gl.h: mpv_opengl_drm_params_v2. Only render_fd is needed
// for decoder interop. The compositor owns modesetting and scanout.
#[repr(C)]
struct DrmParams {
    fd: c_int,
    crtc_id: c_int,
    connector_id: c_int,
    atomic_request_ptr: *mut *mut c_void,
    render_fd: c_int,
}

/// `mpv_render_context_update` says a new frame is due.
pub const RENDER_UPDATE_FRAME: u64 = 1;
const MPV_FORMAT_STRING: c_int = 1;
const MPV_FORMAT_INT64: c_int = 4;
/// GL internal format of the RGBA8 shared video textures (`GL_RGBA8`).
pub const GL_RGBA8: c_int = 0x8058;

#[repr(C)]
pub struct RenderParam {
    pub kind: c_int,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct OpenglInitParams {
    pub get_proc_address: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
    pub ctx: *mut c_void,
}

#[repr(C)]
pub struct OpenglFbo {
    pub fbo: c_int,
    pub w: c_int,
    pub h: c_int,
    pub internal_format: c_int,
}

// Layouts and event IDs from mpv/client.h. Event data is borrowed only until
// the next mpv_wait_event, so copy the fields before advancing the queue.
#[repr(C)]
struct Event {
    id: c_int,
    error: c_int,
    userdata: u64,
    data: *const c_void,
}

#[repr(C)]
struct Property {
    name: *const c_char,
    format: c_int,
    data: *const c_void,
}

#[derive(Default)]
pub(super) struct VideoParams {
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub gamma: Option<String>,
    pub has_pixel_format: bool,
}

const WIDTH: u64 = 1;
const HEIGHT: u64 = 2;
const GAMMA: u64 = 3;
const LOAD_FILE: u64 = 4;
const PAUSE: u64 = 5;
const PIXEL_FORMAT: u64 = 6;
const EVENT_NONE: c_int = 0;
const EVENT_COMMAND_REPLY: c_int = 5;
const EVENT_SEEK: c_int = 20;
const EVENT_PROPERTY_CHANGE: c_int = 22;
const EVENT_QUEUE_OVERFLOW: c_int = 24;

pub struct LibMpv {
    _lib: Library,
    create: unsafe extern "C" fn() -> *mut c_void,
    set_option_string: unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int,
    initialize: unsafe extern "C" fn(*mut c_void) -> c_int,
    terminate_destroy: unsafe extern "C" fn(*mut c_void),
    command: unsafe extern "C" fn(*mut c_void, *mut *const c_char) -> c_int,
    command_async: unsafe extern "C" fn(*mut c_void, u64, *mut *const c_char) -> c_int,
    observe: unsafe extern "C" fn(*mut c_void, u64, *const c_char, c_int) -> c_int,
    wait_event: unsafe extern "C" fn(*mut c_void, f64) -> *const Event,
    set_wakeup: unsafe extern "C" fn(*mut c_void, unsafe extern "C" fn(*mut c_void), *mut c_void),
    error_string: unsafe extern "C" fn(c_int) -> *const c_char,
    render_create: unsafe extern "C" fn(*mut *mut c_void, *mut c_void, *mut RenderParam) -> c_int,
    render_free: unsafe extern "C" fn(*mut c_void),
    render_set_update_callback: unsafe extern "C" fn(*mut c_void, Option<unsafe extern "C" fn(*mut c_void)>, *mut c_void),
    render_update: unsafe extern "C" fn(*mut c_void) -> u64,
    render: unsafe extern "C" fn(*mut c_void, *mut RenderParam) -> c_int,
    render_report_swap: unsafe extern "C" fn(*mut c_void),
}

impl LibMpv {
    /// `GPUTUBE_LIBMPV` (a path: the Nix package sets it), else the system's `libmpv.so.2`.
    pub fn load() -> Result<Self, String> {
        let mut names: Vec<String> = std::env::var("GPUTUBE_LIBMPV").ok().into_iter().collect();
        names.extend(["libmpv.so.2".to_string(), "libmpv.so.1".to_string()]);
        let mut tried = Vec::new();
        for name in names {
            // SAFETY: loading a shared library runs its initialisers, as any dynamic linking does.
            match unsafe { Library::new(&name) } {
                Ok(lib) => return Self::bind(lib),
                Err(e) => tried.push(e.to_string()),
            }
        }
        Err(format!("libmpv not found ({})", tried.join("; ")))
    }

    fn bind(lib: Library) -> Result<Self, String> {
        // SAFETY: the signatures are those of mpv's client.h and render.h; the pointers stay valid
        // as long as `_lib` is held, which is as long as this struct.
        unsafe {
            macro_rules! sym {
                ($name:literal) => {
                    *lib.get(concat!($name, "\0").as_bytes()).map_err(|e| format!("{}: {e}", $name))?
                };
            }
            Ok(Self {
                create: sym!("mpv_create"),
                set_option_string: sym!("mpv_set_option_string"),
                initialize: sym!("mpv_initialize"),
                terminate_destroy: sym!("mpv_terminate_destroy"),
                command: sym!("mpv_command"),
                command_async: sym!("mpv_command_async"),
                observe: sym!("mpv_observe_property"),
                wait_event: sym!("mpv_wait_event"),
                set_wakeup: sym!("mpv_set_wakeup_callback"),
                error_string: sym!("mpv_error_string"),
                render_create: sym!("mpv_render_context_create"),
                render_free: sym!("mpv_render_context_free"),
                render_set_update_callback: sym!("mpv_render_context_set_update_callback"),
                render_update: sym!("mpv_render_context_update"),
                render: sym!("mpv_render_context_render"),
                render_report_swap: sym!("mpv_render_context_report_swap"),
                _lib: lib,
            })
        }
    }

    pub fn error(&self, code: c_int) -> String {
        // SAFETY: mpv_error_string returns a static NUL-terminated string.
        unsafe { CStr::from_ptr((self.error_string)(code)).to_string_lossy().into_owned() }
    }

    /// A player that isn't started yet: set its options, then `initialize`.
    pub fn create(&self) -> Result<*mut c_void, String> {
        // mpv's client API refuses to create a player unless LC_NUMERIC is "C".
        // SAFETY: setlocale with a static NUL-terminated string; mpv requires this global change.
        unsafe { libc::setlocale(libc::LC_NUMERIC, c"C".as_ptr()) };
        // SAFETY: no arguments; the handle is freed by `terminate_destroy`.
        let handle = unsafe { (self.create)() };
        if handle.is_null() { Err("mpv_create failed".into()) } else { Ok(handle) }
    }

    pub fn set_option(&self, handle: *mut c_void, name: &str, value: &str) -> Result<(), String> {
        let (n, v) = (CString::new(name).map_err(|e| e.to_string())?, CString::new(value).map_err(|e| e.to_string())?);
        // SAFETY: `handle` is live; both strings are NUL-terminated and outlive the call.
        let code = unsafe { (self.set_option_string)(handle, n.as_ptr(), v.as_ptr()) };
        if code < 0 { Err(format!("{name}={value}: {}", self.error(code))) } else { Ok(()) }
    }

    pub fn initialize(&self, handle: *mut c_void) -> Result<(), String> {
        // SAFETY: `handle` is live and not initialized yet.
        let code = unsafe { (self.initialize)(handle) };
        if code < 0 { Err(format!("mpv_initialize: {}", self.error(code))) } else { Ok(()) }
    }

    /// Run a command ("loadfile", url, ...).
    pub fn command(&self, handle: *mut c_void, args: &[&str]) -> Result<(), String> {
        self.send_command(handle, args, false)
    }

    pub(super) fn command_async(&self, handle: *mut c_void, args: &[&str]) -> Result<(), String> {
        self.send_command(handle, args, true)
    }

    fn send_command(
        &self,
        handle: *mut c_void,
        args: &[&str],
        asynchronous: bool,
    ) -> Result<(), String> {
        let owned: Vec<CString> = args
            .iter()
            .map(|a| CString::new(*a).unwrap_or_default())
            .collect();
        let mut ptrs: Vec<*const c_char> = owned.iter().map(|c| c.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        // SAFETY: a NULL-terminated array of NUL-terminated strings, alive for the call.
        let code = unsafe {
            if asynchronous {
                let tag = if args.first() == Some(&"loadfile") {
                    LOAD_FILE
                } else {
                    0
                };
                (self.command_async)(handle, tag, ptrs.as_mut_ptr())
            } else {
                (self.command)(handle, ptrs.as_mut_ptr())
            }
        };
        if code < 0 {
            Err(format!(
                "{}: {}",
                args.first().unwrap_or(&""),
                self.error(code)
            ))
        } else {
            Ok(())
        }
    }

    /// Avoid synchronous property queries on the GL thread. The mpv core can
    /// itself be waiting for this thread to render a frame during a seek.
    pub(super) fn watch_video(
        &self,
        handle: *mut c_void,
        callback: unsafe extern "C" fn(*mut c_void),
        data: *mut c_void,
    ) -> Result<(), String> {
        for (id, name, format) in [
            (WIDTH, c"dwidth", MPV_FORMAT_INT64),
            (HEIGHT, c"dheight", MPV_FORMAT_INT64),
            (GAMMA, c"video-params/gamma", MPV_FORMAT_STRING),
        ] {
            // SAFETY: the initialized handle and static property name are valid.
            let code = unsafe { (self.observe)(handle, id, name.as_ptr(), format) };
            if code < 0 {
                return Err(format!("observe {name:?}: {}", self.error(code)));
            }
        }
        // Container dimensions can arrive seconds before the first decoded frame.
        // Older mpv builds can use the longer startup deadline if this is unavailable.
        // SAFETY: the initialized handle and static property name are valid.
        unsafe {
            (self.observe)(
                handle,
                PIXEL_FORMAT,
                c"video-params/pixelformat".as_ptr(),
                MPV_FORMAT_STRING,
            )
        };
        // This is a hint to refresh the current player over IPC. If observation
        // is unavailable, the ordinary state poll still covers pause changes.
        // SAFETY: the initialized handle and static property name are valid.
        unsafe { (self.observe)(handle, PAUSE, c"pause".as_ptr(), MPV_FORMAT_STRING) };
        // SAFETY: Playing owns the callback data through terminate_destroy.
        unsafe { (self.set_wakeup)(handle, callback, data) };
        Ok(())
    }

    /// Returns the number of seek events, including seeks issued over IPC.
    pub(super) fn drain_video_events(
        &self,
        handle: *mut c_void,
        params: &mut VideoParams,
        wake_poll: &async_channel::Sender<()>,
    ) -> Result<u8, String> {
        let mut seeks = 0u8;
        loop {
            // SAFETY: this is the handle's only reader. Zero timeout is required
            // on a render thread. No borrowed data escapes the current iteration.
            let event = unsafe { &*(self.wait_event)(handle, 0.0) };
            match event.id {
                EVENT_NONE => return Ok(seeks),
                EVENT_SEEK => seeks = seeks.saturating_add(1),
                EVENT_QUEUE_OVERFLOW => return Err("mpv event queue overflow".into()),
                EVENT_COMMAND_REPLY if event.userdata == LOAD_FILE && event.error < 0 => {
                    return Err(format!("loadfile: {}", self.error(event.error)));
                }
                EVENT_PROPERTY_CHANGE if event.userdata == PAUSE => {
                    // Coalesce bursts. Never wait for IPC or the UI on the GL thread.
                    super::trace_pause("event");
                    let _ = wake_poll.try_send(());
                }
                EVENT_PROPERTY_CHANGE => {
                    // SAFETY: mpv_event_property::data has the requested type or
                    // format NONE with a null pointer if the property disappeared.
                    let prop = unsafe { &*event.data.cast::<Property>() };
                    let number = || {
                        (prop.format == MPV_FORMAT_INT64 && !prop.data.is_null())
                            .then(|| unsafe { *prop.data.cast::<i64>() })
                    };
                    match event.userdata {
                        WIDTH => params.width = number(),
                        HEIGHT => params.height = number(),
                        PIXEL_FORMAT => {
                            params.has_pixel_format =
                                prop.format == MPV_FORMAT_STRING && !prop.data.is_null();
                        }
                        GAMMA => {
                            params.gamma =
                                if prop.format == MPV_FORMAT_STRING && !prop.data.is_null() {
                                    // MPV_FORMAT_STRING returns a pointer to a char pointer.
                                    let ptr = unsafe { *prop.data.cast::<*const c_char>() };
                                    (!ptr.is_null()).then(|| {
                                        unsafe { CStr::from_ptr(ptr) }
                                            .to_string_lossy()
                                            .into_owned()
                                    })
                                } else {
                                    None
                                };
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }

    /// Stop the player and free it; waits for it to finish. The render context must be gone.
    pub fn terminate_destroy(&self, handle: *mut c_void) {
        // SAFETY: `handle` is live and not used again.
        unsafe { (self.terminate_destroy)(handle) }
    }

    /// A render context drawing with OpenGL into whatever framebuffer is current. Call it with
    /// the GL context current. `wl_display` lets mpv use the hardware decoder's Wayland interop.
    pub fn render_context(
        &self,
        handle: *mut c_void,
        get_proc_address: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
        proc_ctx: *mut c_void,
        wl_display: *mut c_void,
        render_node: Option<&std::fs::File>,
    ) -> Result<*mut c_void, String> {
        let mut gl = OpenglInitParams { get_proc_address, ctx: proc_ctx };
        let api = CString::new("opengl").unwrap();
        let mut params = vec![
            RenderParam { kind: RENDER_PARAM_API_TYPE, data: api.as_ptr() as *mut c_void },
            RenderParam { kind: RENDER_PARAM_OPENGL_INIT_PARAMS, data: (&mut gl as *mut OpenglInitParams).cast() },
        ];
        // mpv copies the parameters, but borrows the fd for the context lifetime.
        let mut drm = render_node.map(|node| DrmParams {
            fd: -1,
            crtc_id: 0,
            connector_id: 0,
            atomic_request_ptr: std::ptr::null_mut(),
            render_fd: std::os::fd::AsRawFd::as_raw_fd(node),
        });
        if let Some(params_v2) = &mut drm {
            params.push(RenderParam {
                kind: RENDER_PARAM_DRM_DISPLAY_V2,
                data: std::ptr::from_mut(params_v2).cast(),
            });
        }
        if !wl_display.is_null() {
            params.push(RenderParam { kind: RENDER_PARAM_WL_DISPLAY, data: wl_display });
        }
        params.push(RenderParam { kind: 0, data: std::ptr::null_mut() });
        let mut ctx = std::ptr::null_mut();
        // SAFETY: the parameter array is terminated by an INVALID entry and, with `gl` and `api`,
        // lives through the call; libmpv copies what it needs.
        let code = unsafe { (self.render_create)(&mut ctx, handle, params.as_mut_ptr()) };
        if code < 0 { Err(format!("mpv_render_context_create: {}", self.error(code))) } else { Ok(ctx) }
    }

    /// `callback(data)` is called, from any thread, when `render_update` has something to say.
    pub fn render_set_update_callback(&self, ctx: *mut c_void, callback: unsafe extern "C" fn(*mut c_void), data: *mut c_void) {
        // SAFETY: `ctx` is live; the callback only wakes the render thread.
        unsafe { (self.render_set_update_callback)(ctx, Some(callback), data) }
    }

    pub fn render_update(&self, ctx: *mut c_void) -> u64 {
        // SAFETY: `ctx` is live; called from the render thread.
        unsafe { (self.render_update)(ctx) }
    }

    /// Draw the current frame into the default framebuffer of `w` x `h` pixels (upside down, as
    /// that framebuffer is).
    pub fn render(&self, ctx: *mut c_void, w: i32, h: i32) -> Result<(), String> {
        self.render_to(ctx, 0, w, h, 0, true)
    }

    /// Draw the current frame into the OpenGL framebuffer `fbo`, which is `w` x `h` pixels.
    pub fn render_to(&self, ctx: *mut c_void, fbo_id: i32, w: i32, h: i32, internal_format: c_int, flip_y: bool) -> Result<(), String> {
        let mut fbo = OpenglFbo { fbo: fbo_id, w, h, internal_format };
        let mut flip: c_int = if flip_y { 1 } else { 0 };
        let mut params = [
            RenderParam { kind: RENDER_PARAM_OPENGL_FBO, data: (&mut fbo as *mut OpenglFbo).cast() },
            RenderParam { kind: RENDER_PARAM_FLIP_Y, data: (&mut flip as *mut c_int).cast() },
            RenderParam { kind: 0, data: std::ptr::null_mut() },
        ];
        // SAFETY: as in `render_context`; the GL context is current on this thread.
        let code = unsafe { (self.render)(ctx, params.as_mut_ptr()) };
        if code < 0 { Err(format!("mpv_render_context_render: {}", self.error(code))) } else { Ok(()) }
    }

    /// Service the first render request without a target while mpv is
    /// waiting for the renderer before publishing the frame's color metadata.
    pub fn acknowledge_frame(&self, ctx: *mut c_void) -> Result<(), String> {
        const RENDER_PARAM_SKIP_RENDERING: c_int = 13;
        let mut skip: c_int = 1;
        let mut params = [
            RenderParam {
                kind: RENDER_PARAM_SKIP_RENDERING,
                data: (&mut skip as *mut c_int).cast(),
            },
            RenderParam {
                kind: 0,
                data: std::ptr::null_mut(),
            },
        ];
        // SAFETY: the render thread owns the current GL context and live ctx.
        // SKIP_RENDERING needs no FBO. Both parameters live through this call.
        let code = unsafe { (self.render)(ctx, params.as_mut_ptr()) };
        if code < 0 {
            return Err(format!("mpv_render_context_render: {}", self.error(code)));
        }
        self.render_report_swap(ctx);
        Ok(())
    }

    pub fn render_report_swap(&self, ctx: *mut c_void) {
        // SAFETY: `ctx` is live.
        unsafe { (self.render_report_swap)(ctx) }
    }

    pub fn render_free(&self, ctx: *mut c_void) {
        // SAFETY: `ctx` is live and not used again; the GL context is current.
        unsafe { (self.render_free)(ctx) }
    }
}

/// mpv in this process drawing into a window of its own (`wid`, X11): no render context and no
/// thread, libmpv does the drawing. Dropping it stops mpv and waits for it to finish.
pub struct Inline {
    lib: LibMpv,
    handle: *mut c_void,
}

// SAFETY: libmpv's client API may be used from any thread; `handle` is only used through `lib`.
unsafe impl Send for Inline {}

impl Inline {
    /// Start mpv with `options` (name, value) and load `url`.
    pub fn start(options: Vec<(String, String)>, url: &str) -> Result<Self, String> {
        let lib = LibMpv::load()?;
        let handle = lib.create()?;
        // From here on, dropping `inline` destroys the player.
        let inline = Self { lib, handle };
        for (name, value) in &options {
            if let Err(e) = inline.lib.set_option(handle, name, value) {
                eprintln!("gputube: mpv option {e}");
            }
        }
        inline.lib.initialize(handle)?;
        inline.lib.command(handle, &["loadfile", url])?;
        Ok(inline)
    }
}

impl Drop for Inline {
    fn drop(&mut self) {
        self.lib.terminate_destroy(self.handle);
    }
}
