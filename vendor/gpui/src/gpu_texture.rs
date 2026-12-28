/// Identifies a GPU texture owned by a window's renderer.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct GpuTextureId(pub u32);

/// A hook the embedder sets so window teardown can join GPU video render threads before the
/// renderer's Vulkan device dies. Registered once at startup; `None` when the embedder has no
/// GPU video (or another platform).
static GPU_VIDEO_JOIN: std::sync::OnceLock<fn()> = std::sync::OnceLock::new();

/// Register the embedder's render-thread join hook.
pub fn set_gpu_video_join(join: fn()) {
    let _ = GPU_VIDEO_JOIN.set(join);
}

/// Join the embedder's GPU video render threads, if any are registered.
pub fn gputube_gpu_video_join() {
    if let Some(join) = GPU_VIDEO_JOIN.get() {
        join();
    }
}

impl GpuTextureId {
    /// Raw numeric id, used by the scene's GPU texture primitive.
    pub fn raw(self) -> u32 {
        self.0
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
    /// Texture width in pixels.
    pub width: u32,
    /// Texture height in pixels.
    pub height: u32,
}

