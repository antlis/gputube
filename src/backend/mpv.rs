//! The mpv playback backend: a single long-lived mpv (a process, or libmpv inside this one),
//! controlled over its JSON IPC socket.

use super::player::State;
use crate::backend::store::{Config, Settings};
use crate::backend::tools;
use crate::platform::{Inline, VideoHost, ipc, paths, process};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::Arc;
use std::time::Duration;

/// mpv is pointed at this program as its yt-dlp, so it answers from the lookups the app made ahead
/// of time instead of running yt-dlp itself. Unix goes through the helper and prefetched answers;
/// Windows serves its kept files and runs yt-dlp for the rest (see `backend::prefetch`).
fn ytdl_hook_arg() -> Option<String> {
    process::own_exe().map(|exe| format!("--script-opts-append=ytdl_hook-ytdl_path={}", exe.display()))
}

pub(crate) struct Mpv {
    socket: PathBuf,
    child: Option<Child>,
    /// mpv running in this process instead (`play` with a host: Wayland), and what runs it.
    host: Option<Arc<dyn VideoHost>>,
    inproc: bool,
    /// mpv running in process instead, drawing into an X11 window (`play` with `wid`).
    inline: Option<Inline>,
    /// Options the running mpv was started with.
    options: Vec<String>,
    /// The loaded video is a live stream (its HLS playlists are DVR windows).
    live: bool,
    /// Our mouse bindings were sent to the running mpv.
    bound: bool,
    /// Volume (0-100) for the next mpv start; a running mpv is changed with `set_volume`.
    volume: f32,
    /// Autoplay switch on the hover bar; sent to the running mpv as user data.
    autoplay: bool,
    /// Hover-bar accent as ASS BBGGRR; sent to the running mpv as user data.
    accent: String,
}

impl Mpv {
    pub fn new(volume: f32) -> Self {
        let dir = paths::runtime_dir();
        // Sockets of gputube instances that were killed (and so never cleaned up after themselves).
        ipc::remove_stale_sockets(&dir, "gputube-mpv-");
        Self { socket: ipc::mpv_path(&dir, std::process::id()), child: None, host: None, inproc: false, inline: None, options: Vec::new(), live: false, bound: false, volume, autoplay: true, accent: "2F41C8".into() }
    }

    pub fn alive(&mut self) -> bool {
        if self.inline.is_some() {
            return true;
        }
        if self.inproc {
            return self.host.as_ref().is_some_and(|h| h.alive());
        }
        matches!(self.child.as_mut().map(|c| c.try_wait()), Some(Ok(None)))
    }

    /// The pointer over the video, for an mpv that has no window of its own to get it from (the one
    /// in this process, see `play_in_process`): `x`, `y` in video pixels, or off the video (`None`).
    /// `button` (0 left, 2 right) clicks there; `double` makes it a double click.
    pub fn pointer(&self, at: Option<(i32, i32)>, button: Option<u8>, double: bool) {
        if std::env::var_os("GPUTUBE_WAYLAND_DEBUG").is_some() {
            eprintln!("pointer {at:?} button {button:?} double {double} (in process: {})", self.inproc);
        }
        let Some(host) = self.host.as_ref().filter(|_| self.inproc) else { return };
        let (x, y) = at.unwrap_or((-1, -1));
        let mut cmd = vec!["mouse".to_string(), x.to_string(), y.to_string()];
        if let Some(b) = button {
            cmd.push(b.to_string());
            cmd.push(if double { "double" } else { "single" }.to_string());
        }
        host.command(cmd);
    }

    /// Whether the app supplies the render context (also needs forwarded pointer input).
    pub fn uses_render_context(&self) -> bool {
        self.inproc
    }

    /// End mpv, wherever it runs.
    fn kill(&mut self) {
        // Dropping it stops mpv.
        self.inline = None;
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        if self.inproc {
            if let Some(h) = &self.host {
                h.stop();
            }
            self.inproc = false;
        }
    }

