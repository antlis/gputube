/// Identifies a GPU texture owned by a window's renderer.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct GpuTextureId(pub u32);

/// A hook the embedder sets so window teardown can stop GPU video render threads before the
/// renderer's Vulkan device dies. Registered once at startup; `None` when the embedder has no
/// GPU video (or another platform).
static GPU_VIDEO_QUIT: std::sync::OnceLock<fn()> = std::sync::OnceLock::new();

/// Register the embedder's render-thread shutdown hook.
pub fn set_gpu_video_quit(quit: fn()) {
    let _ = GPU_VIDEO_QUIT.set(quit);
}

/// Ask the embedder's GPU video render threads to stop without waiting for them.
pub fn gputube_gpu_video_quit() {
    if let Some(quit) = GPU_VIDEO_QUIT.get() {
        quit();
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
    /// Textures a torn-down renderer handed over while their producer thread was still alive.
    pub(crate) graveyard: std::sync::Arc<std::sync::Mutex<Vec<UnregisteredGpuTexture>>>,
}

/// Renderer-owned handles of an external texture that has not been registered with a window
/// yet. Register it with [`Window::register_gpu_texture`] to paint it.
#[cfg(target_os = "linux")]
pub struct UnregisteredGpuTexture {
    pub(crate) texture: blade_graphics::Texture,
    pub(crate) view: blade_graphics::TextureView,
    pub(crate) ready: blade_graphics::ExternalSemaphore,
    pub(crate) done: blade_graphics::ExternalSemaphore,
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
    /// External semaphore the renderer signals after sampling a new frame.
    pub done_fd: std::os::fd::OwnedFd,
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
        let (done, done_fd) = match self.gpu.create_external_semaphore() {
            Ok(pair) => pair,
            Err(e) => {
                self.gpu.destroy_external_semaphore(ready);
                cleanup(self);
                anyhow::bail!("create external semaphore: {e}");
            }
        };
        let gpu::ExternalMemorySource::Fd(Some(fd)) = self
            .gpu
            .get_external_texture_source(texture)
            .unwrap_or(gpu::ExternalMemorySource::Fd(None))
        else {
            self.gpu.destroy_external_semaphore(done);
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
        // SAFETY: both descriptors were exported from live Vulkan semaphores.
        let ready_fd = unsafe { OwnedFd::from_raw_fd(ready_fd) };
        let done_fd = unsafe { OwnedFd::from_raw_fd(done_fd) };
        Ok(CreatedGpuTexture {
            texture: UnregisteredGpuTexture {
                texture,
                view,
                ready,
                done,
            },
            fd: owned,
            ready_fd,
            done_fd,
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
        self.gpu.destroy_external_semaphore(texture.done);
    }

    /// Destroy textures handed over by a renderer that was torn down while this thread was
    /// still alive. Call after releasing the producer's imported descriptors.
    pub fn destroy_deferred(&self) {
        let textures = {
            let mut graveyard = self.graveyard.lock().unwrap();
            std::mem::take(&mut *graveyard)
        };
        for texture in textures {
            self.destroy_texture(texture);
        }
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
    /// External semaphore the GPU renderer signals after sampling a new frame and the producer
    /// waits on before overwriting the texture.
    pub done_fd: std::os::fd::OwnedFd,
    /// Allocation size in bytes.
    pub len: u64,
    /// Byte offset of the texture within the exported allocation.
    pub offset: u64,
    /// Texture width in pixels.
    pub width: u32,
    /// Texture height in pixels.
    pub height: u32,
}

