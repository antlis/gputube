//! The experimental Shaka/SABR playback backend: YouTube's SABR streaming played by Shaka Player
//! (and googlevideo's SABR adapter) inside a webview.
//!
//! The webview page is served by a small local HTTP server, which also proxies the page's
//! YouTube/googlevideo requests (adding the CORS headers a local page needs and routing them
//! through Settings → Network) and serves downloaded videos for the `<video>` element with Range
//! support. The page talks back over the webview's IPC channel: state snapshots every 250 ms and
//! one-line log/error messages.

use super::player::{PlayRequest, State};
use crate::backend::store::Settings;
use crate::platform::webview::WebView;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs::File;
use std::hash::{BuildHasher, Hash, Hasher};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const PAGE: &str = include_str!("shaka/player.html");
const SCRIPT: &str = include_str!("shaka/player.js");
const USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

/// State the webview reports and the flags the app side keeps (fullscreen, path).
pub(crate) struct Shared {
    state: State,
    path: String,
    fullscreen: bool,
    action: String,
}

fn handle_message(shared: &Arc<Mutex<Shared>>, msg: &str) {
    let Ok(v) = serde_json::from_str::<Value>(msg) else { return };
    match v["type"].as_str() {
        Some("state") => {
            let Ok(mut s) = shared.lock() else { return };
            let st = &mut s.state;
            st.idle = v["idle"].as_bool().unwrap_or(false);
            st.playing = v["playing"].as_bool().unwrap_or(false);
            st.paused = v["paused"].as_bool().unwrap_or(true);
            st.ended = v["ended"].as_bool().unwrap_or(false);
            st.position = v["position"].as_f64().unwrap_or(0.);
            st.duration = v["duration"].as_f64().unwrap_or(0.);
            st.volume = v["volume"].as_f64().map(|x| x.clamp(0., 100.));
            st.muted = v["muted"].as_bool().unwrap_or(false);
            st.height = v["height"].as_u64().map(|h| h as u32);
            st.audio_tracks = v["audio_tracks"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|t| Some((t["id"].as_str()?.to_string(), t["label"].as_str()?.to_string())))
                        .collect()
                })
                .unwrap_or_default();
            st.audio_track = v["audio_track"].as_str().filter(|s| !s.is_empty()).map(str::to_string);
            st.sub_tracks = v["sub_tracks"].as_u64().unwrap_or(0) as u32;
            st.sub_on = v["sub_on"].as_bool().unwrap_or(false);
            st.sub_id = (st.sub_tracks > 0).then_some(1);
            st.seeking = v["seeking"].as_bool().unwrap_or(false);
            st.paused_for_cache = v["paused_for_cache"].as_bool().unwrap_or(false);
            st.error = v["error"].as_str().filter(|e| !e.is_empty()).map(str::to_string);
            if let Some(items) = v["chapters"].as_array() {
                st.chapters = items
                    .iter()
                    .filter_map(|c| Some((c.get(0)?.as_f64()?, c.get(1)?.as_str()?.to_string())))
                    .collect();
            }
        }
        Some("log") => {
            if let Some(m) = v["message"].as_str().filter(|m| !m.is_empty()) {
                eprintln!("gputube: shaka: {m}");
            }
        }
        Some("action") => {
            if let (Some(a), Ok(mut s)) = (v["action"].as_str(), shared.lock()) {
                if !a.is_empty() {
                    s.action = a.to_string();
                }
            }
        }
        _ => {}
    }
}

/// What the tick loop polls: the latest state the page reported.
pub(crate) fn query(shared: &Arc<Mutex<Shared>>) -> Option<State> {
    let mut s = shared.lock().ok()?;
    let mut st = s.state.clone();
    st.path = s.path.clone();
    st.fullscreen = s.fullscreen;
    st.action = std::mem::take(&mut s.action);
    st.help = false;
    if st.sub_tracks > 0 {
        st.sub_id = Some(1);
    }
    Some(st)
}