    /// `wid`: child window to render into (X11 Window or Windows HWND); None opens mpv's own window,
    /// unless `host` (Wayland) runs mpv in this process, drawing into the app's window. `options` come from
    /// `options()`; if they differ from the running mpv's, mpv is restarted to apply them.
    pub fn play(
        &mut self,
        options: &[String],
        format: &str,
        url: &str,
        start: f64,
        speed: f32,
        wid: Option<u32>,
        host: Option<Arc<dyn VideoHost>>,
        paused: bool,
        live: bool,
    ) -> Result<(), String> {
        let host = host.filter(|_| wid.is_none());
        if self.alive() && (self.options != options || self.inproc != host.is_some() || (self.inline.is_some() && wid.is_none())) {
            self.kill();
        }
        if !self.alive() {
            let _ = std::fs::remove_file(&self.socket);
            if let Some(host) = host {
                return self.play_in_process(host, options, url, start, speed, paused, live);
            }
            // X11: mpv in this process through libmpv; without it, the mpv program below.
            // Windows embeds through --wid on the external mpv, so no libmpv load is tried.
            if !cfg!(windows) {
                if let Some(wid) = wid {
                    match self.play_inline(wid, options, url, start, speed, paused, live) {
                        Ok(()) => return Ok(()),
                        Err(e) => eprintln!("gputube: {e}; starting the mpv program instead"),
                    }
                }
            }
            // X11 needs EGL picked directly: mpv's auto-probing of GPU contexts segfaults with the
            // nixos-unstable mpv on some drivers (Intel/Mesa 25.2). Windows lets mpv pick its D3D
            // context for the child HWND; x11egl there would break the embed.
            let gpu_context = if cfg!(windows) { None } else { wid.map(|_| "--gpu-context=x11egl") };
            let mut cmd = tools::mpv();
            // mpv's yt-dlp inherits this; see `crate::backend::yt` for why it matters.
            cmd.env("PYCRYPTODOME_DISABLE_GMP", "1")
                .arg(format!("--input-ipc-server={}", self.socket.display()))
                .args(["--idle=yes", "--force-window=yes", "--keep-open=yes", "--title=gputube"])
                // Before `options`, so a --gpu-context in the user's extra options still wins.
                .args(gpu_context)
                // mpv's yt-dlp is this program, which answers from what was resolved ahead of time.
                .args(ytdl_hook_arg())
                .envs(crate::backend::prefetch::environment())
                .envs(super::media_preload::environment())
                .envs(crate::backend::proxy::url().map(|_| (crate::backend::prefetch::RELAY_ENV, "1")))
                .args(options)
                .args(["--volume-max=100".to_string(), format!("--volume={}", self.volume)])
                .arg(format!("--speed={speed}"))
                .arg(format!("--start={start}"))
                .args(wid.map(|w| format!("--wid={w}")))
                .args(paused.then_some("--pause"))
                .arg(url)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(mpv_log());
            // Stop mpv when we exit: closing the window ends the process without running our
            // Drop, and a crash wouldn't either, which would leave the video playing.
            process::die_with_parent(&mut cmd);
            self.child = Some(cmd.spawn().map_err(|e| format!("cannot start mpv: {e}"))?);
            self.options = options.to_vec();
            self.live = live;
            self.bound = false;
            return Ok(());
        }
        // mpv dispatches different IPC clients independently. A late stop on
        // another socket can cancel the replacement after loadfile succeeds.
        let mut socket = self.connect()?;
        socket.write_all(&replacement_commands(format, url, start, paused)).map_err(|e| e.to_string())?;
        self.live = live;
        // Keep the connection open for mpv's replies without blocking GPUI.
        std::thread::spawn(move || {
            for line in BufReader::new(socket).lines().map_while(Result::ok) {
                if let Ok(reply) = serde_json::from_str::<Value>(&line)
                    && reply["request_id"] == LOAD_REQUEST_ID
                {
                    break;
                }
            }
        });
        Ok(())
    }

    /// Start mpv inside this process, drawing through `host` (see `embed_wayland.rs`), with the
    /// options the mpv program would get; its IPC socket is the same.
    fn play_in_process(&mut self, host: Arc<dyn VideoHost>, options: &[String], url: &str, start: f64, speed: f32, paused: bool, live: bool) -> Result<(), String> {
        // Windowing is the app's: these only mean something to the mpv program.
        let own = ["wid", "gpu-context", "gpu-api", "vo", "force-window", "ontop", "geometry"];
        let pairs = self.library_options(&[], options, speed, start, paused, &own);
        host.start(pairs, url.to_string())?;
        self.host = Some(host);
        self.inproc = true;
        self.options = options.to_vec();
        self.live = live;
        self.bound = false;
        Ok(())
    }

    /// Start mpv inside this process drawing into the X11 window `wid`, with the options the mpv
    /// program would get; its IPC socket is the same.
    fn play_inline(&mut self, wid: u32, options: &[String], url: &str, start: f64, speed: f32, paused: bool, live: bool) -> Result<(), String> {
        // Pick X11 EGL directly: mpv's auto-probing of GPU contexts segfaults with the nixos-unstable
        // mpv on some drivers (Intel/Mesa 25.2). Before `options`, so a --gpu-context there still wins.
        let windowing = ["--force-window=yes".to_string(), "--gpu-context=x11egl".to_string(), format!("--wid={wid}")];
        let pairs = self.library_options(&windowing, options, speed, start, paused, &[]);
        self.inline = Some(Inline::start(pairs, url)?);
        self.options = options.to_vec();
        self.live = live;
        self.bound = false;
        Ok(())
    }

