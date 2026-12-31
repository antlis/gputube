//! Fast playback resolution: YouTube's InnerTube player API (visionOS client) answered as a
//! yt-dlp-shaped JSON document, so mpv's ytdl_hook can play ordinary videos without starting
//! yt-dlp. The TV client is tried next; its `n` and `signatureCipher` URL challenges are solved
//! by `backend::jsc` (embedded QuickJS, or Deno/Node when installed). Anything still unusual
//! (live, unavailable, unexpected format selector, no adaptive tracks) returns None and the caller
//! falls back to yt-dlp.

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const ORIGIN: &str = "https://www.youtube.com";
const UA: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const VISION_VERSION: &str = "1.02";
const VISION_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15";
const WEB_VERSION: &str = "2.20251120.01.00";
const TV_VERSION: &str = "5.20251120";
const TV_UA: &str = "Mozilla/5.0 (SMART-TV; Linux; Tizen 2.4.0) AppleWebKit/538.1 (KHTML, like Gecko) Version/2.4.0 TV Safari/538.1";
const VISITOR_TTL: Duration = Duration::from_secs(6 * 3600);

/// What the selected yt-dlp format means for a direct lookup. None means the selector is not
/// one this module knows, so yt-dlp must handle it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Choice {
    audio_only: bool,
    max_height: Option<u32>,
    skip_av1: bool,
    avoid_video: Option<u64>,
    prefer_m4a: bool,
}