pub(crate) struct Shaka {
    shared: Arc<Mutex<Shared>>,
    server: LocalServer,
    webview: Option<WebView>,
    loaded: bool,
    /// The settings that change what is loaded: max quality, audio only, skip AV1.
    last_cfg: Option<(u32, bool, bool)>,
}

impl Shaka {
    pub(crate) fn new() -> Result<Self, String> {
        let server = LocalServer::start()?;
        let shared = Arc::new(Mutex::new(Shared {
            state: State { idle: true, ..Default::default() },
            path: String::new(),
            fullscreen: false,
            action: String::new(),
        }));
        Ok(Self { shared, server, webview: None, loaded: false, last_cfg: None })
    }

    /// The webview exists and runs.
    pub(crate) fn engine_alive(&self) -> bool {
        self.webview.as_ref().is_some_and(WebView::alive)
    }

    pub(crate) fn alive(&mut self) -> bool {
        self.loaded && self.engine_alive()
    }

    pub(crate) fn will_restart(&self) -> bool {
        !self.engine_alive()
    }

    pub(crate) fn config_changed(&self, s: &Settings) -> bool {
        self.loaded && self.engine_alive() && self.last_cfg != Some((s.max_quality, s.audio_only, s.prefer_hw_codecs))
    }

    fn ensure_webview(&mut self, wid: u32) -> Result<(), String> {
        if self.engine_alive() {
            return Ok(());
        }
        let shared = self.shared.clone();
        let on_message: Box<dyn Fn(String) + Send + 'static> = Box::new(move |msg| handle_message(&shared, &msg));
        let wv = WebView::new(wid, &self.server.url(), USER_AGENT, on_message)?;
        self.webview = Some(wv);
        Ok(())
    }

    /// Create the webview and load the page ahead of the first video, warming its JavaScript
    /// and YouTube session.
    pub(crate) fn prepare(&mut self, wid: Option<u32>) -> Result<(), String> {
        let Some(wid) = wid.filter(|_| !self.engine_alive()) else { return Ok(()) };
        self.ensure_webview(wid)?;
        self.eval_cmd(json!({ "cmd": "warm" }));
        Ok(())
    }

    pub(crate) fn prefetch(&self, id: &str) {
        if !self.engine_alive() {
            return;
        }
        self.eval_cmd(json!({
            "cmd": "prefetch",
            "videoId": id,
            "auth": crate::backend::oauth::web_credentials(),
        }));
    }

    pub(crate) fn play(&mut self, req: &PlayRequest, volume: f32) -> Result<(), String> {
        if req.pip {
            return Err("Shaka/SABR has no picture-in-picture; pick the mpv player for it".into());
        }
        let Some(wid) = req.wid.filter(|_| req.host.is_none()) else {
            return Err("Shaka/SABR needs an X11 window: restart GPUTube with X11 (or XWayland) available".into());
        };
        let (kind, video_id, file_url) = if let Some(link) = crate::backend::yt::parse_video_link(req.url) {
            ("youtube", link.id, String::new())
        } else {
            let path = std::fs::canonicalize(req.url).map_err(|_| format!("not a YouTube link or file: {}", req.url))?;
            if !path.is_file() {
                return Err(format!("not a file: {}", req.url));
            }
            ("file", String::new(), self.server.file_url(&path))
        };
        self.ensure_webview(wid)?;
        let (audio_only, max_height) = super::player::quality_plan(req.quality, req.settings);
        self.last_cfg = Some((req.settings.max_quality, req.settings.audio_only, req.settings.prefer_hw_codecs));
        {
            let mut s = self.shared.lock().map_err(|_| "shaka state poisoned".to_string())?;
            s.path = req.url.to_string();
            let muted = s.state.muted;
            let fullscreen = s.fullscreen;
            s.state = State {
                path: req.url.to_string(),
                idle: false,
                playing: false,
                ended: false,
                chapters: Vec::new(),
                help: false,
                action: String::new(),
                position: req.start,
                duration: 0.,
                paused: req.paused,
                muted,
                volume: Some(volume as f64),
                fullscreen,
                sub_tracks: 0,
                sub_id: None,
                sub_on: false,
                height: None,
                audio_tracks: Vec::new(),
                audio_track: None,
                error: None,
                seeking: false,
                paused_for_cache: true,
            };
            s.action.clear();
        }
        self.loaded = true;
        self.eval_cmd(json!({
            "cmd": "load",
            "kind": kind,
            "videoId": video_id,
            "url": file_url,
            "start": req.start,
            "paused": req.paused,
            "volume": volume,
            "speed": req.speed,
            "maxHeight": max_height,
            "quality": req.quality,
            "audioOnly": audio_only,
            "preferHwCodecs": req.settings.prefer_hw_codecs,
            "videoControls": req.settings.video_controls,
            "subtitlesButton": req.settings.subtitles_button,
            "auth": crate::backend::oauth::web_credentials(),
        }));
        Ok(())
    }