    /// The command line of the mpv program as the (name, value) pairs libmpv takes, leaving out the
    /// names in `skip`. `windowing` goes before `options`.
    fn library_options(&self, windowing: &[String], options: &[String], speed: f32, start: f64, paused: bool, skip: &[&str]) -> Vec<(String, String)> {
        // mpv's yt-dlp is a child of this process and inherits its environment: the shim's switches
        // go there (an environment variable can't be given to just one library call).
        // SAFETY: set before mpv starts; nothing here reads these concurrently.
        unsafe {
            std::env::set_var("PYCRYPTODOME_DISABLE_GMP", "1");
            for (k, v) in crate::backend::prefetch::environment().into_iter().chain(super::media_preload::environment()) {
                std::env::set_var(k, v);
            }
            match crate::backend::proxy::url() {
                Some(_) => std::env::set_var(crate::backend::prefetch::RELAY_ENV, "1"),
                None => std::env::remove_var(crate::backend::prefetch::RELAY_ENV),
            }
        }
        let mut args = vec![
            format!("--input-ipc-server={}", self.socket.display()),
            "--idle=yes".to_string(),
            "--keep-open=yes".to_string(),
            "--title=gputube".to_string(),
        ];
        // mpv's log-file enables verbose per-frame logging even with quiet terminal output.
        if std::env::var_os("GPUTUBE_MPV_LOG").as_deref() == Some(std::ffi::OsStr::new("1")) {
            args.push(format!("--log-file={}", crate::backend::store::cache_dir().join("mpv.log").display()));
        }
        args.extend(ytdl_hook_arg());
        args.extend(windowing.iter().cloned());
        args.extend(options.iter().cloned());
        args.extend(["--volume-max=100".to_string(), format!("--volume={}", self.volume), format!("--speed={speed}"), format!("--start={start}")]);
        args.extend(paused.then(|| "--pause".to_string()));
        let mut pairs: Vec<(String, String)> = Vec::new();
        for a in args.iter().filter_map(|a| a.strip_prefix("--")) {
            let (k, v) = a.split_once('=').map_or((a.to_string(), "yes".to_string()), |(k, v)| (k.to_string(), v.to_string()));
            if skip.contains(&k.as_str()) {
                continue;
            }
            // The library API has no `--name-append=`: the values of one list option are joined
            // into one (`:` between paths, `,` between `key=value` entries). `--script` is the
            // command line's name for the list the library calls `scripts`, and is repeated.
            let (base, append) = match (k.as_str(), k.strip_suffix("-append")) {
                ("script", _) => ("scripts".to_string(), true),
                (_, Some(base)) => (base.to_string(), true),
                _ => (k.clone(), false),
            };
            match pairs.iter_mut().find(|(name, _)| append && *name == base) {
                Some((_, joined)) => {
                    joined.push(if base == "scripts" { ':' } else { ',' });
                    joined.push_str(&v);
                }
                None => pairs.push((base, v)),
            }
        }
        pairs
    }

    /// Stop playback and exit mpv (logout, or the connect screen coming up).
    pub fn stop(&mut self) {
        self.kill();
        self.bound = false;
        self.options.clear();
        self.live = false;
    }

    pub fn is_live(&self) -> bool {
        self.live
    }

    /// Options the running mpv was started with (empty if none).
    pub fn options(&mut self) -> &[String] {
        if self.alive() { &self.options } else { &[] }
    }

    /// Click on the video toggles pause (mpv's default double-click still toggles fullscreen).
    /// Sent once mpv answers, since its IPC socket isn't up right after start.
    pub fn bind_mouse(&mut self) {
        if !self.bound && self.alive() {
            let autoplay = if self.autoplay { "yes" } else { "no" };
            let _ = self.command(json!(["set", "user-data/gputube/autoplay", autoplay]));
            let _ = self.command(json!(["set", "user-data/gputube/accent", self.accent.clone()]));
            // "?" over the video: flag it for us (read in `query`) instead of mpv's own help.
            // Volume keys over the video (mpv's default Up/Down seek a minute).
            self.bound = self.command(json!(["keybind", "MBTN_LEFT", "cycle pause"])).is_ok()
                && self.command(json!(["keybind", "?", "set user-data/gputube/help yes"])).is_ok()
                // mpv's default (a double click toggles fullscreen), which the setting above removes.
                && self.command(json!(["keybind", "MBTN_LEFT_DBL", "cycle fullscreen"])).is_ok()
                // Right click: the app's video menu, at the pointer (also without the hover bar's script).
                && self
                    .command(json!(["keybind", "MBTN_RIGHT", "expand-properties set user-data/gputube/action \"menu ${mouse-pos}\""]))
                    .is_ok()
                && [("UP", 5), ("=", 5), ("+", 5), ("DOWN", -5), ("-", -5)]
                    .iter()
                    .all(|(key, step)| self.command(json!(["keybind", key, format!("add volume {step}")])).is_ok());
        }
    }

    /// Reset the hover bar's request after acting on it.
    pub fn clear_action(&self) {
        let _ = self.command(json!(["set", "user-data/gputube/action", ""]));
    }

