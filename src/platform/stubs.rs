//! Types the player mentions on every platform. Only Linux in-process playback fills these in;
//! Windows embeds an external mpv through a child HWND, and other platforms use its own window.

pub struct Inline;

impl Inline {
    pub fn start(_: Vec<(String, String)>, _: &str) -> Result<Self, String> {
        Err("mpv can only run in its own window here".into())
    }
}
