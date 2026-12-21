//! The playback backend the app talks to: mpv (the default) or the experimental Shaka/SABR
//! webview. Both expose the same state (`State`) and commands; the app does not know which one is
//! playing.

use super::mpv::{self, Mpv};
#[cfg(feature = "shaka")]
use super::shaka::{self, Shaka};
use crate::backend::store::{Config, Settings};
use crate::platform::Host;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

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
    /// Audio tracks the player can switch between: id, label.
    pub audio_tracks: Vec<(String, String)>,
    /// Active audio track id.
    pub audio_track: Option<String>,
    /// The player's last error string (e.g. HTTP 403), if any.
    pub error: Option<String>,
    /// The player is running a seek.
    pub seeking: bool,
    /// Playback is waiting for the network (the cache ran dry).
    pub paused_for_cache: bool,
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BackendKind {
    #[default]
    Mpv,
    Shaka,
}

impl BackendKind {
    pub fn from_settings(s: &Settings) -> Self {
        if cfg!(feature = "shaka") && s.player_backend == "shaka" { Self::Shaka } else { Self::Mpv }
    }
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
    pub host: Option<Arc<Host>>,
    pub pip: bool,
}

/// A cheap handle to ask a backend for its current state off the UI thread.
pub enum Poller {
    Mpv(PathBuf),
    #[cfg(feature = "shaka")]
    Shaka(Arc<Mutex<shaka::Shared>>),
}

impl Poller {
    pub fn query(self) -> Option<State> {
        match self {
            Poller::Mpv(socket) => mpv::query(&socket),
            #[cfg(feature = "shaka")]
            Poller::Shaka(shared) => shaka::query(&shared),
        }
    }
}

pub struct Player {
    #[cfg(feature = "native-sabr")]
    pub(crate) native: Option<super::native_sabr::Session>,
    kind: BackendKind,
    active: Option<Active>,
    volume: f32,
}

enum Active {
    Mpv(Mpv),
    #[cfg(feature = "shaka")]
    Shaka(Shaka),
}

impl Player {
    pub fn new(volume: f32, kind: BackendKind) -> Self {
        Self {
            #[cfg(feature = "native-sabr")]
            native: None,
            kind, active: None, volume
        }
    }

    pub fn kind(&self) -> BackendKind {
        self.kind
    }

    /// Switch the selected backend; the old one is stopped and dropped. The caller restarts the
    /// current video if there is one.
    pub fn set_kind(&mut self, kind: BackendKind) {
        if self.kind != kind {
            self.shutdown();
            self.kind = kind;
        }
    }

    fn active_matches(&self) -> bool {
        match (&self.kind, &self.active) {
            (BackendKind::Mpv, Some(Active::Mpv(_))) => true,
            #[cfg(feature = "shaka")]
            (BackendKind::Shaka, Some(Active::Shaka(_))) => true,
            _ => false,
        }
    }

    pub fn alive(&mut self) -> bool {
        match &mut self.active {
            Some(Active::Mpv(m)) => m.alive(),
            #[cfg(feature = "shaka")]
            Some(Active::Shaka(s)) => s.alive(),
            None => false,
        }
    }

    /// Whether starting the current video would restart the engine (used to keep the old frame
    /// hidden only while the running engine still shows it).
    pub fn will_restart(&mut self, cfg: &Config, settings: &Settings, pip: bool, live: bool) -> bool {
        if !self.active_matches() {
            return true;
        }
        match &mut self.active {
            Some(Active::Mpv(m)) => {
                let options = mpv::options_for(cfg, settings, pip, live);
                !m.alive() || m.options() != options.as_slice()
            }
            #[cfg(feature = "shaka")]
            Some(Active::Shaka(s)) => s.will_restart(),
            None => true,
        }
    }

    /// Whether a setting change needs the current video reloaded.
    pub fn config_changed(&mut self, cfg: &Config, settings: &Settings, pip: bool) -> bool {
        if !self.active_matches() {
            return false;
        }
        match &mut self.active {
            Some(Active::Mpv(m)) => {
                let live = m.is_live();
                m.alive() && m.options() != mpv::options_for(cfg, settings, pip, live).as_slice()
            }
            #[cfg(feature = "shaka")]
            Some(Active::Shaka(s)) => s.config_changed(settings),
            None => false,
        }
    }

    /// Start the Shaka webview ahead of the first video so it is ready when playback begins.
    pub fn prepare(&mut self, wid: Option<u32>) {
        #[cfg(feature = "shaka")]
        if self.kind == BackendKind::Shaka {
            let Some(wid) = wid else { return };
            if !self.active_matches() {
                self.active = None;
                match Shaka::new() {
                    Ok(s) => self.active = Some(Active::Shaka(s)),
                    Err(e) => {
                        eprintln!("gputube: shaka: {e}");
                        return;
                    }
                }
            }
            if let Some(Active::Shaka(s)) = self.active.as_mut() {
                if let Err(e) = s.prepare(Some(wid)) {
                    eprintln!("gputube: shaka: {e}");
                }
            }
        }
        #[cfg(not(feature = "shaka"))]
        let _ = wid;
    }