    /// Reset the "?" flag after acting on it.
    pub fn clear_help(&self) {
        let _ = self.command(json!(["set", "user-data/gputube/help", "no"]));
    }

    /// The hover bar's autoplay switch; explicit so toggling never needs a reload.
    pub fn set_autoplay(&mut self, on: bool) {
        if self.autoplay == on {
            return;
        }
        self.autoplay = on;
        if self.bound {
            let value = if on { "yes" } else { "no" };
            let _ = self.command(json!(["set", "user-data/gputube/autoplay", value]));
        }
    }

    /// Hover-bar accent color; explicit so changing it never restarts playback.
    pub fn set_accent(&mut self, accent: String) {
        if self.accent == accent {
            return;
        }
        self.accent = accent;
        if self.bound {
            let _ = self.command(json!(["set", "user-data/gputube/accent", self.accent.clone()]));
        }
    }

    /// Show the hover bar after a menu over the video closed (the pointer may not trigger a
    /// mouse-pos update on its own after the input region was hidden).
    pub fn show_controls(&self) {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        let _ = self.command(json!(["set", "user-data/gputube/show-controls", stamp.to_string()]));
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.volume = volume;
        let _ = self.command(json!(["set_property", "volume", volume]));
    }

    pub fn set_speed(&self, speed: f32) {
        let _ = self.command(json!(["set_property", "speed", speed]));
    }

    fn connect(&self) -> Result<ipc::Stream, String> {
        let mut s = ipc::Stream::connect(&self.socket).map_err(|e| e.to_string())?;
        s.set_read_timeout(Some(Duration::from_millis(300))).ok();
        Ok(s)
    }

    pub fn command(&self, cmd: Value) -> Result<(), String> {
        let mut s = self.connect()?;
        writeln!(s, "{}", json!({ "command": cmd })).map_err(|e| e.to_string())
    }

    pub fn toggle_pause(&self) {
        crate::platform::trace_pause("toggle");
        let _ = self.command(json!(["cycle", "pause"]));
    }

    pub fn seek_relative(&self, secs: f64) {
        let _ = self.command(json!(["seek", secs, "relative"]));
    }

    pub fn pause(&self) {
        self.set_paused(true);
    }

    pub fn set_paused(&self, paused: bool) {
        let _ = self.command(json!(["set_property", "pause", paused]));
    }

    pub fn toggle_mute(&self) {
        let _ = self.command(json!(["cycle", "mute"]));
    }

    /// Load a subtitle file and show it.
    pub fn add_subtitle(&self, file: &Path) {
        let _ = self.command(json!(["sub-add", file.display().to_string(), "select"]));
        // Added to be seen: also after the CC button hid the previous track.
        let _ = self.command(json!(["set_property", "sub-visibility", true]));
    }

    /// Show the subtitle track `id`, or hide the subtitles.
    pub fn show_subtitles(&self, on: bool, id: Option<i64>) {
        let _ = self.command(json!(["set_property", "sub-visibility", on]));
        let _ = self.command(json!(["set_property", "sid", if on { json!(id.unwrap_or(1)) } else { json!("no") }]));
    }

    /// Hand the controls script the pictures for the seek bar (`storyboard::for_mpv`; empty: none).
    pub fn set_storyboard(&self, json: &str) {
        let _ = self.command(json!(["set", "user-data/gputube/storyboard", json]));
    }

    /// Hand the controls script the SponsorBlock segments (`sponsorblock::for_mpv`; empty: none).
    pub fn set_segments(&self, json: &str) -> bool {
        self.command(json!(["set", "user-data/gputube/segments", json])).is_ok()
    }

    pub fn set_fullscreen(&self, on: bool) {
        let _ = self.command(json!(["set_property", "fullscreen", on]));
    }

    /// Loop the current video (mpv's `loop-file`), showing the new state over the picture.
    pub fn toggle_loop(&self) {
        let _ = self.command(json!(["cycle-values", "loop-file", "inf", "no"]));
    }

    /// mpv's "stats for nerds" overlay.
    pub fn toggle_stats(&self) {
        let _ = self.command(json!(["script-binding", "stats/display-stats-toggle"]));
    }

    pub fn seek_absolute(&self, secs: f64) {
        let _ = self.command(json!(["seek", secs, "absolute"]));
    }

    /// The IPC socket if mpv is running, for `query` on a background thread.
    pub fn socket_if_alive(&mut self) -> Option<PathBuf> {
        self.alive().then(|| self.socket.clone())
    }
}

/// yt-dlp format selector for the user's quality / codec / audio-only settings.
pub fn format(s: &Settings) -> String {
    format_at(s, None)
}

