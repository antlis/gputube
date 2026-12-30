//! Playback state and controls for mpv.

use super::mpv::{self, Mpv};
use crate::backend::accent::accent_ass;
use crate::backend::store::{Config, Settings};
use crate::platform::VideoHost;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;

pub(crate) use super::mpv::{format, format_at, play_separate, sponsorblock_script};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// URL of the loaded file, to tell the new video from the previous one while switching.
    pub path: String,
    /// Nothing loaded (e.g. the last load failed).
    pub idle: bool,
    /// The player has a playback position, i.e. the file at `path` is actually playing.
    pub playing: bool,
    /// Playback reached the end (mpv keeps the last frame, `--keep-open`).
    pub ended: bool,
    /// YouTube chapters: start time and title.
    pub chapters: Vec<(f64, String)>,
    /// "?" was pressed over the video since the last query (mpv's hover controls).
    pub help: bool,
    /// Something the hover bar (controls.lua) wants the app to do: "prev", "next", "speed", "pip"
    /// or "menu X Y" / "menu {json with x and y}" (right click; see `menu_position`).
    pub action: String,
    pub position: f64,
    pub duration: f64,
    pub paused: bool,
    pub muted: bool,
    /// The player's volume, 0-100 (also changed by its own key bindings over the video).
    pub volume: Option<f64>,
    /// The player's own fullscreen flag; gputube mirrors it.
    pub fullscreen: bool,
    /// Subtitle tracks the app added (downloaded files). mpv's own ones, which are URLs that
    /// YouTube refuses to serve it, don't count.
    pub sub_tracks: u32,
    /// The first such track's id, to select it.
    pub sub_id: Option<i64>,
    /// One of them is selected and visible.
    pub sub_on: bool,
    /// Height of the video stream playing (None: audio only, or not known yet).
    pub height: Option<u32>,
    /// The player's last error string (e.g. HTTP 403), if any.
    pub error: Option<String>,
    /// The player is running a seek.
    pub seeking: bool,
    /// Playback is waiting for the network (the cache ran dry).
    pub paused_for_cache: bool,
    /// mpv's active decoder ("no" means software), absent before initialization.
    pub decoder: Option<String>,
}

/// A per-video quality pick (height, or 0 for audio only) resolved with the settings defaults:
/// whether it is audio only and the maximum video height.
pub fn quality_plan(pick: Option<u32>, s: &Settings) -> (bool, u32) {
    let audio_only = pick.map_or(s.audio_only, |h| h == 0);
    let max_height = pick.filter(|h| *h > 0).unwrap_or(s.max_quality);
    (audio_only, max_height)
}

/// Where a right click happened, in mpv's window pixels, from its `menu ...` action: the hover
/// bar's script sends "menu 12 34", the plain binding mpv's `mouse-pos` as JSON.
pub fn menu_position(action: &str) -> Option<(f64, f64)> {
    let rest = action.strip_prefix("menu").or_else(|| action.strip_prefix("gear"))?.trim();
    if let Ok(v) = serde_json::from_str::<Value>(rest) {
        return Some((v["x"].as_f64()?, v["y"].as_f64()?));
    }
    let mut n = rest.split_whitespace().map(str::parse::<f64>);
    Some((n.next()?.ok()?, n.next()?.ok()?))
}

/// Everything a backend needs to start playing one video.
pub struct PlayRequest<'a> {
    pub url: &'a str,
    pub start: f64,
    pub paused: bool,
    pub speed: f32,
    /// A quality picked for this video (a height, or 0 for audio only).
    pub quality: Option<u32>,
    /// Live streams play from an HLS DVR window and want different buffering options.
    pub live: bool,
    pub cfg: &'a Config,
    pub settings: &'a Settings,
    pub wid: Option<u32>,
    pub host: Option<Arc<dyn VideoHost>>,
    pub pip: bool,
}

/// A cheap handle to ask a backend for its current state off the UI thread.
pub struct Poller(PathBuf);

impl Poller {
    pub fn query(self) -> Option<State> {
        mpv::query(&self.0)
    }
}

pub struct Player {
    pub(crate) native: Option<super::native_sabr::Session>,
    active: Option<Mpv>,
    volume: f32,
}

impl Player {
    pub fn new(volume: f32) -> Self {
        Self {
            native: None,
            active: None, volume
        }
    }

    pub fn alive(&mut self) -> bool {
        match &mut self.active {
            Some(m) => m.alive(),
            None => false,
        }
    }

    /// Whether starting the current video would restart the engine (used to keep the old frame
    /// hidden only while the running engine still shows it).
    pub fn will_restart(&mut self, cfg: &Config, settings: &Settings, pip: bool, live: bool) -> bool {
        match &mut self.active {
            Some(m) => {
                let options = mpv::options_for(cfg, settings, pip, live, m.uses_render_context());
                !m.alive() || m.options() != options.as_slice()
            }
            None => true,
        }
    }

    /// Whether a setting change needs the current video reloaded.
    pub fn config_changed(&mut self, cfg: &Config, settings: &Settings, pip: bool) -> bool {
        match &mut self.active {
            Some(m) => {
                let live = m.is_live();
                let options = mpv::options_for(cfg, settings, pip, live, m.uses_render_context());
                m.alive() && m.options() != options.as_slice()
            }
            None => false,
        }
    }

