/// Linux CLOCK_MONOTONIC microseconds, or zero when video tracing is off.
/// The external X Present observer uses the same clock for event receipt.
#[cfg(target_os = "linux")]
#[inline]
pub fn video_trace_us() -> u64 {
    static ENABLED: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        std::env::var_os("GPUTUBE_FRAME_TRACE").as_deref() == Some(std::ffi::OsStr::new("1"))
    });
    if !*ENABLED {
        return 0;
    }
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: ts is writable and clock_gettime does not retain the pointer.
    if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) } != 0 {
        return 0;
    }
    ts.tv_sec as u64 * 1_000_000 + ts.tv_nsec as u64 / 1_000
}

/// Identifies a GPU texture owned by a window's renderer.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct GpuTextureId(pub u32);

/// A hook the embedder sets so window teardown can stop GPU video render threads before the
/// renderer's Vulkan device dies. Registered once at startup; `None` when the embedder has no
/// GPU video (or another platform).
static GPU_VIDEO_QUIT: std::sync::OnceLock<fn()> = std::sync::OnceLock::new();
static GPU_VIDEO_JOIN: std::sync::OnceLock<fn(u32) -> bool> = std::sync::OnceLock::new();

/// Register the embedder's render-thread shutdown hook.
pub fn set_gpu_video_quit(quit: fn()) {
    let _ = GPU_VIDEO_QUIT.set(quit);
}

/// Register the embedder's hook that waits for GPU video render threads to finish cleanup.
pub fn set_gpu_video_join(join: fn(u32) -> bool) {
    let _ = GPU_VIDEO_JOIN.set(join);
}

/// Ask the embedder's GPU video render threads to stop without waiting for them.
pub fn gputube_gpu_video_quit() {
    if let Some(quit) = GPU_VIDEO_QUIT.get() {
        quit();
    }
}

/// Wait up to `timeout_ms` for the GPU video render threads signalled by
/// `gputube_gpu_video_quit` to finish. Returns false if any is still running.
pub fn gputube_gpu_video_join(timeout_ms: u32) -> bool {
    match GPU_VIDEO_JOIN.get() {
        Some(join) => join(timeout_ms),
        None => true,
    }
}

impl GpuTextureId {
    /// Raw numeric id, used by the scene's GPU texture primitive.
    pub fn raw(self) -> u32 {
        self.0
    }
}

/// A cloneable handle to a window renderer's GPU context.
///
/// Allocating an external texture with it runs on the calling thread, so a video producer can
/// create textures off the UI thread and hand the finished handles back for registration.
#[cfg(target_os = "linux")]
#[derive(Clone)]
pub struct GpuTextureFactory {
    pub(crate) gpu: std::sync::Arc<blade_graphics::Context>,
}

#[cfg(target_os = "linux")]
#[derive(Clone, Copy, PartialEq, Eq)]
enum GpuTextureFreeState {
    Free,
    Producing,
    Ready,
    Sampled(u32),
}

#[cfg(target_os = "linux")]
struct Slot {
    state: GpuTextureFreeState,
    retry: Option<std::sync::Arc<dyn Fn() + Send + Sync>>,
}

/// Shared handshake between a video producer and the renderer for reusing an external texture.
#[cfg(target_os = "linux")]
#[derive(Clone)]
pub struct GpuTextureFree {
    inner: std::sync::Arc<(std::sync::Mutex<Slot>, std::sync::Condvar)>,
}

#[cfg(target_os = "linux")]
impl GpuTextureFree {
    /// Create a free texture slot.
    pub fn new() -> Self {
        Self {
            inner: std::sync::Arc::new((
                std::sync::Mutex::new(Slot {
                    state: GpuTextureFreeState::Free,
                    retry: None,
                }),
                std::sync::Condvar::new(),
            )),
        }
    }

    /// Claim the texture for the producer if it is free.
    pub fn take_if_free(&self) -> bool {
        self.claim(None)
    }

    /// Claim the texture or arm a one-shot release notification for its single
    /// producer. Repeated attempts coalesce. The callback must not block.
    pub fn take_or_notify(&self, retry: &std::sync::Arc<dyn Fn() + Send + Sync>) -> bool {
        self.claim(Some(retry))
    }