/// The yt-dlp format for a quality picked for one video (a height, or 0 for audio only) instead
/// of the settings' maximum; None: the settings'.
pub fn format_at(s: &Settings, pick: Option<u32>) -> String {
    let (audio_only, q) = super::player::quality_plan(pick, s);
    let codec = if s.prefer_hw_codecs { "[vcodec!^=av01]" } else { "" };
    if audio_only {
        "bestaudio/best".to_string()
    } else {
        // Fall back to any codec, then to a single combined stream, if the preferred one is missing.
        format!("bestvideo[height<=?{q}]{codec}+bestaudio/bestvideo[height<=?{q}]+bestaudio/best[height<=?{q}]/best")
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum VideoOutput {
    ChildWindow,
    RenderContext,
    Pip,
    Separate,
}

// This is a preference, not a codec capability test. mpv checks the actual
// stream and driver. Never pick a device or override hybrid GPU routing.
#[cfg(target_os = "linux")]
fn prefer_vaapi() -> bool {
    static PREFER: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        if [
            "DRI_PRIME",
            "MESA_VK_DEVICE_SELECT",
            "__NV_PRIME_RENDER_OFFLOAD",
            "VDPAU_DRIVER",
        ]
        .iter()
        .any(|key| std::env::var_os(key).is_some())
        {
            return false;
        }
        let Ok(entries) = std::fs::read_dir("/sys/class/drm") else {
            return false;
        };
        let mut node = None;
        let mut cards = 0;
        for entry in entries {
            let Ok(entry) = entry else { return false };
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("renderD") && node.replace(entry.path()).is_some() {
                return false;
            }
            if name
                .strip_prefix("card")
                .is_some_and(|id| id.parse::<u32>().is_ok())
            {
                cards += 1;
            }
        }
        let (Some(node), 1) = (node, cards) else {
            return false;
        };
        let Ok(driver) = node.join("device/driver").read_link() else {
            return false;
        };
        matches!(
            driver.file_name().and_then(|s| s.to_str()),
            Some("i915" | "xe" | "amdgpu")
        )
    });
    *PREFER
}

impl VideoOutput {
    fn decoder_options(
        self,
        out: &mut Vec<String>,
        x11: bool,
        vaapi: bool,
        enabled: bool,
        args: &str,
    ) {
        let custom = args.split_whitespace().any(|arg| {
            arg.starts_with("--hwdec")
                || arg.starts_with("--no-hwdec")
                || arg.starts_with("--gpu-hwdec-interop")
                || arg.starts_with("--vaapi-device")
        });
        if !custom && self == Self::RenderContext && (!enabled || vaapi) {
            // libmpv eagerly initializes *all* interop drivers by default, even
            // when no decoder needs them. Avoid probing CUDA on Mesa.
            out.push(
                if enabled {
                    "--gpu-hwdec-interop=vaapi"
                } else {
                    "--gpu-hwdec-interop=no"
                }
                .into(),
            );
        }
        if enabled {
            let option = match self {
                Self::ChildWindow if x11 && vaapi && !custom => "--hwdec=vaapi-copy,auto-copy",
                Self::RenderContext if vaapi && !custom => "--hwdec=vaapi,auto-safe",
                _ => self.hwdec_option(x11),
            };
            out.push(option.into());
        }
    }

    fn hwdec_option(self, x11: bool) -> &'static str {
        // Direct VAAPI can show black frames in X11 child windows. The texture
        // renderer owns its EGL context and can import the decoder surfaces.
        if x11 && self == Self::ChildWindow {
            "--hwdec=auto-copy"
        } else {
            "--hwdec=auto-safe"
        }
    }
}

/// Options for a video: read further ahead on live HLS streams so a network hiccup does not
/// drain the tiny live buffer. HLS's own live start index handles starting behind the edge;
/// stream-lavf-o is for the stream layer and does not accept the demuxer's live_start_index.
pub fn options_for(
    cfg: &Config,
    s: &Settings,
    pip: bool,
    live: bool,
    render_context: bool,
) -> Vec<String> {
    let output = if pip || cfg!(not(any(target_os = "linux", windows))) {
        VideoOutput::Pip
    } else if render_context {
        VideoOutput::RenderContext
    } else {
        VideoOutput::ChildWindow
    };
    let mut out = window_options(cfg, s, output);
    if live {
        out.push("--demuxer-readahead-secs=10".into());
    }
    out
}