    pub(crate) fn stop(&mut self) {
        if self.loaded {
            self.eval_cmd(json!({ "cmd": "stop" }));
        }
        self.loaded = false;
        if let Ok(mut s) = self.shared.lock() {
            s.state.idle = true;
            s.state.playing = false;
            s.state.paused_for_cache = false;
        }
    }

    pub(crate) fn eval_cmd(&self, cmd: Value) {
        if let Some(wv) = self.webview.as_ref().filter(|w| w.alive()) {
            wv.eval(&format!("window.__gputube && window.__gputube.cmd({cmd});"));
        }
    }

    pub(crate) fn set_speed(&self, speed: f32) {
        self.eval_cmd(json!({ "cmd": "setSpeed", "speed": speed }));
    }

    pub(crate) fn select_audio_track(&self, id: &str) {
        self.eval_cmd(json!({ "cmd": "selectAudioTrack", "id": id }));
    }

    /// Switch video quality without reloading; audio-only still needs a fresh manifest.
    pub(crate) fn set_quality(&self, pick: Option<u32>, s: &Settings) -> bool {
        let (audio_only, max_height) = super::player::quality_plan(pick, s);
        if audio_only {
            return false;
        }
        self.eval_cmd(json!({
            "cmd": "setQuality",
            "quality": pick.unwrap_or(0),
            "maxHeight": max_height,
        }));
        true
    }

    pub(crate) fn set_ui_settings(&self, s: &Settings) {
        self.eval_cmd(json!({
            "cmd": "setControls",
            "videoControls": s.video_controls,
            "subtitlesButton": s.subtitles_button,
        }));
    }

    pub(crate) fn show_controls(&self) {
        self.eval_cmd(json!({ "cmd": "showControls" }));
    }

    pub(crate) fn pointer(&self, at: Option<(i32, i32)>, button: Option<u8>, double: bool) {
        let cmd = match (at, button) {
            (None, _) => json!({ "cmd": "pointer", "kind": "leave" }),
            (Some((x, y)), None) => json!({ "cmd": "pointer", "kind": "move", "x": x, "y": y }),
            (Some((x, y)), Some(0)) => json!({ "cmd": "pointer", "kind": "left", "x": x, "y": y, "double": double }),
            (Some((x, y)), Some(2)) => json!({ "cmd": "pointer", "kind": "right", "x": x, "y": y }),
            _ => return,
        };
        self.eval_cmd(cmd);
    }

    /// Send the seek bar's preview sheets to the page, re-signing their file paths with the
    /// local server's tokens. Empty clears the storyboard.
    pub(crate) fn set_storyboard(&self, storyboard: &str) {
        if storyboard.is_empty() {
            self.eval_cmd(json!({ "cmd": "setStoryboard", "storyboard": null }));
            return;
        }
        let Ok(mut v) = serde_json::from_str::<Value>(storyboard) else { return };
        if let Some(sheets) = v["sheets"].as_array_mut() {
            for sheet in sheets.iter_mut().filter_map(|s| s.as_object_mut()) {
                if let Some(file) = sheet.get("file").and_then(|f| f.as_str()).map(str::to_string) {
                    sheet.insert("file".into(), Value::String(self.server.file_url(Path::new(&file))));
                }
            }
        }
        self.eval_cmd(json!({ "cmd": "setStoryboard", "storyboard": v }));
    }