    fn claim(&self, retry: Option<&std::sync::Arc<dyn Fn() + Send + Sync>>) -> bool {
        let mut slot = self.inner.0.lock().unwrap();
        if slot.state == GpuTextureFreeState::Free {
            slot.state = GpuTextureFreeState::Producing;
            true
        } else {
            // Arm under the same lock as release so a fast GPU cannot race us.
            if let Some(retry) = retry {
                slot.retry = Some(retry.clone());
            }
            false
        }
    }

    /// The producer signaled the texture but no draw has sampled it yet.
    /// This snapshot does not claim the texture or consume its semaphore.
    pub fn is_unsampled(&self) -> bool {
        self.inner.0.lock().unwrap().state == GpuTextureFreeState::Ready
    }

    /// Mark the texture ready for the renderer to sample.
    pub fn set_ready(&self) {
        self.inner.0.lock().unwrap().state = GpuTextureFreeState::Ready;
    }

    fn release(&self, mut slot: std::sync::MutexGuard<'_, Slot>) {
        slot.state = GpuTextureFreeState::Free;
        let retry = slot.retry.take();
        drop(slot);
        self.inner.1.notify_all();
        if let Some(retry) = retry {
            retry();
        }
    }

    /// Release the texture unconditionally, for example after a producer error.
    pub fn set_free(&self) {
        self.release(self.inner.0.lock().unwrap());
    }

    /// Release a ready texture the renderer never sampled.
    pub fn release_if_ready(&self) {
        let slot = self.inner.0.lock().unwrap();
        if slot.state == GpuTextureFreeState::Ready {
            self.release(slot);
        }
    }

    /// Record that the current submitted frame samples the texture.
    pub fn mark_sampled(&self) {
        let mut slot = self.inner.0.lock().unwrap();
        slot.state = match slot.state {
            GpuTextureFreeState::Sampled(frames) => GpuTextureFreeState::Sampled(frames + 1),
            _ => GpuTextureFreeState::Sampled(1),
        };
    }

    /// Release one submitted frame's use of the texture once the GPU finished it.
    pub fn release_sampled(&self) {
        let mut slot = self.inner.0.lock().unwrap();
        if let GpuTextureFreeState::Sampled(frames) = slot.state {
            if frames <= 1 {
                self.release(slot);
            } else {
                slot.state = GpuTextureFreeState::Sampled(frames - 1);
            }
        }
    }

    /// Wait up to `timeout` for the producer to be allowed to take the texture.
    pub fn wait_free_timeout(&self, timeout: std::time::Duration) {
        let (lock, condvar) = &*self.inner;
        let slot = lock.lock().unwrap();
        if slot.state != GpuTextureFreeState::Free {
            let _ = condvar.wait_timeout(slot, timeout);
        }
    }
}

/// Renderer-owned handles of an external texture that has not been registered with a window
/// yet. Register it with [`Window::register_gpu_texture`] to paint it.
#[cfg(target_os = "linux")]
pub struct UnregisteredGpuTexture {
    pub(crate) texture: blade_graphics::Texture,
    pub(crate) view: blade_graphics::TextureView,
    pub(crate) ready: blade_graphics::ExternalSemaphore,
    /// Set by the renderer after it finishes sampling the texture.
    pub free: GpuTextureFree,
}

/// An external RGBA texture allocated off the UI thread: its renderer handles plus the
/// descriptors an OpenGL producer imports to write frames into it.
#[cfg(target_os = "linux")]
pub struct CreatedGpuTexture {
    /// Renderer handles; register them with [`Window::register_gpu_texture`].
    pub texture: UnregisteredGpuTexture,
    /// Opaque file descriptor for the GPU allocation.
    pub fd: std::os::fd::OwnedFd,
    /// External semaphore the producer signals after writing a new frame.
    pub ready_fd: std::os::fd::OwnedFd,
    /// Allocation size in bytes.
    pub len: u64,
    /// Byte offset of the texture within the exported allocation.
    pub offset: u64,
    /// Texture width in pixels.
    pub width: u32,
    /// Texture height in pixels.
    pub height: u32,
}

#[cfg(target_os = "linux")]
impl GpuTextureFactory {
    /// UUID of the renderer's Vulkan adapter, for matching a GL device to it.
    pub fn device_uuid(&self) -> [u8; 16] {
        self.gpu.physical_device_uuid()
    }