    pub fn play(&mut self, req: PlayRequest) -> Result<(), String> {
        let m = self.active.get_or_insert_with(|| Mpv::new(self.volume));
        let render_context = req.wid.is_none() && req.host.is_some();
        let options = mpv::options_for(req.cfg, req.settings, req.pip, req.live, render_context);
        let format = mpv::format_at(req.settings, req.quality);
        let accent = accent_ass(req.settings.accent_color, req.settings.light_theme);
        let done = m.play(&options, &format, req.url, req.start, req.speed, req.wid, req.host, req.paused, req.live);
        m.set_autoplay(req.settings.autoplay);
        m.set_accent(accent);
        done
    }

    pub fn stop(&mut self) {
        self.native = None;
        if let Some(m) = &mut self.active {
            m.stop();
        }
    }

    /// Stop and drop the backend before the app's window (and the embedded video window) is destroyed.
    pub fn shutdown(&mut self) {
        self.native = None;
        self.active = None;
    }

    pub fn bind_mouse(&mut self) {
        if let Some(m) = &mut self.active {
            m.bind_mouse();
        }
    }

    pub fn clear_action(&mut self) {
        if let Some(m) = &self.active {
            m.clear_action();
        }
    }

    pub fn clear_help(&mut self) {
        if let Some(m) = &self.active {
            m.clear_help();
        }
    }

    pub fn needs_pointer(&self) -> bool {
        match &self.active {
            Some(m) => m.uses_render_context(),
            None => false,
        }
    }

    pub fn pointer(&self, at: Option<(i32, i32)>, button: Option<u8>, double: bool) {
        if let Some(m) = &self.active {
            m.pointer(at, button, double);
        }
    }

    pub fn show_controls(&self) {
        if let Some(m) = &self.active {
            m.show_controls();
        }
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.volume = volume;
        if let Some(m) = &mut self.active {
            m.set_volume(volume);
        }
    }

    pub fn set_speed(&self, speed: f32) {
        if let Some(m) = &self.active {
            m.set_speed(speed);
        }
    }

    pub fn set_accent(&mut self, accent: &str) {
        if let Some(m) = &mut self.active {
            m.set_accent(accent.to_string());
        }
    }

    pub fn toggle_pause(&self) {
        if let Some(m) = &self.active {
            m.toggle_pause();
        }
    }

    pub fn set_chapters(&self, chapters: &[Value]) {
        if let Some(m) = &self.active {
            let list: Vec<_> = chapters.iter().map(|c| serde_json::json!({
                "time": c["start_time"], "title": c["title"]
            })).collect();
            let _ = m.command(serde_json::json!(["set_property", "chapter-list", list]));
        }
    }

    pub fn pause(&self) {
        if let Some(m) = &self.active {
            m.pause();
        }
    }

    pub fn set_paused(&self, paused: bool) {
        if let Some(m) = &self.active {
            m.set_paused(paused);
        }
    }

    pub fn seek_relative(&self, secs: f64) {
        if let Some(m) = &self.active {
            m.seek_relative(secs);
        }
    }

    pub fn seek_exact(&self, seconds: f64, relative: bool) {
        if let Some(m) = &self.active {
            let mode = if relative { "relative+exact" } else { "absolute+exact" };
            let _ = m.command(serde_json::json!(["seek", seconds, mode]));
        }
    }

    pub fn seek_absolute(&self, secs: f64) {
        if let Some(m) = &self.active {
            m.seek_absolute(secs);
        }
    }

    pub fn toggle_mute(&self) {
        if let Some(m) = &self.active {
            m.toggle_mute();
        }
    }

    pub fn set_fullscreen(&self, on: bool) {
        if let Some(m) = &self.active {
            m.set_fullscreen(on);
        }
    }

    pub fn add_subtitle(&self, file: &std::path::Path) {
        if let Some(m) = &self.active {
            m.add_subtitle(file);
        }
    }

    pub fn show_subtitles(&self, on: bool, id: Option<i64>) {
        if let Some(m) = &self.active {
            m.show_subtitles(on, id);
        }
    }

    pub fn set_storyboard(&self, storyboard: &str) {
        if let Some(m) = &self.active {
            m.set_storyboard(storyboard);
        }
    }

    pub fn set_segments(&self, segments: &str) -> bool {
        self.active.as_ref().is_some_and(|m| m.set_segments(segments))
    }

    pub fn set_autoplay(&mut self, on: bool) {
        if let Some(m) = &mut self.active {
            m.set_autoplay(on);
        }
    }

    pub fn toggle_loop(&self) {
        if let Some(m) = &self.active {
            m.toggle_loop();
        }
    }

    pub fn toggle_stats(&self) {
        if let Some(m) = &self.active {
            m.toggle_stats();
        }
    }

    /// The handle for the tick loop to read the player's state on a background thread.
    pub fn poller(&mut self) -> Option<Poller> {
        match &mut self.active {
            Some(m) => m.socket_if_alive().map(Poller),
            None => None,
        }
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn right_click_actions_parse_both_forms() {
        assert_eq!(menu_position("menu 12 34"), Some((12., 34.)));
        assert_eq!(menu_position("menu {\"x\":5,\"y\":6}"), Some((5., 6.)));
        assert_eq!(menu_position("next"), None);
    }
}
