//! The operating system's side of the app: the video surface mpv draws into, media keys, local
//! sockets, process control, files only the user can read, opening links, the default browser.
//!
//! Linux has X11/Wayland embedding and D-Bus media keys; Windows embeds mpv in a child HWND, uses
//! named pipes for its IPC and has no media-key bus. Everything outside this module stays the same.

pub(crate) mod desktop;
pub(crate) mod embed;
#[cfg(target_os = "linux")]
pub(crate) mod embed_wayland;
pub(crate) mod fs;
#[cfg(target_os = "linux")]
pub(crate) mod gpu_video;
pub(crate) mod ipc;
#[cfg(target_os = "linux")]
pub(crate) mod libmpv;
#[cfg(target_os = "linux")]
pub(crate) mod mpris;
#[cfg(not(target_os = "linux"))]
pub(crate) mod mpris_windows;
#[cfg(not(target_os = "linux"))]
pub(crate) use mpris_windows as mpris;
#[cfg(not(target_os = "linux"))]
pub(crate) mod stubs;
pub(crate) mod paths;
pub(crate) mod process;

/// HDR is a property of the current media. A renderer failure affects the session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum GpuFallback {
    Hdr(String),
    Failure(String),
}

/// Pause diagnostics share the frame trace's monotonic clock. No media identifiers.
#[inline]
pub(crate) fn trace_pause(_stage: &str) {
    #[cfg(target_os = "linux")]
    {
        use std::io::Write;
        let us = gpui::video_trace_us();
        if us != 0 {
            let _ = writeln!(std::io::stderr(), "video-pause {_stage} {us}");
        }
    }
}

/// An in-process mpv host (Wayland subsurface or the GPU scene path). Plain mpv processes are
/// controlled through their IPC socket instead.
pub(crate) trait VideoHost: Send + Sync {
    fn start(&self, options: Vec<(String, String)>, url: String) -> Result<(), String>;
    fn stop(&self);
    fn alive(&self) -> bool;
    fn command(&self, args: Vec<String>);
}

#[cfg(target_os = "linux")]
pub(crate) use gpu_video::GpuShutdown;
#[cfg(not(target_os = "linux"))]
pub(crate) struct GpuShutdown;
#[cfg(not(target_os = "linux"))]
impl GpuShutdown {
    pub(crate) fn finished(&self) -> bool {
        true
    }
    pub(crate) fn destroy(self, _window: &mut gpui::Window) {}
}
#[cfg(target_os = "linux")]
pub(crate) use libmpv::Inline;
#[cfg(not(target_os = "linux"))]
pub(crate) use stubs::Inline;