    pub(crate) fn toggle_pause(&self) {
        self.eval_cmd(json!({ "cmd": "togglePause" }));
    }

    pub(crate) fn pause(&self) {
        self.eval_cmd(json!({ "cmd": "pause" }));
    }

    pub(crate) fn seek_relative(&self, secs: f64) {
        self.eval_cmd(json!({ "cmd": "seekBy", "delta": secs }));
    }

    pub(crate) fn seek_absolute(&self, secs: f64) {
        self.eval_cmd(json!({ "cmd": "seekTo", "time": secs }));
    }

    pub(crate) fn set_volume(&self, volume: f32) {
        self.eval_cmd(json!({ "cmd": "setVolume", "volume": volume }));
    }

    pub(crate) fn toggle_mute(&self) {
        self.eval_cmd(json!({ "cmd": "toggleMute" }));
    }

    pub(crate) fn toggle_loop(&self) {
        self.eval_cmd(json!({ "cmd": "toggleLoop" }));
    }

    pub(crate) fn toggle_stats(&self) {
        self.eval_cmd(json!({ "cmd": "toggleStats" }));
    }

    pub(crate) fn set_fullscreen(&self, on: bool) {
        if let Ok(mut s) = self.shared.lock() {
            s.fullscreen = on;
            s.state.fullscreen = on;
        }
    }

    pub(crate) fn add_subtitle(&self, file: &Path) {
        match std::fs::read_to_string(file) {
            Ok(vtt) => self.eval_cmd(json!({ "cmd": "addSubtitle", "vtt": vtt })),
            Err(e) => eprintln!("gputube: shaka subtitle: {e}"),
        }
    }

    pub(crate) fn show_subtitles(&self, on: bool) {
        self.eval_cmd(json!({ "cmd": "showSubtitles", "on": on }));
    }

    pub(crate) fn poller(&mut self) -> Option<Arc<Mutex<Shared>>> {
        self.alive().then(|| self.shared.clone())
    }
}

// ---------------------------------------------------------------------------------------------
// Local HTTP server: the page, a same-origin proxy for YouTube requests, and local media files.

struct LocalServer {
    port: u16,
    files: Arc<Mutex<HashMap<String, PathBuf>>>,
    stop: Arc<AtomicBool>,
}

struct AgentState {
    proxy: Option<String>,
    agent: ureq::Agent,
}

fn build_agent(proxy: Option<&str>) -> ureq::Agent {
    let mut b = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(45))
        .timeout_write(Duration::from_secs(10))
        .max_idle_connections_per_host(8);
    if let Some(p) = proxy.and_then(|p| ureq::Proxy::new(p).ok()) {
        b = b.proxy(p);
        match native_tls::TlsConnector::new() {
            Ok(tls) => b = b.tls_connector(Arc::new(tls)),
            Err(e) => eprintln!("gputube: shaka TLS: {e}"),
        }
    }
    b.build()
}