    /// Resolve the next video's player response ahead of time in the Shaka page.
    pub fn prefetch(&mut self, id: &str) {
        #[cfg(feature = "shaka")]
        if let Some(Active::Shaka(s)) = &self.active {
            s.prefetch(id);
        }
        #[cfg(not(feature = "shaka"))]
        let _ = id;
    }

    pub fn play(&mut self, req: PlayRequest) -> Result<(), String> {
        if !self.active_matches() {
            self.active = None;
        }
        match self.kind {
            BackendKind::Mpv => {
                if !matches!(self.active, Some(Active::Mpv(_))) {
                    self.active = Some(Active::Mpv(Mpv::new(self.volume)));
                }
                let Some(Active::Mpv(m)) = self.active.as_mut() else { unreachable!() };
                let options = mpv::options_for(req.cfg, req.settings, req.pip, req.live);
                let restarts = !m.alive() || m.options() != options.as_slice();
                if !restarts {
                    m.set_format(&mpv::format_at(req.settings, req.quality));
                }
                m.play(&options, req.url, req.start, req.speed, req.wid, req.host, req.paused, req.live)
            }
            #[cfg(not(feature = "shaka"))]
            BackendKind::Shaka => Err("Shaka/SABR is not enabled in this build".into()),
            #[cfg(feature = "shaka")]
            BackendKind::Shaka => {
                if !matches!(self.active, Some(Active::Shaka(_))) {
                    self.active = Some(Active::Shaka(Shaka::new()?));
                }
                let Some(Active::Shaka(s)) = self.active.as_mut() else { unreachable!() };
                s.play(&req, self.volume)
            }
        }
    }

    pub fn stop(&mut self) {
        #[cfg(feature = "native-sabr")]
        { self.native = None; }
        match &mut self.active {
            Some(Active::Mpv(m)) => m.stop(),
            #[cfg(feature = "shaka")]
            Some(Active::Shaka(s)) => s.stop(),
            None => {}
        }
    }

    /// Stop and drop the backend before the app's window (and the embedded video window) is destroyed.
    /// Shaka's WebKitGTK window is a child of that video window; if it outlives the parent, X11 destroys
    /// it behind GDK's back and GDK panics on the next draw.
    pub fn shutdown(&mut self) {
        #[cfg(feature = "native-sabr")]
        { self.native = None; }
        self.active = None;
    }

    /// Apply a quality pick to the running player if it supports changing it live
    /// (Shaka); otherwise the caller restarts the video with the new settings.
    pub fn set_quality(&mut self, pick: Option<u32>, settings: &Settings) -> bool {
        #[cfg(not(feature = "shaka"))]
        let _ = (pick, settings);
        match &self.active {
            #[cfg(feature = "shaka")]
            Some(Active::Shaka(s)) => s.set_quality(pick, settings),
            _ => false,
        }
    }

    pub fn bind_mouse(&mut self) {
        if let Some(Active::Mpv(m)) = &mut self.active {
            m.bind_mouse();
        }
    }

    pub fn clear_action(&mut self) {
        if let Some(Active::Mpv(m)) = &self.active {
            m.clear_action();
        }
    }

    pub fn clear_help(&mut self) {
        if let Some(Active::Mpv(m)) = &self.active {
            m.clear_help();
        }
    }

    pub fn needs_pointer(&self) -> bool {
        match &self.active {
            Some(Active::Mpv(m)) => m.needs_pointer(),
            #[cfg(feature = "shaka")]
            Some(Active::Shaka(_)) => true,
            None => false,
        }
    }

    pub fn pointer(&self, at: Option<(i32, i32)>, button: Option<u8>, double: bool) {
        match &self.active {
            Some(Active::Mpv(m)) => m.pointer(at, button, double),
            #[cfg(feature = "shaka")]
            Some(Active::Shaka(s)) => s.pointer(at, button, double),
            None => {}
        }
    }

    pub fn show_controls(&self) {
        match &self.active {
            Some(Active::Mpv(m)) => m.show_controls(),
            #[cfg(feature = "shaka")]
            Some(Active::Shaka(s)) => s.show_controls(),
            None => {}
        }
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.volume = volume;
        match &mut self.active {
            Some(Active::Mpv(m)) => m.set_volume(volume),
            #[cfg(feature = "shaka")]
            Some(Active::Shaka(s)) => s.set_volume(volume),
            None => {}
        }
    }

    pub fn set_speed(&self, speed: f32) {
        match &self.active {
            Some(Active::Mpv(m)) => m.set_speed(speed),
            #[cfg(feature = "shaka")]
            Some(Active::Shaka(s)) => s.set_speed(speed),
            None => {}
        }
    }