fn window_options(_cfg: &Config, s: &Settings, output: VideoOutput) -> Vec<String> {
    let pip = matches!(output, VideoOutput::Pip | VideoOutput::Separate);
    let mut out = vec![
        format!("--ytdl-format={}", format(s)),
        // Fetch in 1 MB range requests: YouTube throttles one long request to ~150 KB/s, and
        // some video servers answer a range over 1 MB with HTTP 403 (stalling long videos).
        "--stream-lavf-o-append=request_size=1048576".into(),
    ];
    // No cookies here: with YouTube account cookies its player APIs return no formats at all, so
    // playback fails even for public videos. The app still uses them for account features.
    let mut raw = vec!["mark-watched=".to_string()];
    // Settings → Network: mpv's streams and its yt-dlp through the app's proxy.
    if let Some(proxy) = crate::backend::proxy::url() {
        out.push(format!("--http-proxy={proxy}"));
        raw.push(format!("proxy={proxy}"));
    }
    if !raw.is_empty() {
        out.push(format!("--ytdl-raw-options={}", raw.join(",")));
    }
    let x11 = cfg!(target_os = "linux")
        && std::env::var_os("WAYLAND_DISPLAY").is_none_or(|v| v.is_empty());
    #[cfg(target_os = "linux")]
    let vaapi = s.hwdec && prefer_vaapi();
    #[cfg(not(target_os = "linux"))]
    let vaapi = false;
    output.decoder_options(&mut out, x11, vaapi, s.hwdec, &s.mpv_args);
    // Embedded in the app, mpv's own controls and keys are off: the app has its own (the PiP
    // window has nothing else, so it keeps them). `mpv_args` below can still override these.
    if !pip && !s.native_controls {
        out.extend(
            [
                "--osc=no",
                "--osd-level=0",
                "--input-default-bindings=no",
                "--input-builtin-bindings=no",
                "--input-vo-keyboard=no",
                // Left-drag would move mpv's own window; under --wid that is the video square.
                "--window-dragging=no",
                "--input-builtin-dragging=no",
            ]
            .map(String::from),
        );
    }
    // Subtitles are downloaded by the app (YouTube refuses mpv's own request for them) and
    // added with `sub-add`, so mpv has none of its own.
    out.push(format!("--sub-scale={}", s.sub_scale));
    if let (true, Some(script)) = (s.sponsorblock, sponsorblock_script()) {
        out.push(format!("--script={script}"));
        // `-append`: a plain `--script-opts=` would replace the list, dropping the yt-dlp path
        // above (mpv would run yt-dlp itself and never use the answers looked up ahead).
        out.push(format!("--script-opts-append=sponsorblock_minimal-categories={}", s.skip_segments.join(";")));
    }
    if output != VideoOutput::Separate
        && let Some(script) = cached_script("stream_error.lua", include_str!("../stream_error.lua"))
    {
        out.push(format!("--script={script}"));
    }
    // The app's hover bar, independent of mpv's own controls above.
    if let (false, true, Some(script)) = (pip, s.video_controls, controls_script()) {
        out.push(format!("--script={script}"));
        // The subtitles button follows the one under the player (Settings → Player buttons).
        out.push(format!("--script-opts-append=gputube-controls-cc={}", if s.subtitles_button { "yes" } else { "no" }));
        // The In this video button follows the Chapters and Transcript toggles.
        out.push(format!("--script-opts-append=gputube-controls-chapters={}", if s.chapters || s.transcript { "yes" } else { "no" }));
        // Chapter marks and hover titles on the seek bar follow the Chapters toggle.
        out.push(format!("--script-opts-append=gputube-controls-chapterbar={}", if s.chapters { "yes" } else { "no" }));
    }
    if output == VideoOutput::Pip {
        // Bottom-right corner; the title lets tiling WMs float it (e.g. i3 for_window rules).
        out.extend(["--ontop", "--geometry=480x270-24-24", "--title=gputube PiP"].map(String::from));
    }
    out.extend(s.mpv_args.split_whitespace().map(String::from));
    out
}