impl LocalServer {
    fn start() -> Result<Self, String> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| format!("local server: {e}"))?;
        listener.set_nonblocking(true).map_err(|e| format!("local server: {e}"))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let files: Arc<Mutex<HashMap<String, PathBuf>>> = Arc::new(Mutex::new(HashMap::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let initial_proxy = crate::backend::proxy::url();
        let agents = Arc::new(Mutex::new(AgentState { agent: build_agent(initial_proxy.as_deref()), proxy: initial_proxy }));
        let (files2, stop2, agents2) = (files.clone(), stop.clone(), agents.clone());
        std::thread::spawn(move || {
            while !stop2.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let (files, agents) = (files2.clone(), agents2.clone());
                        std::thread::spawn(move || {
                            let _ = serve_http(stream, &files, &agents);
                        });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(20)),
                    Err(_) => break,
                }
            }
        });
        Ok(Self { port, files, stop })
    }

    fn url(&self) -> String {
        format!("http://127.0.0.1:{}/", self.port)
    }

    fn file_url(&self, path: &Path) -> String {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        path.hash(&mut hasher);
        let mut hasher2 = std::collections::hash_map::RandomState::new().build_hasher();
        (path, hasher.finish()).hash(&mut hasher2);
        let token = format!("{:016x}{:016x}", hasher.finish(), hasher2.finish());
        if let Ok(mut files) = self.files.lock() {
            files.insert(token.clone(), path.to_path_buf());
        }
        format!("http://127.0.0.1:{}/media?token={token}", self.port)
    }
}

impl Drop for LocalServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn serve_http(mut stream: TcpStream, files: &Arc<Mutex<HashMap<String, PathBuf>>>, agents: &Arc<Mutex<AgentState>>) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    stream.set_write_timeout(Some(Duration::from_secs(30)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    if reader.read_line(&mut line)? == 0 {
        return Ok(());
    }
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let target = parts.next().unwrap_or("/").to_string();
    let mut headers: Vec<(String, String)> = Vec::new();
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h)? == 0 {
            break;
        }
        let h = h.trim_end_matches(['\r', '\n']);
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    let body_len = header(&headers, "content-length").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
    if body_len > 32 * 1024 * 1024 {
        return send_status(&mut stream, 413, "Payload Too Large", &[], b"");
    }
    let mut body = vec![0u8; body_len];
    if body_len > 0 {
        reader.read_exact(&mut body)?;
    }
    let (path, query) = target.split_once('?').unwrap_or((target.as_str(), ""));
    match path {
        "/" | "/player.html" => {
            if method != "GET" && method != "HEAD" {
                return send_status(&mut stream, 405, "Method Not Allowed", &[], b"");
            }
            send_body(&mut stream, 200, "OK", "text/html; charset=utf-8", PAGE.as_bytes(), method == "HEAD")
        }
        "/player.js" => {
            if method != "GET" && method != "HEAD" {
                return send_status(&mut stream, 405, "Method Not Allowed", &[], b"");
            }
            send_body(&mut stream, 200, "OK", "text/javascript; charset=utf-8", SCRIPT.as_bytes(), method == "HEAD")
        }
        "/favicon.ico" => send_status(&mut stream, 204, "No Content", &[], b""),
        "/media" => {
            let params = parse_query(query);
            let path = params.get("token").and_then(|t| files.lock().ok()?.get(t).cloned());
            match path {
                Some(path) if method == "GET" || method == "HEAD" => serve_media(&mut stream, &method, &headers, &path),
                Some(_) => send_status(&mut stream, 405, "Method Not Allowed", &[], b""),
                None => send_status(&mut stream, 404, "Not Found", &[], b""),
            }
        }
        "/__proxy" => {
            let params = parse_query(query);
            let host = params.get("__host").cloned().unwrap_or_default();
            let path = params.get("__path").cloned().unwrap_or_else(|| "/".into());
            if !host_allowed(&host) || !path.starts_with('/') {
                return send_status(&mut stream, 400, "Bad Request", &[], b"");
            }
            let target = format!("https://{host}{path}");
            let manifest = params.get("__manifest").map(String::as_str);
            proxy_request(&mut stream, &method, &target, &host, &headers, &body, manifest, agents)
        }
        _ => send_status(&mut stream, 404, "Not Found", &[], b""),
    }
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
}

fn send_body(stream: &mut TcpStream, status: u16, reason: &str, ctype: &str, body: &[u8], head: bool) -> std::io::Result<()> {
    write!(stream, "HTTP/1.1 {status} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n", body.len())?;
    if !head {
        stream.write_all(body)?;
    }
    stream.flush()
}