    /// Settings that only change the Shaka page's hover bar, without reloading the video.
    pub fn set_ui_settings(&self, settings: &Settings) {
        #[cfg(feature = "shaka")]
        if let Some(Active::Shaka(s)) = &self.active {
            s.set_ui_settings(settings);
        }
        #[cfg(not(feature = "shaka"))]
        let _ = settings;
    }

    pub fn toggle_pause(&self) {
        match &self.active {
            Some(Active::Mpv(m)) => m.toggle_pause(),
            #[cfg(feature = "shaka")]
            Some(Active::Shaka(s)) => s.toggle_pause(),
            None => {}
        }
    }

    pub fn set_chapters(&self, chapters: &[Value]) {
        if let Some(Active::Mpv(m)) = &self.active {
            let list: Vec<_> = chapters.iter().map(|c| serde_json::json!({
                "time": c["start_time"], "title": c["title"]
            })).collect();
            let _ = m.command(serde_json::json!(["set_property", "chapter-list", list]));
        }
    }

    pub fn pause(&self) {
        match &self.active {
            Some(Active::Mpv(m)) => m.pause(),
            #[cfg(feature = "shaka")]
            Some(Active::Shaka(s)) => s.pause(),
            None => {}
        }
    }

    pub fn seek_relative(&self, secs: f64) {
        match &self.active {
            Some(Active::Mpv(m)) => m.seek_relative(secs),
            #[cfg(feature = "shaka")]
            Some(Active::Shaka(s)) => s.seek_relative(secs),
            None => {}
        }
    }

    pub fn seek_absolute(&self, secs: f64) {
        match &self.active {
            Some(Active::Mpv(m)) => m.seek_absolute(secs),
            #[cfg(feature = "shaka")]
            Some(Active::Shaka(s)) => s.seek_absolute(secs),
            None => {}
        }
    }

    pub fn toggle_mute(&self) {
        match &self.active {
            Some(Active::Mpv(m)) => m.toggle_mute(),
            #[cfg(feature = "shaka")]
            Some(Active::Shaka(s)) => s.toggle_mute(),
            None => {}
        }
    }

    pub fn set_fullscreen(&self, on: bool) {
        match &self.active {
            Some(Active::Mpv(m)) => m.set_fullscreen(on),
            #[cfg(feature = "shaka")]
            Some(Active::Shaka(s)) => s.set_fullscreen(on),
            None => {}
        }
    }

    pub fn add_subtitle(&self, file: &std::path::Path) {
        match &self.active {
            Some(Active::Mpv(m)) => m.add_subtitle(file),
            #[cfg(feature = "shaka")]
            Some(Active::Shaka(s)) => s.add_subtitle(file),
            None => {}
        }
    }

    pub fn show_subtitles(&self, on: bool, id: Option<i64>) {
        match &self.active {
            Some(Active::Mpv(m)) => m.show_subtitles(on, id),
            #[cfg(feature = "shaka")]
            Some(Active::Shaka(s)) => s.show_subtitles(on),
            None => {}
        }
    }

    pub fn set_storyboard(&self, storyboard: &str) {
        match &self.active {
            Some(Active::Mpv(m)) => m.set_storyboard(storyboard),
            #[cfg(feature = "shaka")]
            Some(Active::Shaka(s)) => s.set_storyboard(storyboard),
            None => {}
        }
    }

    pub fn toggle_loop(&self) {
        match &self.active {
            Some(Active::Mpv(m)) => m.toggle_loop(),
            #[cfg(feature = "shaka")]
            Some(Active::Shaka(s)) => s.toggle_loop(),
            None => {}
        }
    }

    /// Switch the audio track live when the backend can (Shaka); false means the caller must
    /// reload the video with the track picked in the resolver (mpv).
    pub fn select_audio_track(&self, id: &str) -> bool {
        match &self.active {
            #[cfg(feature = "shaka")]
            Some(Active::Shaka(s)) => {
                s.select_audio_track(id);
                true
            }
            _ => {
                let _ = id;
                false
            }
        }
    }

    pub fn toggle_stats(&self) {
        match &self.active {
            Some(Active::Mpv(m)) => m.toggle_stats(),
            #[cfg(feature = "shaka")]
            Some(Active::Shaka(s)) => s.toggle_stats(),
            None => {}
        }
    }

    /// The handle for the tick loop to read the player's state on a background thread.
    pub fn poller(&mut self) -> Option<Poller> {
        match &mut self.active {
            Some(Active::Mpv(m)) => m.socket_if_alive().map(Poller::Mpv),
            #[cfg(feature = "shaka")]
            Some(Active::Shaka(s)) => s.poller().map(Poller::Shaka),
            None => None,
        }
    }

    pub fn supports_pip(&self) -> bool {
        self.kind == BackendKind::Mpv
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