/// Play `url` from `start` in an mpv window of its own, beside the app's player (right click →
/// Play in separate window): mpv's own controls and keys, the same quality, login, SponsorBlock
/// and extra options, and this program as its yt-dlp. Like the main player it ends with the app.
pub fn play_separate(cfg: &Config, s: &Settings, url: &str, start: f64) -> Result<(), String> {
    let mut cmd = tools::mpv();
    cmd.env(crate::backend::prefetch::SEPARATE_ENV, "1");
    cmd.env("PYCRYPTODOME_DISABLE_GMP", "1")
        .args(ytdl_hook_arg())
        .envs(crate::backend::prefetch::environment())
        .envs(crate::backend::proxy::url().map(|_| (crate::backend::prefetch::RELAY_ENV, "1")))
        .args(window_options(cfg, s, VideoOutput::Separate))
        .arg("--force-window=immediate")
        .arg(format!("--volume={}", s.volume))
        .arg(format!("--speed={}", s.speed))
        .arg(format!("--start={start}"))
        .arg("--")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    process::die_with_parent(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| format!("cannot start mpv: {e}"))?;
    // Reaped when it is closed, so no zombie stays behind.
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// The hover-controls script (controls.lua), written to the cache dir so mpv can load it.
fn controls_script() -> Option<String> {
    cached_script("controls.lua", include_str!("../controls.lua"))
}

fn cached_script(name: &str, src: &str) -> Option<String> {
    let dir = crate::backend::store::cache_dir();
    let path = dir.join(name);
    if std::fs::read_to_string(&path).ok().as_deref() != Some(src) {
        std::fs::create_dir_all(&dir).ok()?;
        std::fs::write(&path, src).ok()?;
    }
    Some(path.display().to_string())
}

/// Path of the SponsorBlock mpv script, from GPUTUBE_SPONSORBLOCK (the Nix wrapper and AppImage set it).
pub fn sponsorblock_script() -> Option<String> {
    std::env::var("GPUTUBE_SPONSORBLOCK").ok().filter(|p| std::path::Path::new(p).exists())
}

// mpv accepts newline-delimited IPC commands. Serialize the fixed batch once
// and send it as a single write rather than formatting every property per poll.
const PROPERTIES: [&str; 18] = ["time-pos", "duration", "pause", "fullscreen", "path", "idle-active", "eof-reached", "chapter-list", "user-data/gputube/help", "mute", "volume", "user-data/gputube/action", "track-list", "sub-visibility", "user-data/gputube/stream-error", "seeking", "paused-for-cache", "hwdec-current"];
static STATE_REQUEST: std::sync::LazyLock<Vec<u8>> = std::sync::LazyLock::new(|| {
    let mut batch = Vec::new();
    for (i, prop) in PROPERTIES.iter().enumerate() {
        writeln!(batch, "{}", json!({ "command": ["get_property", prop], "request_id": i })).unwrap();
    }
    batch
});

const LOAD_REQUEST_ID: u64 = 1;

fn replacement_commands(format: &str, url: &str, start: f64, paused: bool) -> Vec<u8> {
    let mut batch = Vec::new();
    for cmd in [
        json!(["stop"]),
        json!(["set_property", "user-data/gputube/stream-error", ""]),
        json!(["set_property", "ytdl-format", format]),
        json!(["set_property", "start", start.to_string()]),
        json!(["set_property", "sub-visibility", true]),
        json!(["set_property", "pause", paused]),
    ] {
        writeln!(batch, "{}", json!({"command": cmd})).unwrap();
    }
    writeln!(batch, "{}", json!({"command": ["loadfile", url, "replace"], "request_id": LOAD_REQUEST_ID})).unwrap();
    batch
}

fn state_reply(reader: impl BufRead) -> Option<[Value; PROPERTIES.len()]> {
    let mut replies = std::array::from_fn(|_| Value::Null);
    let mut received = [false; PROPERTIES.len()];
    let mut remaining = PROPERTIES.len();
    for line in reader.lines() {
        let mut v: Value = serde_json::from_str(&line.ok()?).ok()?;
        let Some(id) = v["request_id"].as_u64().and_then(|i| usize::try_from(i).ok()) else { continue };
        if id >= received.len() || received[id] { continue; }
        received[id] = true;
        if let Some(data) = v.get_mut("data") {
            replies[id] = data.take();
        }
        remaining -= 1;
        if remaining == 0 { return Some(replies); }
    }
    None
}

/// Current playback state, or None if mpv doesn't answer. Blocks while mpv is busy opening a
/// video (it answers only after yt-dlp finishes), so never call it on the UI thread.
pub fn query(socket: &Path) -> Option<State> {
    let mut s = ipc::Stream::connect(socket).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(2))).ok();
    s.write_all(&STATE_REQUEST).ok()?;
    let mut vals = state_reply(BufReader::new(s))?;
    let tracks = vals[12].take();
    let tracks = tracks.as_array().map_or(&[][..], Vec::as_slice);
    let ours: Vec<&Value> = tracks
        .iter()
        .filter(|t| t["type"] == "sub" && t["external-filename"].as_str().is_some_and(|f| f.starts_with('/')))
        .collect();
    Some(State {
        position: vals[0].as_f64().unwrap_or(0.0),
        playing: vals[0].is_number(),
        duration: vals[1].as_f64().unwrap_or(0.0),
        paused: vals[2].as_bool().unwrap_or(false),
        fullscreen: vals[3].as_bool().unwrap_or(false),
        path: vals[4].as_str().unwrap_or_default().to_string(),
        idle: vals[5].as_bool().unwrap_or(false),
        ended: vals[6].as_bool().unwrap_or(false),
        chapters: vals[7]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|c| Some((c["time"].as_f64()?, c["title"].as_str().unwrap_or_default().to_string())))
                    .collect()
            })
            .unwrap_or_default(),
        help: vals[8].as_str() == Some("yes") || vals[8].as_bool() == Some(true),
        muted: vals[9].as_bool().unwrap_or(false),
        volume: vals[10].as_f64(),
        action: vals[11].as_str().unwrap_or_default().to_string(),
        sub_tracks: ours.len() as u32,
        sub_id: ours.first().and_then(|t| t["id"].as_i64()),
        sub_on: vals[13].as_bool().unwrap_or(false) && ours.iter().any(|t| t["selected"] == true),
        height: tracks.iter().find(|t| t["type"] == "video" && t["selected"] == true).and_then(|t| t["demux-h"].as_u64()).map(|h| h as u32),
        error: vals[14].as_str().map(String::from).filter(|s| !s.is_empty()),
        seeking: vals[15].as_bool().unwrap_or(false),
        paused_for_cache: vals[16].as_bool().unwrap_or(false),
        decoder: vals[17].as_str().map(String::from),
    })
}