fn send_status(stream: &mut TcpStream, status: u16, reason: &str, extra: &[(&str, String)], body: &[u8]) -> std::io::Result<()> {
    write!(stream, "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n", body.len())?;
    for (k, v) in extra {
        write!(stream, "{k}: {v}\r\n")?;
    }
    stream.write_all(b"\r\n")?;
    stream.write_all(body)?;
    stream.flush()
}

fn proxy_request(
    stream: &mut TcpStream,
    method: &str,
    target: &str,
    host: &str,
    headers: &[(String, String)],
    body: &[u8],
    manifest: Option<&str>,
    agents: &Arc<Mutex<AgentState>>,
) -> std::io::Result<()> {
    let agent = {
        let current = crate::backend::proxy::url();
        let mut state = agents.lock().unwrap();
        if state.proxy != current {
            state.agent = build_agent(current.as_deref());
            state.proxy = current;
        }
        state.agent.clone()
    };
    let send = |target: &str, host: &str| {
        let mut req = agent.request(method, target);
        for (k, v) in headers {
            if forward_header(k) {
                req = req.set(k, v);
            }
        }
        req = req.set("Accept-Encoding", "identity");
        let hostname = host.split(':').next().unwrap_or(host);
        if hostname == "youtube.com" || hostname.ends_with(".youtube.com") {
            req = req.set("Origin", "https://www.youtube.com").set("Referer", "https://www.youtube.com/");
        }
        req = req.set("User-Agent", USER_AGENT);
        match method {
            "POST" | "PUT" | "PATCH" => req.send_bytes(body),
            _ => req.call(),
        }
    };
    let mut resp = match send(target, host) {
        Ok(r) => r,
        Err(ureq::Error::Status(_, r)) => r,
        Err(e) => return send_status(stream, 502, "Bad Gateway", &[], format!("upstream: {e}").as_bytes()),
    };
    // YouTube's live segment signatures expire after a few seconds; if a queued retry sends a
    // stale one, refresh it from the current manifest and try once more.
    if resp.status() == 403 {
        if let Some(manifest_url) = manifest {
            if let Some((fresh, fresh_host)) = refresh_live_target(&agent, manifest_url, target) {
                let fresh_resp = match send(&fresh, &fresh_host) {
                    Ok(r) => r,
                    Err(ureq::Error::Status(_, r)) => r,
                    Err(e) => return send_status(stream, 502, "Bad Gateway", &[], format!("upstream: {e}").as_bytes()),
                };
                if fresh_resp.status() != 403 {
                    resp = fresh_resp;
                }
            }
        }
    }
    let status = resp.status();
    let reason = resp.status_text().to_string();
    write!(stream, "HTTP/1.1 {status} {reason}\r\n")?;
    if let Some(v) = resp.header("content-type") {
        write!(stream, "Content-Type: {v}\r\n")?;
    }
    for k in ["content-range", "accept-ranges", "content-disposition"] {
        if let Some(v) = resp.header(k) {
            write!(stream, "{}: {v}\r\n", title_header(k))?;
        }
    }
    write!(stream, "Cache-Control: no-store\r\nConnection: close\r\nTransfer-Encoding: chunked\r\n\r\n")?;
    let mut reader = resp.into_reader();
    let mut buf = [0u8; 16384];
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(_) => break,
        };
        if write!(stream, "{n:x}\r\n").is_err() || stream.write_all(&buf[..n]).is_err() || stream.write_all(b"\r\n").is_err() {
            // The page aborted the request (Shaka does this once a SABR segment is complete).
            return Ok(());
        }
        let _ = stream.flush();
    }
    let _ = stream.write_all(b"0\r\n\r\n");
    let _ = stream.flush();
    Ok(())
}