fn choice(format: &str) -> Option<Choice> {
    if format.starts_with("bestaudio") {
        return Some(Choice { audio_only: true, max_height: None, skip_av1: false, avoid_video: None, prefer_m4a: format.contains("ext=m4a") });
    }
    if !(format.starts_with("bestvideo") || format.starts_with("best[") || format == "best") {
        return None;
    }
    let avoid_video = format.split_once("[format_id!=")
        .and_then(|(_, rest)| rest.split_once(']'))
        .and_then(|(id, _)| id.trim_matches('"').parse().ok());
    let max_height = ["height<=?", "height<="].iter().find_map(|needle| {
        let rest = format.split_once(needle)?.1;
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        digits.parse::<u32>().ok().filter(|h| *h > 0)
    });
    Some(Choice { audio_only: false, max_height, skip_av1: format.contains("vcodec!^=av01"), avoid_video, prefer_m4a: format.contains("bestaudio[ext=m4a]") })
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn audio_choice_path(id: &str) -> PathBuf {
    crate::backend::store::cache_dir().join("audio").join(format!("{id}.txt"))
}

pub(crate) fn audio_track_choice(id: &str) -> Option<String> {
    std::fs::read_to_string(audio_choice_path(id)).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// Remember the audio track picked for `id` (None: the default/original track).
pub(crate) fn set_audio_track_choice(id: &str, track: Option<&str>) -> Result<(), String> {
    let path = audio_choice_path(id);
    match track {
        Some(track) => {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            std::fs::write(&path, track).map_err(|e| e.to_string())
        }
        None => {
            let _ = std::fs::remove_file(&path);
            Ok(())
        }
    }
}

/// The audio tracks and the selected one reported in the kept answer for `id` (mpv plays
/// one chosen audio track; picking another reloads the video with it).
pub(crate) fn audio_tracks_for(id: &str) -> (Vec<(String, String)>, Option<String>) {
    let Some(bytes) = crate::backend::prefetch::kept_answer(id) else {
        return (Vec::new(), None);
    };
    let Ok(v) = serde_json::from_slice::<Value>(&bytes) else {
        return (Vec::new(), None);
    };
    let tracks = v["gputube_audio_tracks"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|t| Some((t["id"].as_str()?.to_string(), t["label"].as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_default();
    (tracks, v["gputube_audio_track"].as_str().map(str::to_string))
}

fn read_cached_visitor(path: &Path) -> Option<(String, u64)> {
    let text = std::fs::read(path).ok()?;
    let v: Value = serde_json::from_slice(&text).ok()?;
    let at = v["at"].as_u64()?;
    let value = v["value"].as_str().filter(|s| !s.is_empty())?.to_string();
    Some((value, at))
}

fn save_visitor(path: &Path, value: &str, at: u64) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    if std::fs::write(&tmp, serde_json::to_vec(&json!({ "value": value, "at": at })).unwrap_or_default()).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

/// Serialize cold lookups within this process. A late rejection must not evict a
/// newer visitor obtained by another worker or saved by the mpv shim.
#[derive(Default)]
struct VisitorCache(Mutex<Option<(String, u64)>>);

fn visitor_lock(path: &Path) -> Option<std::fs::File> {
    std::fs::create_dir_all(path.parent()?).ok()?;
    let file = std::fs::File::options().create(true).truncate(false).write(true).open(path.with_extension("lock")).ok()?;
    file.lock().ok()?;
    Some(file)
}

impl VisitorCache {
    fn get(&self, path: &Path, rejected: Option<&str>, fetch: impl FnOnce() -> Option<String>) -> Option<String> {
        let mut cached = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let now = now_secs();
        let valid = |(value, at): &(String, u64)| {
            Some(value.as_str()) != rejected && now.saturating_sub(*at) < VISITOR_TTL.as_secs()
        };
        // The mpv shim and app are separate processes. A rejected stream can
        // invalidate the disk entry while this process still holds a copy.
        if let Some(entry) = cached.as_ref().filter(|v| valid(v))
            && read_cached_visitor(path).as_ref() == Some(entry)
        {
            return Some(entry.0.clone());
        }
        // Coordinate the read and invalidation with other app and shim processes.
        // Never hold a filesystem lock during the network request.
        let lock = visitor_lock(path);
        *cached = read_cached_visitor(path);
        if cached.as_ref().is_some_and(|(v, _)| Some(v.as_str()) == rejected) && lock.is_some() {
            let _ = std::fs::remove_file(path);
        }
        *cached = cached.take().filter(valid);
        drop(lock);
        if let Some((value, _)) = cached.as_ref() {
            return Some(value.clone());
        }
        let value = fetch().filter(|v| !v.is_empty() && Some(v.as_str()) != rejected)?;
        let at = now_secs();
        if let Some(_lock) = visitor_lock(path) {
            if let Some((newer, when)) = read_cached_visitor(path).filter(valid) {
                *cached = Some((newer.clone(), when));
                return Some(newer);
            }
            save_visitor(path, &value, at);
        }
        *cached = Some((value.clone(), at));
        Some(value)
    }
}

/// A successful player response can contain streams the CDN rejects. Only
/// expire the anonymous visitor associated with the failed direct answer.
/// Never wait for another worker on the UI thread.
pub(super) fn reject_direct_answer(answer: &Path) {
    let path = crate::backend::store::cache_dir().join("visitor.json");
    let _ = invalidate_visitor(&path, answer);
}

fn invalidate_visitor(path: &Path, answer: &Path) -> Option<()> {
    let lock = std::fs::File::options().create(true).truncate(false).write(true)
        .open(path.with_extension("lock")).ok()?;
    lock.try_lock().ok()?;
    let visitor_time = path.metadata().ok()?.modified().ok()?;
    let mut file = std::fs::File::open(answer).ok()?;
    let metadata = file.metadata().ok()?;
    if visitor_time > metadata.modified().ok()? || metadata.len() > 2 << 20 {
        return None;
    }
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut file, &mut bytes).ok()?;
    let json: Value = serde_json::from_slice(&bytes).ok()?;
    if json["gputube_deferred_chapters"] != true || json["http_headers"]["User-Agent"] != VISION_UA {
        return None;
    }
    std::fs::remove_file(path).ok()
}

/// The anonymous visitor id YouTube's player requests like to carry. Kept in memory and on disk
/// for six hours: a fresh lookup starts a new visitor, and the player response can be worse.
fn visitor_data(rejected: Option<&str>) -> Option<String> {
    static CACHE: VisitorCache = VisitorCache(Mutex::new(None));
    CACHE.get(&crate::backend::store::cache_dir().join("visitor.json"), rejected, fetch_visitor)
}

fn fetch_visitor() -> Option<String> {
    let body = json!({ "context": { "client": { "clientName": "WEB", "clientVersion": WEB_VERSION, "hl": "en", "gl": "US" } } });
    let r = crate::backend::http::agent()
        .post("https://www.youtube.com/youtubei/v1/visitor_id?prettyPrint=false")
        .set("Origin", ORIGIN)
        .set("User-Agent", UA)
        .timeout(Duration::from_secs(8))
        .send_json(body)
        .ok()?
        .into_json::<Value>()
        .ok()?;
    Some(r.pointer("/responseContext/visitorData")?.as_str()?.to_string())
}

/// Fetch the visitor id, runtime and player script now, so the first playback request does
/// not pay for them.
pub(crate) fn warm() {
    std::thread::spawn(|| {
        let _ = visitor_data(None);
    });
    std::thread::spawn(crate::backend::jsc::warm);
}

fn post(endpoint: &str, body: Value, ua: &str, headers: &[(&str, &str)], timeout: Duration) -> Result<Value, String> {
    let mut req = crate::backend::http::agent()
        .post(&format!("{ORIGIN}/youtubei/v1/{endpoint}?prettyPrint=false"))
        .set("Origin", ORIGIN)
        .set("X-Origin", ORIGIN)
        .set("User-Agent", ua)
        .set("Content-Type", "application/json")
        .timeout(timeout);
    for (k, v) in headers {
        req = req.set(k, v);
    }
    req.send_json(body).map_err(|e| e.to_string())?.into_json::<Value>().map_err(|e| e.to_string())
}

fn player(video_id: &str, visitor: &str) -> Result<Value, String> {
    let mut client = json!({
        "clientName": "VISIONOS", "clientVersion": VISION_VERSION,
        "deviceMake": "Apple", "deviceModel": "RealityDevice17,1",
        "osName": "visionOS", "osVersion": "26.5.23O471",
        "hl": "en", "gl": "US", "userAgent": VISION_UA,
    });
    if !visitor.is_empty() {
        client["visitorData"] = json!(visitor);
    }
    let body = json!({ "videoId": video_id, "contentCheckOk": true, "racyCheckOk": true, "context": { "client": client } });
    let mut headers = vec![("X-YouTube-Client-Name", "101"), ("X-YouTube-Client-Version", VISION_VERSION)];
    if !visitor.is_empty() {
        headers.push(("X-Goog-Visitor-Id", visitor));
    }
    post("player", body, VISION_UA, &headers, Duration::from_secs(8))
}

fn next_page(video_id: &str) -> Result<Value, String> {
    let body = json!({ "videoId": video_id, "context": { "client": { "clientName": "WEB", "clientVersion": WEB_VERSION, "hl": "en", "gl": "US" } } });
    post("next", body, UA, &[("X-YouTube-Client-Name", "1"), ("X-YouTube-Client-Version", WEB_VERSION)], Duration::from_millis(2500))
}

/// The TV client's player response. Its stream URLs carry `n` and `signatureCipher`
/// challenges that `backend::jsc` solves; a signed-in TV account also gets account-only
/// playback (such as age-restricted videos) through the same request.
fn tv_player(video_id: &str, token: Option<&str>, sts: Option<u64>) -> Result<Value, String> {
    let body = json!({
        "videoId": video_id,
        "contentCheckOk": true,
        "racyCheckOk": true,
        "context": { "client": {
            "clientName": "TVHTML5", "clientVersion": TV_VERSION,
            "deviceMake": "Samsung", "deviceModel": "UKS9800",
            "osName": "Tizen", "osVersion": "2.4.0",
            "userAgent": TV_UA, "hl": "en", "gl": "US"
        }},
        "playbackContext": { "contentPlaybackContext": { "signatureTimestamp": sts } }
    });
    let auth = token.map(|t| format!("Bearer {t}"));
    let mut headers = vec![("X-YouTube-Client-Name", "7"), ("X-YouTube-Client-Version", TV_VERSION), ("Origin", ORIGIN)];
    if let Some(a) = &auth {
        headers.push(("Authorization", a));
    }
    post("player", body, TV_UA, &headers, Duration::from_secs(8))
}

/// Gives every format a usable `url`: solves the `n` parameter and, for formats that only
/// come as a `signatureCipher`, the signature. Formats whose challenge could not be solved
/// lose their URL and are skipped by `formats`.
fn unlock_stream_urls(resp: &mut Value, player: &crate::backend::jsc::Player) -> Result<(), String> {
    struct Entry {
        url: url::Url,
        n: Option<String>,
        sig: Option<(String, String)>,
    }
    fn entry(f: &Value) -> Option<Entry> {
        let (url, sig) = match f.get("url").and_then(Value::as_str).filter(|u| !u.is_empty()) {
            Some(u) => (u.to_string(), None),
            None => {
                let cipher = f.get("signatureCipher").and_then(Value::as_str)?;
                let q: std::collections::HashMap<String, String> =
                    url::form_urlencoded::parse(cipher.as_bytes()).map(|(k, v)| (k.into_owned(), v.into_owned())).collect();
                let url = q.get("url")?.clone();
                let s = q.get("s")?.clone();
                let sp = q.get("sp").cloned().unwrap_or_else(|| "signature".into());
                (url, Some((s, sp)))
            }
        };
        let url = url::Url::parse(&url).ok()?;
        let n = url.query_pairs().find(|(k, _)| k == "n").map(|(_, v)| v.into_owned()).filter(|v| !v.is_empty());
        Some(Entry { url, n, sig })
    }
    let lists = ["adaptiveFormats", "formats"];
    let mut entries: Vec<Vec<Option<Entry>>> = Vec::new();
    for list in lists {
        let fs = resp.pointer(&format!("/streamingData/{list}")).and_then(Value::as_array).cloned().unwrap_or_default();
        entries.push(fs.iter().map(entry).collect());
    }
    let n: Vec<String> = entries.iter().flatten().flatten().filter_map(|e| e.n.clone()).collect();
    let sig: Vec<String> = entries.iter().flatten().flatten().filter_map(|e| e.sig.as_ref().map(|s| s.0.clone())).collect();
    if n.is_empty() && sig.is_empty() {
        return Ok(());
    }
    let solved = crate::backend::jsc::solve(player, &n, &sig).map_err(|e| e.to_string())?;
    for (list, entries) in lists.iter().zip(entries) {
        let Some(fs) = resp.pointer_mut(&format!("/streamingData/{list}")).and_then(Value::as_array_mut) else { continue };
        for (f, entry) in fs.iter_mut().zip(entries) {
            let Some(mut entry) = entry else { continue };
            let n = entry.n.clone();
            let sig = entry.sig.clone();
            let n_ok = match n {
                Some(c) => match solved.n.get(&c) {
                    Some(v) => {
                        let pairs: Vec<(String, String)> = entry
                            .url
                            .query_pairs()
                            .map(|(k, val)| if k == "n" { (k.into_owned(), v.clone()) } else { (k.into_owned(), val.into_owned()) })
                            .collect();
                        entry.url.query_pairs_mut().clear().extend_pairs(pairs);
                        true
                    }
                    None => false,
                },
                None => true,
            };
            let sig_ok = match sig {
                Some((c, sp)) => match solved.sig.get(&c) {
                    Some(v) => {
                        entry.url.query_pairs_mut().append_pair(&sp, v);
                        true
                    }
                    None => false,
                },
                None => true,
            };
            if let Some(obj) = f.as_object_mut() {
                if n_ok && sig_ok {
                    obj.insert("url".into(), json!(entry.url.as_str()));
                } else {
                    obj.remove("url");
                }
            }
        }
    }
    Ok(())
}

fn live_stream_response(r: &Value) -> bool {
    let vd = &r["videoDetails"];
    vd["isLive"].as_bool() == Some(true)
        || vd["isPostLiveDvr"].as_bool() == Some(true)
        || r.pointer("/streamingData/adaptiveFormats")
            .and_then(Value::as_array)
            .is_some_and(|formats| {
                formats.iter().any(|f| {
                    f["url"].as_str().is_some_and(|u| u.contains("live=1") || u.contains("hang=1") || u.contains("noclen=1"))
                })
            })
}

fn playable(r: &Value) -> bool {
    r["playabilityStatus"]["status"].as_str() == Some("OK")
        && !live_stream_response(r)
        && r.pointer("/streamingData/adaptiveFormats").and_then(Value::as_array).is_some_and(|a| !a.is_empty())
}

/// A stale cached visitor is retried once. The app fetches chapters after
/// playback starts, so neither direct client waits for the watch-next response.
fn player_response(video_id: &str) -> Option<Value> {
    let visitor = visitor_data(None).unwrap_or_default();
    let mut player_res = player(video_id, &visitor).ok();
    // A live stream or a video with no adaptive tracks is answered fine; only a playability
    // failure (possibly a stale visitor) is worth asking again for. A network failure falls
    // straight through to yt-dlp rather than paying another timeout.
    let retry = player_res.as_ref().is_some_and(|r| r["playabilityStatus"]["status"].as_str() != Some("OK"));
    if retry && !visitor.is_empty() {
        if let Some(fresh) = visitor_data(Some(&visitor)) {
            player_res = player(video_id, &fresh).ok();
        }
    }
    player_res
}

#[derive(Clone, Debug)]
struct Fmt {
    itag: u64,
    url: String,
    mime: String,
    codecs: String,
    audio: bool,
    width: u32,
    height: u32,
    fps: f64,
    bitrate: u64,
    audio_default: bool,
    audio_original: bool,
    track_id: Option<String>,
    track_label: String,
}

fn num(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str()?.parse::<f64>().ok())
}

fn uint(v: &Value) -> u32 {
    num(v).unwrap_or(0.0).max(0.0) as u32
}

fn formats(resp: &Value) -> Vec<Fmt> {
    let Some(arr) = resp.pointer("/streamingData/adaptiveFormats").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for f in arr {
        let Some(url) = f["url"].as_str().filter(|u| !u.is_empty()) else { continue };
        let mime = f["mimeType"].as_str().unwrap_or("");
        let codecs = mime
            .split_once(';')
            .map(|(_, c)| c.trim().trim_start_matches("codecs=").trim_matches('"').to_string())
            .unwrap_or_default();
        let audio = mime.starts_with("audio");
        let track = &f["audioTrack"];
        let display = track["displayName"].as_str().unwrap_or("");
        let audio_default = track["audioIsDefault"].as_bool().unwrap_or(true);
        let audio_original = display.to_lowercase().contains("original") || audio_default;
        let track_id = track["id"].as_str().filter(|s| !s.is_empty()).map(str::to_string);
        out.push(Fmt {
            itag: f["itag"].as_u64().unwrap_or(0),
            url: url.to_string(),
            mime: mime.to_string(),
            codecs,
            audio,
            width: uint(&f["width"]),
            height: uint(&f["height"]),
            fps: num(&f["fps"]).unwrap_or(0.0),
            bitrate: uint(&f["bitrate"]) as u64,
            audio_default,
            audio_original,
            track_id,
            track_label: display.trim().to_string(),
        });
    }
    out
}

fn is_av1(f: &Fmt) -> bool {
    let c = f.codecs.to_ascii_lowercase();
    c.starts_with("av01") || c.contains("av1.")
}

fn audio_track_list(fmts: &[Fmt]) -> Vec<Value> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for f in fmts.iter().filter(|f| f.audio && f.track_id.is_some() && !f.url.is_empty()) {
        let id = f.track_id.as_deref().unwrap_or_default().to_string();
        if !seen.insert(id.clone()) {
            continue;
        }
        let label = if f.track_label.trim().is_empty() { id.clone() } else { f.track_label.trim().to_string() };
        out.push(json!({ "id": id, "label": label, "original": f.audio_original }));
    }
    // The original track first, then the dubs in the order YouTube listed them.
    out.sort_by_key(|v| !v["original"].as_bool().unwrap_or(false));
    out
}

fn pick<'a>(fmts: &'a [Fmt], c: Choice, audio_pick: Option<&str>) -> Option<(&'a Fmt, Option<&'a Fmt>)> {
    let audio_fmts: Vec<&Fmt> = fmts.iter().filter(|f| f.audio && !f.url.is_empty()).collect();
    let wanted: Vec<&Fmt> = match audio_pick {
        Some(id) => audio_fmts.iter().copied().filter(|f| f.track_id.as_deref() == Some(id)).collect(),
        None => Vec::new(),
    };
    let mut pool = if wanted.is_empty() { &audio_fmts } else { &wanted };
    let m4a: Vec<&Fmt> = if c.prefer_m4a {
        pool.iter().copied().filter(|f| f.mime.contains("mp4")).collect()
    } else {
        Vec::new()
    };
    if !m4a.is_empty() {
        pool = &m4a;
    }
    let audio = pool.iter().copied().max_by_key(|f| (f.audio_original, f.audio_default, f.bitrate));
    if c.audio_only {
        return audio.map(|a| (a, None));
    }
    let video = fmts
        .iter()
        .filter(|f| !f.audio && !f.url.is_empty() && f.width > 0 && f.height > 0)
        .filter(|f| c.max_height.is_none_or(|h| f.height <= h))
        .filter(|f| !(c.skip_av1 && is_av1(f)))
        .max_by(|a, b| {
            (Some(a.itag) != c.avoid_video)
                .cmp(&(Some(b.itag) != c.avoid_video))
                .then(a.height.cmp(&b.height))
                .then(a.fps.total_cmp(&b.fps))
                .then(a.bitrate.cmp(&b.bitrate))
        })?;
    audio.map(|a| (video, Some(a)))
}

fn format_json(f: &Fmt, headers: &Value) -> Value {
    let ext = if f.mime.contains("mp4") {
        if f.audio { "m4a" } else { "mp4" }
    } else if f.mime.contains("webm") {
        "webm"
    } else {
        ""
    };
    json!({
        "format_id": f.itag.to_string(),
        "url": f.url,
        "ext": ext,
        "protocol": "https",
        "mime_type": f.mime,
        "width": f.width,
        "height": f.height,
        "fps": f.fps,
        "tbr": f.bitrate as f64 / 1000.0,
        "vcodec": if f.audio { "none" } else { f.codecs.as_str() },
        "acodec": if f.audio { f.codecs.as_str() } else { "none" },
        "http_headers": headers,
    })
}

fn text_of(v: &Value) -> Option<String> {
    if let Some(s) = v.as_str() {
        return (!s.is_empty()).then(|| s.to_string());
    }
    if let Some(s) = v.get("simpleText").and_then(Value::as_str) {
        return (!s.is_empty()).then(|| s.to_string());
    }
    let runs = v.get("runs")?.as_array()?;
    let s: String = runs.iter().filter_map(|r| r["text"].as_str()).collect();
    (!s.is_empty()).then_some(s)
}

fn parse_clock(text: &str) -> Option<f64> {
    let mut total = 0.0;
    let mut parts = 0;
    for part in text.trim().split(':') {
        let n: f64 = part.trim().parse().ok()?;
        total = total * 60.0 + n;
        parts += 1;
    }
    (parts > 0 && total.is_finite()).then_some(total)
}

fn chapter_item(v: &Value) -> Option<(f64, String)> {
    let r = v.get("chapterRenderer").or_else(|| v.get("macroMarkersListItemRenderer")).unwrap_or(v);
    let secs = ["timeRangeStartMillis", "startTimeMs", "timeRangeStartMs"]
        .iter()
        .find_map(|k| num(&r[*k]))
        .map(|ms| ms / 1000.0)
        .or_else(|| text_of(&r["timeDescription"]).and_then(|t| parse_clock(&t)))?;
    let title = text_of(&r["title"])?;
    (secs.is_finite() && secs >= 0.0 && !title.trim().is_empty()).then_some((secs, title))
}

fn collect_chapters(node: &Value, out: &mut Vec<(f64, String)>) {
    match node {
        Value::Object(map) => {
            if let Some(arr) = map.get("chapters").and_then(Value::as_array) {
                for item in arr {
                    if let Some(c) = chapter_item(item) {
                        out.push(c);
                    }
                }
            }
            for (k, v) in map {
                if k == "chapters" {
                    continue;
                }
                if k == "chapterRenderer" || k == "macroMarkersListItemRenderer" {
                    if let Some(c) = chapter_item(v) {
                        out.push(c);
                    }
                }
                collect_chapters(v, out);
            }
        }
        Value::Array(a) => a.iter().for_each(|v| collect_chapters(v, out)),
        _ => {}
    }
}

pub(crate) fn fetch_chapters(id: &str, duration: f64) -> Result<Vec<Value>, String> {
    next_page(id).map(|response| chapters(Some(&response), duration))
}

fn chapters(next: Option<&Value>, duration: f64) -> Vec<Value> {
    let mut list = Vec::new();
    if let Some(n) = next {
        collect_chapters(n, &mut list);
    }
    list.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    list.dedup_by(|a, b| (a.0 - b.0).abs() < 0.01 && a.1 == b.1);
    let mut out = Vec::new();
    for (i, (start, title)) in list.iter().enumerate() {
        if !start.is_finite() || *start < 0.0 || (duration > 0.0 && *start > duration + 1.0) {
            continue;
        }
        let end = list
            .iter()
            .skip(i + 1)
            .find(|(s, _)| *s > *start + 0.001)
            .map(|(s, _)| *s)
            .unwrap_or(duration)
            .min(duration);
        out.push(json!({ "start_time": start, "end_time": end, "title": title }));
    }
    out
}

/// Storyboard formats in yt-dlp's shape, which `backend::storyboard` reads from the kept answer.
fn storyboards(resp: &Value, duration: f64) -> Vec<Value> {
    let spec = resp.pointer("/storyboards/playerStoryboardSpecRenderer/spec").and_then(Value::as_str).unwrap_or("");
    let mut rev: Vec<&str> = spec.split('|').rev().collect();
    let Some(base) = rev.pop().filter(|b| !b.is_empty()) else { return Vec::new() };
    let total = rev.len();
    let mut out = Vec::new();
    for (i, args) in rev.iter().enumerate() {
        let a: Vec<&str> = args.split('#').collect();
        if a.len() != 8 {
            continue;
        }
        let (Some(width), Some(height), Some(frames), Some(cols), Some(rows)) = (
            a[0].parse::<u32>().ok(),
            a[1].parse::<u32>().ok(),
            a[2].parse::<u64>().ok(),
            a[3].parse::<u64>().ok(),
            a[4].parse::<u64>().ok(),
        ) else {
            continue;
        };
        if width == 0 || height == 0 || frames == 0 || cols == 0 || rows == 0 || duration <= 0.0 {
            continue;
        }
        let level = total - 1 - i;
        let name = a[6];
        let sigh = a[7];
        let url = format!("{}&sigh={}", base.replace("$L", &level.to_string()).replace("$N", name), sigh);
        let per_sheet = (cols * rows) as f64;
        let fragment_count = frames as f64 / per_sheet;
        let fragment_duration = duration / fragment_count;
        if fragment_duration <= 0.0 {
            continue;
        }
        let fragments: Vec<Value> = (0..fragment_count.ceil() as usize)
            .map(|j| {
                json!({
                    "url": url.replace("$M", &j.to_string()),
                    "duration": (duration - j as f64 * fragment_duration).min(fragment_duration),
                })
            })
            .collect();
        out.push(json!({
            "format_id": format!("sb{i}"),
            "format_note": "storyboard",
            "ext": "mhtml",
            "protocol": "mhtml",
            "acodec": "none",
            "vcodec": "none",
            "url": url,
            "width": width,
            "height": height,
            "fps": frames as f64 / duration,
            "rows": rows,
            "columns": cols,
            "fragments": fragments,
        }));
    }
    out
}

fn build(video_id: &str, resp: &Value, c: Choice, ua: &str, audio_pick: Option<&str>) -> Option<Vec<u8>> {
    build_mode(video_id, resp, c, ua, audio_pick, false)
}

fn build_mode(video_id: &str, resp: &Value, c: Choice, ua: &str, audio_pick: Option<&str>, live_ok: bool) -> Option<Vec<u8>> {
    if !live_ok && !playable(resp) {
        return None;
    }
    let details = &resp["videoDetails"];
    let duration = num(&details["lengthSeconds"])?;
    if !(duration > 0.0) {
        return None;
    }
    let mut fmts = formats(resp);
    if live_ok {
        // Direct live/DVR fallback: avoid the 1080p60 ~5 Mbps variant when a lighter stream exists.
        const LIVE_FALLBACK_CAP: u64 = 2_500_000;
        if fmts.iter().any(|f| !f.audio && f.bitrate > 0 && f.bitrate <= LIVE_FALLBACK_CAP) {
            fmts.retain(|f| f.audio || (f.bitrate > 0 && f.bitrate <= LIVE_FALLBACK_CAP));
        }
    }
    let (video, audio) = pick(&fmts, c, audio_pick)?;
    let headers = json!({ "User-Agent": ua, "Origin": ORIGIN, "Referer": format!("{ORIGIN}/") });
    let title = details["title"]
        .as_str()
        .filter(|t| !t.is_empty() && *t != video_id)
        .unwrap_or(video_id);
    let post_live_dvr = details["isPostLiveDvr"].as_bool() == Some(true);
    let live_status = if !live_ok {
        "not_live"
    } else if post_live_dvr {
        "was_live"
    } else {
        "is_live"
    };
    let is_live = live_ok && !post_live_dvr;
    let mut out = json!({
        "id": video_id,
        "title": title,
        "channel": details["author"].as_str().unwrap_or(""),
        "channel_url": details["channelId"].as_str().map(|id| format!("{ORIGIN}/channel/{id}")),
        "view_count": details["viewCount"].as_str().and_then(|n| n.parse::<u64>().ok()),
        "duration": duration,
        "live_status": live_status,
        "is_live": is_live,
        "http_headers": headers,
        "formats": storyboards(resp, duration),
        "gputube_deferred_chapters": true,
        "webpage_url": format!("{ORIGIN}/watch?v={video_id}"),
    });
    let tracks = audio_track_list(&fmts);
    if !tracks.is_empty() {
        out["gputube_audio_tracks"] = Value::Array(tracks);
    }
    let selected_audio = if c.audio_only { video.track_id.clone() } else { audio.and_then(|a| a.track_id.clone()) };
    if let Some(id) = selected_audio {
        out["gputube_audio_track"] = json!(id);
    }
    if c.audio_only {
        let fmt = format_json(video, &headers);
        out["url"] = fmt["url"].clone();
        out["ext"] = fmt["ext"].clone();
        out["format_id"] = fmt["format_id"].clone();
        out["vcodec"] = json!("none");
        out["acodec"] = fmt["acodec"].clone();
    } else {
        let vfmt = format_json(video, &headers);
        let mut requested = vec![vfmt];
        if let Some(a) = audio {
            requested.push(format_json(a, &headers));
        }
        out["url"] = requested[0]["url"].clone();
        out["ext"] = requested[0]["ext"].clone();
        let id = match audio {
            Some(a) => format!("{}+{}", video.itag, a.itag),
            None => video.itag.to_string(),
        };
        out["format_id"] = json!(id);
        out["requested_formats"] = Value::Array(requested);
    }
    serde_json::to_vec(&out).ok()
}

pub(crate) enum Lookup {
    Answer(Vec<u8>),
    Live(Option<Vec<u8>>),
    Unavailable,
}

/// Resolve `video_id` directly through InnerTube for `format_selector` (one of the selectors
/// `backend::mpv::format_at` produces). Live streams are reported separately so the yt-dlp shim
/// can use its adaptive HLS retry instead of a fixed direct live stream.
pub(crate) fn lookup(video_id: &str, format_selector: &str) -> Lookup {
    let Some(c) = choice(format_selector) else { return Lookup::Unavailable };
    let audio_pick = audio_track_choice(video_id);
    let audio_pick = audio_pick.as_deref();
    if let Some(player_res) = player_response(video_id) {
        if live_stream_response(&player_res) {
            let fallback = build_mode(video_id, &player_res, c, VISION_UA, audio_pick, true);
            return Lookup::Live(fallback);
        }
        if let Some(out) = build(video_id, &player_res, c, VISION_UA, audio_pick) {
            return Lookup::Answer(out);
        }
    }
    // The TV client's URLs carry n/signature challenges which `backend::jsc` solves with
    // the built-in QuickJS engine when no Deno/Node is installed. Signed in, the TV client
    // also plays account-only videos; anonymous, it is a challenge-solving fallback.
    let Some(player) = crate::backend::jsc::player().ok() else { return Lookup::Unavailable };
    let token = crate::backend::oauth::access_token();
    let Some(mut tv) = tv_player(video_id, token.as_deref(), player.sts).ok() else { return Lookup::Unavailable };
    if live_stream_response(&tv) {
        if unlock_stream_urls(&mut tv, &player).is_err() {
            return Lookup::Live(None);
        }
        return Lookup::Live(build_mode(video_id, &tv, c, TV_UA, audio_pick, true));
    }
    if !playable(&tv) {
        return Lookup::Unavailable;
    }
    if unlock_stream_urls(&mut tv, &player).is_err() {
        return Lookup::Unavailable;
    }
    match build(video_id, &tv, c, TV_UA, audio_pick) {
        Some(out) => Lookup::Answer(out),
        None => Lookup::Unavailable,
    }
}

pub(crate) fn resolve(video_id: &str, format_selector: &str) -> Option<Vec<u8>> {
    match lookup(video_id, format_selector) {
        Lookup::Answer(out) => Some(out),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn visitor_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("gputube-visitor-{}-{name}-{}", std::process::id(), now_secs())).join("visitor.json")
    }

    #[test]
    fn rejected_media_refreshes_the_shared_visitor_but_preserves_newer_sessions() {
        let path = visitor_path("media");
        let answer = path.with_file_name("answer.json");
        let cache = VisitorCache::default();
        cache.get(&path, None, || Some("old".into())).unwrap();
        std::fs::write(&answer, b"{}").unwrap();
        assert!(invalidate_visitor(&path, &answer).is_none());
        let direct = json!({"gputube_deferred_chapters":true,"http_headers":{"User-Agent":VISION_UA}});
        std::fs::write(&answer, direct.to_string()).unwrap();
        // A parallel fork can briefly inherit the previous lock descriptor.
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while invalidate_visitor(&path, &answer).is_none() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(cache.get(&path, None, || Some("fresh".into())).as_deref(), Some("fresh"));
        std::fs::File::options().write(true).open(&answer).unwrap().set_modified(UNIX_EPOCH).unwrap();
        assert!(invalidate_visitor(&path, &answer).is_none());
        assert_eq!(read_cached_visitor(&path).unwrap().0, "fresh");
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn rejected_visitor_refreshes_once_across_workers() {
        let path = visitor_path("workers");
        let cache = VisitorCache::default();
        assert_eq!(cache.get(&path, None, || Some("old".into())).as_deref(), Some("old"));
        let fetches = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    let value = cache.get(&path, Some("old"), || {
                        fetches.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        Some("fresh".into())
                    });
                    assert_eq!(value.as_deref(), Some("fresh"));
                });
            }
        });
        assert_eq!(fetches.into_inner(), 1);
        assert_eq!(read_cached_visitor(&path).unwrap().0, "fresh");
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn rejected_visitor_respects_new_disk_value_and_failed_refresh() {
        let path = visitor_path("disk");
        let cache = VisitorCache::default();
        save_visitor(&path, "old", now_secs());
        assert_eq!(cache.get(&path, None, || unreachable!()).as_deref(), Some("old"));
        save_visitor(&path, "other", now_secs());
        assert_eq!(cache.get(&path, Some("old"), || unreachable!()).as_deref(), Some("other"));
        assert_eq!(cache.get(&path, Some("other"), || None), None);
        assert!(!path.exists());
        assert_eq!(cache.get(&path, None, || Some("new".into())).as_deref(), Some("new"));
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn format_choices_are_recognized() {
        let retry = choice("bestvideo[height<=?720]+bestaudio[ext=m4a]/best").unwrap();
        assert!(retry.prefer_m4a && !retry.audio_only);
        assert_eq!(retry.max_height, Some(720));
        assert_eq!(choice("bestaudio/best"), Some(Choice { audio_only: true, max_height: None, skip_av1: false, avoid_video: None, prefer_m4a: false }));
        assert_eq!(
            choice("bestaudio[ext=m4a]/bestaudio"),
            Some(Choice { audio_only: true, max_height: None, skip_av1: false, avoid_video: None, prefer_m4a: true })
        );
        assert_eq!(
            choice("bestvideo[height<=?720][vcodec!^=av01]+bestaudio/bestvideo[height<=?720]+bestaudio"),
            Some(Choice { audio_only: false, max_height: Some(720), skip_av1: true, avoid_video: None, prefer_m4a: false })
        );
        assert_eq!(choice("best"), Some(Choice { audio_only: false, max_height: None, skip_av1: false, avoid_video: None, prefer_m4a: false }));
        assert_eq!(choice("bv+ba"), None);
    }

    #[test]
    fn picks_quality_and_audio_with_codec_preference() {
        let make = |itag: u64, audio: bool, h: u32, w: u32, codec: &str, bitrate: u64, default: bool| Fmt {
            itag,
            url: format!("https://example/{itag}"),
            mime: if audio { "audio/webm; codecs=\"opus\"" } else { "video/mp4; codecs=\"x\"" }.into(),
            codecs: codec.to_string(),
            audio,
            width: w,
            height: h,
            fps: 30.0,
            bitrate,
            audio_default: default,
            audio_original: default,
            track_id: None,
            track_label: String::new(),
        };
        let fmts = vec![
            make(1, false, 1080, 1920, "av01.0.08M.08", 2000, true),
            make(2, false, 1080, 1920, "vp9", 1500, true),
            make(3, false, 720, 1280, "vp9", 900, true),
            make(4, true, 0, 0, "opus", 160, true),
            make(5, true, 0, 0, "opus", 64, false),
        ];
        let c = Choice { audio_only: false, max_height: Some(1080), skip_av1: true, avoid_video: None, prefer_m4a: false };
        let (v, a) = pick(&fmts, c, None).unwrap();
        assert_eq!(v.itag, 2);
        let retry = choice("bestvideo[format_id!=\"2\"][height<=?1080][vcodec!^=av01]+bestaudio").unwrap();
        assert_eq!(pick(&fmts, retry, None).unwrap().0.itag, 3);
        assert_eq!(pick(&[fmts[1].clone(), fmts[3].clone()], retry, None).unwrap().0.itag, 2);
        assert_eq!(a.unwrap().itag, 4);
        let (v, _) = pick(&fmts, Choice { max_height: Some(720), ..c }, None).unwrap();
        assert_eq!(v.itag, 3);
        let (a, _) = pick(&fmts, Choice { audio_only: true, ..c }, None).unwrap();
        assert_eq!(a.itag, 4);
    }

    #[test]
    fn audio_tracks_are_listed_and_selectable() {
        let make = |itag: u64, h: u32, track: Option<(&str, &str, bool)>| Fmt {
            itag,
            url: format!("https://example/{itag}"),
            mime: if h == 0 { "audio/webm; codecs=\"opus\"" } else { "video/mp4; codecs=\"vp9\"" }.into(),
            codecs: "opus".into(),
            audio: h == 0,
            width: if h == 0 { 0 } else { 1920 },
            height: h,
            fps: 30.0,
            bitrate: 1000,
            audio_default: track.map_or(true, |(_, _, orig)| orig),
            audio_original: track.map_or(true, |(_, _, orig)| orig),
            track_id: track.map(|(id, _, _)| id.to_string()),
            track_label: track.map(|(_, label, _)| label.to_string()).unwrap_or_default(),
        };
        let fmts = vec![
            make(1, 1080, None),
            make(2, 0, Some(("en.1", "English", false))),
            make(3, 0, Some(("ru.4", "Russian original", true))),
        ];
        let c = Choice { audio_only: false, max_height: Some(1080), skip_av1: false, avoid_video: None, prefer_m4a: false };
        let tracks = audio_track_list(&fmts);
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0]["label"], "Russian original");
        let (_, a) = pick(&fmts, c, None).unwrap();
        assert_eq!(a.unwrap().itag, 3);
        let (_, a) = pick(&fmts, c, Some("en.1")).unwrap();
        assert_eq!(a.unwrap().itag, 2);
    }

    #[test]
    fn storyboards_follow_yt_dlp_layout() {
        let resp = json!({
            "storyboards": { "playerStoryboardSpecRenderer": {
                "spec": "https://i.ytimg.com/sb/x/storyboard3_L$L/$N.jpg?sqp=x|48#27#100#10#10#0#default#rs$sig0|80#45#108#10#10#2000#M$M#rs$sig1|160#90#108#5#5#2000#M$M#rs$sig2"
            } }
        });
        let list = storyboards(&resp, 213.0);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0]["width"], 160);
        assert_eq!(list[0]["rows"], 5);
        assert_eq!(list[0]["columns"], 5);
        assert!(list[0]["fragments"].as_array().unwrap().len() >= 1);
        assert!(list[0]["url"].as_str().unwrap().contains("storyboard3_L2"));
        assert!(list[2]["url"].as_str().unwrap().contains("storyboard3_L0"));
    }

    #[test]
    fn live_and_live_dvr_responses_fall_back_to_ytdlp() {
        let mut resp = json!({
            "playabilityStatus": { "status": "OK" },
            "videoDetails": { "isLiveContent": true, "isLowLatencyLiveStream": true, "isPostLiveDvr": true, "lengthSeconds": "22823" },
            "streamingData": { "adaptiveFormats": [
                { "itag": 299, "url": "https://example.test/videoplayback?live=1&hang=1&noclen=1" }
            ] }
        });
        assert!(!playable(&resp));
        resp["videoDetails"]["isLowLatencyLiveStream"] = json!(false);
        resp["videoDetails"]["isPostLiveDvr"] = json!(false);
        assert!(!playable(&resp));
        resp["streamingData"]["adaptiveFormats"][0]["url"] = json!("https://example.test/videoplayback?id=normal");
        assert!(playable(&resp));
        // A finished live replay keeps isLowLatencyLiveStream but is ordinary VOD.
        let replay = json!({
            "playabilityStatus": { "status": "OK" },
            "videoDetails": { "isLiveContent": true, "isLowLatencyLiveStream": true, "lengthSeconds": "22823" },
            "streamingData": { "adaptiveFormats": [
                { "itag": 299, "url": "https://example.test/videoplayback?id=normal" }
            ] }
        });
        assert!(playable(&replay));
    }

    #[test]
    fn direct_live_fallback_caps_the_high_bitrate_variant() {
        let resp = json!({
            "playabilityStatus": { "status": "OK" },
            "videoDetails": {
                "title": "Live", "author": "Channel", "channelId": "UCx", "lengthSeconds": "120",
                "isLiveContent": true, "isPostLiveDvr": true
            },
            "streamingData": { "adaptiveFormats": [
                { "itag": 299, "mimeType": "video/mp4; codecs=\"avc1\"", "width": 1920, "height": 1080, "fps": 60, "bitrate": 5144200, "url": "https://example/299?live=1" },
                { "itag": 399, "mimeType": "video/mp4; codecs=\"avc1\"", "width": 1920, "height": 1080, "fps": 30, "bitrate": 2056000, "url": "https://example/399?live=1" },
                { "itag": 140, "mimeType": "audio/mp4; codecs=\"mp4a\"", "bitrate": 144000, "url": "https://example/140?live=1" }
            ] }
        });
        let c = Choice { audio_only: false, max_height: Some(1080), skip_av1: false, avoid_video: None, prefer_m4a: false };
        let out = build_mode("DF5NvZXFlQM", &resp, c, VISION_UA, None, true).unwrap();
        let v: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(v["format_id"], "399+140");
        assert_eq!(v["live_status"], "was_live");
        assert_eq!(v["is_live"], false);
        let mut active = resp.clone();
        active["videoDetails"]["isPostLiveDvr"] = json!(false);
        let out = build_mode("DF5NvZXFlQM", &active, c, VISION_UA, None, true).unwrap();
        let v: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(v["live_status"], "is_live");
        assert_eq!(v["is_live"], true);
    }

    #[test]
    fn direct_answer_keeps_string_metadata_for_mpv() {
        let resp = json!({
            "playabilityStatus": { "status": "OK" },
            "videoDetails": { "channelId": "UCx", "lengthSeconds": "120" },
            "streamingData": { "adaptiveFormats": [
                { "itag": 137, "mimeType": "video/mp4; codecs=\"avc1\"", "width": 1920, "height": 1080, "fps": 30, "bitrate": 2500000, "url": "https://example/137" },
                { "itag": 140, "mimeType": "audio/mp4; codecs=\"mp4a\"", "bitrate": 144000, "url": "https://example/140" }
            ] }
        });
        let c = Choice { audio_only: false, max_height: Some(1080), skip_av1: false, avoid_video: None, prefer_m4a: false };
        let out = build_mode("VJXtfQFdKCs", &resp, c, VISION_UA, None, false).unwrap();
        let v: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(v["title"], "VJXtfQFdKCs");
        assert_eq!(v["channel"], "");
    }

    #[test]
    fn tv_challenges_are_rewritten_in_place() {
        crate::backend::jsc::remember_solution("testplayer", false, "nchallenge", "nsolved");
        crate::backend::jsc::remember_solution("testplayer", true, "sigchallenge", "sigsolved");
        let player = crate::backend::jsc::Player { id: "testplayer".into(), js: String::new(), sts: None };
        let mut resp = json!({
            "streamingData": { "adaptiveFormats": [
                { "itag": 1, "url": "https://example.test/v?n=nchallenge&keep=1" },
                { "itag": 2, "signatureCipher": "url=https%3A%2F%2Fexample.test%2Fa%3Fz%3D2%26n%3Dnchallenge&s=sigchallenge&sp=signature" }
            ]}
        });
        unlock_stream_urls(&mut resp, &player).unwrap();
        let a = resp.pointer("/streamingData/adaptiveFormats/0/url").and_then(Value::as_str).unwrap();
        assert!(a.contains("n=nsolved") && a.contains("keep=1"), "{a}");
        let b = resp.pointer("/streamingData/adaptiveFormats/1/url").and_then(Value::as_str).unwrap();
        assert!(b.contains("n=nsolved") && b.contains("signature=sigsolved") && b.contains("z=2"), "{b}");
    }

    #[test]
    fn chapters_are_sorted_and_end_where_the_next_begins() {
        let next: Value = serde_json::from_str(
            r#"{
                "playerOverlays": { "playerOverlayRenderer": { "decoratedPlayerBarRenderer": {
                    "decoratedPlayerBarRenderer": { "playerBar": { "chapteredPlayerBarRenderer": { "chapters": [
                        { "chapterRenderer": { "timeRangeStartMillis": 30000, "title": { "simpleText": "Two" } } },
                        { "chapterRenderer": { "timeRangeStartMillis": 0, "title": { "simpleText": "One" } } },
                        { "chapterRenderer": { "timeRangeStartMillis": 90000, "title": { "simpleText": "Three" } } }
                    ] } } }
                } } }
            }"#,
        )
        .unwrap();
        let list = chapters(Some(&next), 120.0);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0]["title"], "One");
        assert_eq!(list[0]["start_time"], 0.0);
        assert_eq!(list[0]["end_time"], 30.0);
        assert_eq!(list[2]["end_time"], 120.0);
    }
}