impl Drop for Mpv {
    fn drop(&mut self) {
        if let Some(c) = self.child.as_mut() {
            let _ = c.kill();
        }
        let _ = std::fs::remove_file(&self.socket);
    }
}

fn mpv_log() -> Stdio {
    let dir = crate::backend::store::cache_dir();
    let _ = std::fs::create_dir_all(&dir);
    std::fs::File::create(dir.join("mpv.log")).map_or(Stdio::null(), Stdio::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoder_preferences_preserve_fallbacks_and_user_options() {
        let options = |output: VideoOutput, vaapi, enabled, args| {
            let mut out = Vec::new();
            output.decoder_options(&mut out, true, vaapi, enabled, args);
            out
        };
        use VideoOutput::*;
        assert_eq!(
            options(RenderContext, true, true, ""),
            ["--gpu-hwdec-interop=vaapi", "--hwdec=vaapi,auto-safe"]
        );
        assert_eq!(
            options(ChildWindow, true, true, ""),
            ["--hwdec=vaapi-copy,auto-copy"]
        );
        assert_eq!(
            options(RenderContext, false, true, ""),
            ["--hwdec=auto-safe"]
        );
        assert_eq!(options(ChildWindow, false, true, ""), ["--hwdec=auto-copy"]);
        assert_eq!(
            options(RenderContext, true, false, ""),
            ["--gpu-hwdec-interop=no"]
        );
        assert!(options(ChildWindow, true, false, "").is_empty());
        for arg in [
            "--hwdec=no",
            "--hwdec=nvdec",
            "--gpu-hwdec-interop=all",
            "--vaapi-device=/dev/dri/renderD129",
        ] {
            assert_eq!(
                options(RenderContext, true, true, arg),
                ["--hwdec=auto-safe"]
            );
            assert!(options(RenderContext, true, false, arg).is_empty());
        }
        for output in [Pip, Separate] {
            assert_eq!(options(output, true, true, ""), ["--hwdec=auto-safe"]);
        }
    }

    #[test]
    fn copy_workaround_only_applies_to_native_x11_children() {
        assert_eq!(VideoOutput::ChildWindow.hwdec_option(true), "--hwdec=auto-copy");
        assert_eq!(VideoOutput::ChildWindow.hwdec_option(false), "--hwdec=auto-safe");
        for output in [VideoOutput::RenderContext, VideoOutput::Pip, VideoOutput::Separate] {
            assert_eq!(output.hwdec_option(true), "--hwdec=auto-safe");
            assert_eq!(output.hwdec_option(false), "--hwdec=auto-safe");
        }
    }

    #[test]
    fn replacement_orders_stop_and_settings_before_one_load() {
        let url = "test\nfile.mp4";
        let batch = replacement_commands("best", url, 70.5, true);
        let commands: Vec<Value> = batch.lines().map(|line| {
            serde_json::from_str::<Value>(&line.unwrap()).unwrap()["command"].take()
        }).collect();
        assert_eq!(commands, vec![
            json!(["stop"]),
            json!(["set_property", "user-data/gputube/stream-error", ""]),
            json!(["set_property", "ytdl-format", "best"]),
            json!(["set_property", "start", "70.5"]),
            json!(["set_property", "sub-visibility", true]),
            json!(["set_property", "pause", true]),
            json!(["loadfile", url, "replace"]),
        ]);
    }

    #[test]
    fn each_poll_requires_one_reply_per_property_in_any_order() {
        let requests: Vec<_> = STATE_REQUEST.lines().map(|line| serde_json::from_str::<Value>(&line.unwrap()).unwrap()).collect();
        assert_eq!(requests.len(), PROPERTIES.len());
        let mut response = Vec::new();
        writeln!(response, "{}", json!({"event":"file-loaded"})).unwrap();
        writeln!(response, "{}", json!({"request_id": 999})).unwrap();
        for i in (1..requests.len()).rev() {
            assert_eq!(requests[i]["request_id"], i);
            assert_eq!(requests[i]["command"][1], PROPERTIES[i]);
            writeln!(response, "{}", json!({"request_id":i, "data": i})).unwrap();
        }
        writeln!(response, "{}", json!({"request_id": 1, "data": 999})).unwrap();
        assert!(state_reply(response.as_slice()).is_none());
        writeln!(response, "{}", json!({"request_id": 0, "error":"property unavailable"})).unwrap();
        let reply = state_reply(response.as_slice()).unwrap();
        assert!(reply[0].is_null());
        assert_eq!(reply[1],1);
    }
}