fn title_header(name: &str) -> String {
    name.split('-').map(|p| {
        let mut c = p.chars();
        match c.next() {
            Some(f) => f.to_ascii_uppercase().to_string() + c.as_str(),
            None => String::new(),
        }
    }).collect::<Vec<_>>().join("-")
}

fn forward_header(name: &str) -> bool {
    if matches!(name, "content-type" | "accept" | "accept-language" | "range" | "authorization") {
        return true;
    }
    name.starts_with("x-")
}

fn refresh_live_target(agent: &ureq::Agent, manifest: &str, old_target: &str) -> Option<(String, String)> {
    let rest = manifest.strip_prefix("https://")?;
    let manifest_host = rest.split('/').next()?;
    if !host_allowed(manifest_host) {
        return None;
    }
    let itag_pos = old_target.rfind("/itag/")? + "/itag/".len();
    let itag_end = old_target[itag_pos..].find('/')? + itag_pos;
    let itag = &old_target[itag_pos..itag_end];
    if itag.is_empty() || !itag.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let seq_pos = old_target.rfind("/sq/")? + "/sq/".len();
    let seq_end = old_target[seq_pos..]
        .find(|c: char| !c.is_ascii_digit())
        .map_or(old_target.len(), |n| seq_pos + n);
    let seq = &old_target[seq_pos..seq_end];
    if seq.is_empty() {
        return None;
    }
    let mut req = agent.get(manifest).set("Accept-Encoding", "identity").set("User-Agent", USER_AGENT);
    if manifest_host.split(':').next().is_some_and(|h| h == "youtube.com" || h.ends_with(".youtube.com")) {
        req = req.set("Origin", "https://www.youtube.com").set("Referer", "https://www.youtube.com/");
    }
    let xml = req.call().ok()?.into_string().ok()?;
    let needle = format!("/itag/{itag}/");
    let mut base: Option<&str> = None;
    let mut pos = 0;
    while let Some(offset) = xml[pos..].find("<BaseURL>") {
        let start = pos + offset + "<BaseURL>".len();
        let Some(end) = xml[start..].find("</BaseURL>").map(|n| start + n) else { break };
        let candidate = &xml[start..end];
        if candidate.contains(&needle) {
            base = Some(candidate);
        }
        pos = end + "</BaseURL>".len();
    }
    let base = base?.replace("&amp;", "&");
    let host = base.strip_prefix("https://")?.split('/').next()?.to_string();
    let fresh = if base.ends_with('/') { format!("{base}sq/{seq}") } else { format!("{base}/sq/{seq}") };
    Some((fresh, host))
}

fn host_allowed(host: &str) -> bool {
    let hostname = host.split(':').next().unwrap_or("").to_ascii_lowercase();
    if hostname.is_empty() || hostname.contains('/') || hostname.contains('@') {
        return false;
    }
    let allowed = ["youtube.com", "googlevideo.com", "googleapis.com", "google.com", "gstatic.com", "ytimg.com", "googleusercontent.com", "ggpht.com"];
    allowed.iter().any(|d| hostname == *d || hostname.ends_with(&format!(".{d}")))
}

fn parse_query(query: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        out.insert(percent_decode(k), percent_decode(v));
    }
    out
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok());
                match hex {
                    Some(b) => {
                        out.push(b);
                        i += 3;
                    }
                    None => {
                        out.push(bytes[i]);
                        i += 1;
                    }
                }
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn mime_for(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref() {
        Some("mp4" | "m4v") => "video/mp4",
        Some("webm") => "video/webm",
        Some("mkv") => "video/x-matroska",
        Some("mov") => "video/quicktime",
        Some("mp3") => "audio/mpeg",
        Some("m4a") => "audio/mp4",
        Some("ogg" | "oga" | "opus") => "audio/ogg",
        Some("flac") => "audio/flac",
        Some("wav") => "audio/wav",
        _ => "application/octet-stream",
    }
}

struct MediaRange {
    start: u64,
    end: u64,
}