    /// Allocate an external RGBA texture on the renderer's device and export its memory and
    /// semaphore descriptors. Runs the driver allocation on the calling thread.
    pub fn create_texture(&self, width: u32, height: u32) -> anyhow::Result<CreatedGpuTexture> {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.create_texture_inner(width, height)
        })) {
            Ok(result) => result,
            Err(_) => anyhow::bail!("the GPU driver could not export an external texture"),
        }
    }

    fn create_texture_inner(&self, width: u32, height: u32) -> anyhow::Result<CreatedGpuTexture> {
        use blade_graphics as gpu;
        use std::os::fd::{FromRawFd as _, OwnedFd};
        let texture = self.gpu.create_texture(gpu::TextureDesc {
            name: "video texture",
            format: gpu::TextureFormat::Rgba8Unorm,
            size: gpu::Extent { width, height, depth: 1 },
            array_layer_count: 1,
            mip_level_count: 1,
            sample_count: 1,
            dimension: gpu::TextureDimension::D2,
            usage: gpu::TextureUsage::RESOURCE,
            external: Some(gpu::ExternalMemorySource::Fd(None)),
        });
        let view = self.gpu.create_texture_view(
            texture,
            gpu::TextureViewDesc {
                name: "video texture view",
                format: gpu::TextureFormat::Rgba8Unorm,
                dimension: gpu::ViewDimension::D2,
                subresources: &Default::default(),
            },
        );
        let cleanup = |this: &Self| {
            this.gpu.destroy_texture_view(view);
            this.gpu.destroy_texture(texture);
        };
        let (ready, ready_fd) = match self.gpu.create_external_semaphore() {
            Ok(pair) => pair,
            Err(e) => {
                cleanup(self);
                anyhow::bail!("create external semaphore: {e}");
            }
        };
        let gpu::ExternalMemorySource::Fd(Some(fd)) = self
            .gpu
            .get_external_texture_source(texture)
            .unwrap_or(gpu::ExternalMemorySource::Fd(None))
        else {
            self.gpu.destroy_external_semaphore(ready);
            cleanup(self);
            anyhow::bail!("the GPU did not export an external texture descriptor");
        };
        // SAFETY: `vkGetMemoryFdKHR` transfers ownership of the descriptor to the caller and it
        // is live until the Vulkan allocation is destroyed.
        let owned = unsafe { OwnedFd::from_raw_fd(fd) };
        // Opaque memory FDs are not seekable, so size and offset come from the Vulkan
        // allocation, which is dedicated to this image.
        let len = self.gpu.texture_allocation_size(texture);
        let offset = self.gpu.texture_allocation_offset(texture);
        // SAFETY: the descriptor was exported from a live Vulkan semaphore.
        let ready_fd = unsafe { OwnedFd::from_raw_fd(ready_fd) };
        Ok(CreatedGpuTexture {
            texture: UnregisteredGpuTexture {
                texture,
                view,
                ready,
                free: GpuTextureFree::new(),
            },
            fd: owned,
            ready_fd,
            len,
            offset,
            width,
            height,
        })
    }

    /// Destroy the renderer handles of a texture that was created but never registered.
    pub fn destroy_texture(&self, texture: UnregisteredGpuTexture) {
        self.gpu.destroy_texture_view(texture.view);
        self.gpu.destroy_texture(texture.texture);
        self.gpu.destroy_external_semaphore(texture.ready);
    }
}

/// An external-memory RGBA texture created by the window's renderer.
///
/// `fd` is an opaque file descriptor to the underlying GPU allocation; `len` is
/// its size in bytes. The platform video path imports the allocation into OpenGL.
#[cfg(target_os = "linux")]
pub struct ExternalGpuTexture {
    /// The renderer-owned texture id to paint in the scene.
    pub id: GpuTextureId,
    /// Opaque file descriptor for the GPU allocation.
    pub fd: std::os::fd::OwnedFd,
    /// External semaphore the producer signals after writing a new frame and the GPU renderer
    /// waits on before sampling that frame.
    pub ready_fd: std::os::fd::OwnedFd,
    /// Allocation size in bytes.
    pub len: u64,
    /// Byte offset of the texture within the exported allocation.
    pub offset: u64,
    /// Texture width in pixels.
    pub width: u32,
    /// Texture height in pixels.
    pub height: u32,
}