fn parse_range(value: &str, len: u64) -> Option<MediaRange> {
    if len == 0 {
        return None;
    }
    let rest = value.trim().strip_prefix("bytes=")?;
    let (a, b) = rest.split_once('-')?;
    if a.is_empty() {
        let suffix: u64 = b.parse().ok()?;
        if suffix == 0 {
            return None;
        }
        let start = len.saturating_sub(suffix);
        return Some(MediaRange { start, end: len - 1 });
    }
    let start: u64 = a.parse().ok()?;
    if start >= len {
        return None;
    }
    let end = if b.is_empty() { len - 1 } else { b.parse::<u64>().ok()?.min(len - 1) };
    (start <= end).then_some(MediaRange { start, end })
}

fn serve_media(stream: &mut TcpStream, method: &str, headers: &[(String, String)], path: &Path) -> std::io::Result<()> {
    let meta = match std::fs::metadata(path) {
        Ok(m) if m.is_file() => m,
        _ => return send_status(stream, 404, "Not Found", &[], b""),
    };
    let len = meta.len();
    let range = header(headers, "range").and_then(|v| parse_range(v, len));
    let (start, end, status, reason) = match range {
        Some(r) => (r.start, r.end, 206, "Partial Content"),
        None => (0, len.saturating_sub(1), 200, "OK"),
    };
    let content_len = if len == 0 { 0 } else { end.saturating_sub(start) + 1 };
    write!(
        stream,
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {}\r\nAccept-Ranges: bytes\r\nContent-Length: {content_len}\r\nConnection: close\r\n",
        mime_for(path)
    )?;
    if status == 206 {
        write!(stream, "Content-Range: bytes {start}-{end}/{len}\r\n")?;
    }
    stream.write_all(b"\r\n")?;
    if method == "HEAD" || content_len == 0 {
        return stream.flush();
    }
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(start))?;
    let mut remaining = content_len;
    let mut buf = [0u8; 65536];
    while remaining > 0 {
        let want = remaining.min(buf.len() as u64) as usize;
        let n = file.read(&mut buf[..want])?;
        if n == 0 {
            break;
        }
        stream.write_all(&buf[..n])?;
        remaining -= n as u64;
    }
    stream.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxy_hosts_are_limited_to_googles() {
        assert!(host_allowed("www.youtube.com"));
        assert!(host_allowed("rr1---sn-abc.googlevideo.com"));
        assert!(host_allowed("youtubei.googleapis.com"));
        assert!(!host_allowed("youtube.com.evil.example"));
        assert!(!host_allowed("localhost"));
        assert!(!host_allowed("127.0.0.1:8080"));
        assert!(!host_allowed("www.youtube.com@evil.example"));
    }

    #[test]
    fn query_values_and_paths_decode_once() {
        let q = parse_query("__host=www.youtube.com&__path=%2Fyoutubei%2Fv1%2Fplayer%3FprettyPrint%3Dfalse%26%24fields%3Da%252Cb");
        assert_eq!(q.get("__host").map(String::as_str), Some("www.youtube.com"));
        assert_eq!(q.get("__path").map(String::as_str), Some("/youtubei/v1/player?prettyPrint=false&$fields=a%2Cb"));
        assert_eq!(percent_decode("a+b%20c"), "a b c");
    }

    #[test]
    fn ranges_are_clamped_and_rejected() {
        let r = parse_range("bytes=10-19", 100).unwrap();
        assert_eq!((r.start, r.end), (10, 19));
        let r = parse_range("bytes=90-", 100).unwrap();
        assert_eq!((r.start, r.end), (90, 99));
        let r = parse_range("bytes=-10", 100).unwrap();
        assert_eq!((r.start, r.end), (90, 99));
        let r = parse_range("bytes=90-500", 100).unwrap();
        assert_eq!((r.start, r.end), (90, 99));
        assert!(parse_range("bytes=100-", 100).is_none());
        assert!(parse_range("items=0-5", 100).is_none());
    }
}
