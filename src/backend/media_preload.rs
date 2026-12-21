//! Optional, bounded read-ahead for the next direct VOD. The resolver shim can
//! use a staged prefix only if the entire signed URL matches. Serve the prefix
//! locally and send all subsequent range requests back to the original CDN.
use super::{http, prefetch, proxy, yt};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::sync::{Arc, LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tiny_http::{Header, Request, Response, Server};

pub(super) const PORT_ENV: &str = "GPUTUBE_PREFIX_PORT";
const LIMIT: usize = 1 << 20;
const LIFETIME: Duration = Duration::from_secs(60);
static ENABLED: LazyLock<bool> =
    LazyLock::new(|| std::env::var("GPUTUBE_MEDIA_PRELOAD").as_deref() == Ok("1"));
static PORT: OnceLock<Option<u16>> = OnceLock::new();
static CACHE: Mutex<Cache> = Mutex::new(Cache::new());

pub fn enabled() -> bool {
    *ENABLED
}

struct Prefix {
    path: String,
    url: String,
    bytes: Arc<[u8]>,
    size: u64,
    mime: String,
}

struct Cache {
    generation: u64,
    next: Option<(String, String, Instant)>,
    staged: Vec<Prefix>,
    active: Vec<Prefix>,
    busy: bool,
}

impl Cache {
    const fn new() -> Self {
        Self {
            generation: 0,
            next: None,
            staged: Vec::new(),
            active: Vec::new(),
            busy: false,
        }
    }
    fn cancel(&mut self) {
        self.generation += 1;
        self.next = None;
        self.staged.clear();
    }
    fn promote(&mut self, id: &str) {
        self.active.clear();
        if self
            .next
            .as_ref()
            .is_some_and(|(video, _, at)| video == id && at.elapsed() < LIFETIME)
        {
            self.active = std::mem::take(&mut self.staged);
        }
        self.cancel();
    }
}

fn key(url: &str) -> String {
    format!("/{:x}", Sha256::digest(url.as_bytes()))
}

pub fn environment() -> Option<(&'static str, String)> {
    if !enabled() {
        return None;
    }
    port().map(|port| (PORT_ENV, port.to_string()))
}

fn port() -> Option<u16> {
    *PORT.get_or_init(|| {
        let server = Server::http("127.0.0.1:0").ok()?;
        let port = server.server_addr().to_ip()?.port();
        std::thread::spawn(move || {
            for request in server.incoming_requests() {
                let _ = respond(request);
            }
        });
        Some(port)
    })
}

fn header(key: &str, val: &str) -> Header {
    Header::from_bytes(key, val).expect("ASCII header")
}

fn respond(req: Request) -> std::io::Result<()> {
    let mut cache = CACHE.lock().unwrap();
    let Some(prefix) = cache.active.iter_mut().find(|p| p.path == req.url()) else {
        drop(cache);
        return req.respond(Response::empty(404));
    };
    if req.method() == &tiny_http::Method::Head {
        drop(cache);
        return req.respond(Response::empty(200));
    }
    if req.method() != &tiny_http::Method::Get {
        drop(cache);
        return req.respond(Response::empty(405));
    }
    let range = req
        .headers()
        .iter()
        .find(|h| h.field.equiv("Range"))
        .map(|h| h.value.as_str());
    if let Some((a, b)) = range.and_then(|r| prefix_range(r, prefix.bytes.len(), prefix.size)) {
        let data = prefix.bytes.clone();
        let size = prefix.size;
        let mime = prefix.mime.clone();
        drop(cache);
        let response = Response::new(
            tiny_http::StatusCode(206),
            vec![
                header("Content-Type", &mime),
                header("Accept-Ranges", "bytes"),
                header("Content-Range", &format!("bytes {a}-{b}/{size}")),
                header("Cache-Control", "no-store"),
            ],
            &data[a..=b],
            Some(b - a + 1),
            None,
        )
        .with_chunked_threshold(usize::MAX);
        if yt::timing_on() {
            eprintln!("gputube: media preload hit {} bytes", b - a + 1);
        }
        req.respond(response)
    } else {
        let url = prefix.url.clone();
        drop(cache);
        req.respond(
            Response::empty(307)
                .with_header(header("Location", &url))
                .with_header(header("Cache-Control", "no-store")),
        )
    }
}

fn prefix_range(range: &str, available: usize, size: u64) -> Option<(usize, usize)> {
    let (a, b) = range.strip_prefix("bytes=")?.split_once('-')?;
    let start = a.parse::<usize>().ok()?;
    let end = b.parse::<u64>().ok()?.min(size.checked_sub(1)?);
    let end = usize::try_from(end).ok()?.min(available.checked_sub(1)?);
    (start <= end).then_some((start, end))
}

pub fn cancel() {
    if enabled() {
        CACHE.lock().unwrap().cancel();
    }
}

pub fn promote(id: &str) {
    if enabled() {
        CACHE.lock().unwrap().promote(id);
    }
}

/// Called only in the short-lived mpv resolver. A miss leaves the URL unchanged.
pub fn rewrite(json: Vec<u8>) -> Vec<u8> {
    let Some(port) = std::env::var(PORT_ENV)
        .ok()
        .and_then(|s| s.parse::<u16>().ok())
    else {
        return json;
    };
    rewrite_at(json, port)
}

fn rewrite_at(json: Vec<u8>, port: u16) -> Vec<u8> {
    let Ok(mut doc) = serde_json::from_slice::<Value>(&json) else {
        return json;
    };
    let Some(formats) = doc["requested_formats"].as_array() else {
        return json;
    };
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout(Duration::from_millis(50))
        .build();
    let mut replacements = Vec::new();
    for fmt in formats.iter().take(2) {
        if let Some(original) = fmt["url"].as_str() {
            let local = format!("http://127.0.0.1:{port}{}", key(original));
            if agent.head(&local).call().is_ok_and(|r| r.status() == 200) {
                replacements.push((original.to_owned(), local));
            }
        }
    }
    if replacements.is_empty() {
        return json;
    }
    for (original, local) in replacements {
        if doc["url"] == original {
            doc["url"] = Value::String(local.clone());
        }
        for fmt in doc["requested_formats"].as_array_mut().unwrap() {
            if fmt["url"] == original {
                fmt["url"] = Value::String(local.clone());
            }
        }
    }
    serde_json::to_vec(&doc).unwrap_or(json)
}

fn fetch(url: &str, headers: &Value) -> Option<Prefix> {
    let parsed = url::Url::parse(url).ok()?;
    if parsed.scheme() != "https"
        || !parsed.host_str()?.ends_with(".googlevideo.com")
        || parsed.port().is_some()
        || !url.is_ascii()
        || url.bytes().any(|b| b.is_ascii_control())
    {
        return None;
    }
    let mut req = http::agent()
        .get(url)
        .timeout(Duration::from_secs(4))
        .set("Range", "bytes=0-1048575");
    for name in ["User-Agent", "Origin", "Referer"] {
        if let Some(value) = headers[name].as_str() {
            req = req.set(name, value);
        }
    }
    let response = req.call().ok()?;
    if response.status() != 206 {
        return None;
    }
    let (end, total) = response
        .header("Content-Range")?
        .strip_prefix("bytes 0-")?
        .split_once('/')?;
    let size = total.parse::<u64>().ok()?;
    let count = end.parse::<usize>().ok()?.checked_add(1)?;
    if count != usize::try_from(size.min(LIMIT as u64)).ok()? {
        return None;
    }
    let mime = response
        .header("Content-Type")?
        .split(';')
        .next()?
        .to_owned();
    if !matches!(
        mime.as_str(),
        "video/mp4" | "video/webm" | "audio/webm" | "audio/mp4"
    ) {
        return None;
    }
    let mut bytes = Vec::with_capacity(count);
    response
        .into_reader()
        .take(count as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() != count {
        return None;
    }
    Some(Prefix {
        path: key(url),
        url: url.into(),
        size,
        mime,
        bytes: bytes.into(),
    })
}

pub fn schedule(id: String, format: String) {
    if !enabled() || !proxy::is_direct() || !matches!(PORT.get(), Some(Some(_))) {
        return;
    }
    let mut cache = CACHE.lock().unwrap();
    if let Some((video, choice, at)) = &cache.next
        && *video == id
        && *choice == format
    {
        if at.elapsed() >= LIFETIME {
            cache.staged.clear();
        }
        return;
    }
    cache.cancel();
    if cache.busy {
        return;
    }
    // An active redirect must stay valid for seeks. Its prefix is no longer speculative.
    for prefix in &mut cache.active {
        prefix.bytes = Arc::from([]);
    }
    cache.next = Some((id.clone(), format.clone(), Instant::now()));
    cache.busy = true;
    let generation = cache.generation;
    drop(cache);
    std::thread::spawn(move || {
        let answer = prefetch::fresh_answer(&id, &format)
            .and_then(|data| serde_json::from_slice::<Value>(&data).ok());
        if let Some(doc) = &answer
            && doc["live_status"] == "not_live"
            && let Some(formats) = doc["requested_formats"].as_array()
        {
            for format in formats.iter().take(2) {
                if CACHE.lock().unwrap().generation != generation || !proxy::is_direct() {
                    break;
                }
                let Some(url) = format["url"].as_str() else {
                    continue;
                };
                if let Some(prefix) = fetch(url, &doc["http_headers"]) {
                    let mut cache = CACHE.lock().unwrap();
                    if cache.generation != generation {
                        break;
                    }
                    cache.staged.push(prefix);
                }
            }
        }
        let mut cache = CACHE.lock().unwrap();
        cache.busy = false;
        if cache.generation == generation && answer.is_none() {
            cache.cancel();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clip_ranges_to_the_cached_prefix() {
        assert_eq!(prefix_range("bytes=0-9", 10, 50), Some((0, 9)));
        assert_eq!(prefix_range("bytes=3-20", 10, 50), Some((3, 9)));
        assert_eq!(prefix_range("bytes=3-9", 5, 5), Some((3, 4)));
        for r in [
            "bytes=0-",
            "bytes=10-11",
            "bytes=5-3",
            "bytes=-9",
            "bytes=0-2,4-5",
        ] {
            assert_eq!(prefix_range(r, 10, 50), None);
        }
    }

    fn fake(url: &str, data: &[u8]) -> Prefix {
        Prefix {
            url: url.into(),
            path: key(url),
            bytes: data[..data.len().min(LIMIT)].into(),
            size: data.len() as u64,
            mime: "video/mp4".into(),
        }
    }

    #[test]
    fn promotion_requires_matching_fresh_generation() {
        for (next, age, expected) in [("a", 0, 1), ("b", 0, 0), ("a", 61, 0)] {
            let mut c = Cache::new();
            c.next = Some((
                "a".into(),
                "format".into(),
                Instant::now() - Duration::from_secs(age),
            ));
            c.staged.push(fake("link", b"data"));
            c.promote(next);
            assert_eq!(c.active.len(), expected);
            assert!(c.staged.is_empty() && c.next.is_none());
            assert_eq!(c.generation, 1);
        }
    }

    #[test]
    #[ignore = "requires ffmpeg, mpv and local sockets"]
    fn real_mpv_uses_prefix_and_continues_at_origin() {
        use std::process::Command;
        let output = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=480x270:rate=24",
                "-t",
                "10",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-movflags",
                "empty_moov+frag_keyframe",
                "-g",
                "24",
                "-f",
                "mp4",
                "pipe:1",
            ])
            .output()
            .unwrap();
        assert!(output.status.success());
        let data = output.stdout;
        assert!(data.len() > LIMIT);
        let origin = Server::http("127.0.0.1:0").unwrap();
        let url = format!("http://{}/fixture", origin.server_addr());
        let mut cache = CACHE.lock().unwrap();
        cache.active.push(fake(&url, &data));
        drop(cache);
        let doc =
            serde_json::json!({"url":url,"requested_formats":[{"url":url},{"url":"no-match"}]});
        let answer: Value =
            serde_json::from_slice(&rewrite_at(doc.to_string().into_bytes(), port().unwrap()))
                .unwrap();
        assert_eq!(answer["requested_formats"][1]["url"], "no-match");
        assert_ne!(answer["url"], url);
        let worker = std::thread::spawn(move || {
            let mut ranges = Vec::new();
            while let Some(req) = origin.recv_timeout(Duration::from_secs(2)).unwrap() {
                let h = req
                    .headers()
                    .iter()
                    .find(|h| h.field.equiv("Range"))
                    .unwrap()
                    .value
                    .as_str()
                    .to_owned();
                let (a, b) = prefix_range(&h, data.len(), data.len() as u64).unwrap();
                ranges.push((a, b));
                let _ = req.respond(
                    Response::new(
                        tiny_http::StatusCode(206),
                        vec![
                            header("Content-Range", &format!("bytes {a}-{b}/{}", data.len())),
                            header("Content-Type", "video/mp4"),
                        ],
                        &data[a..=b],
                        Some(b - a + 1),
                        None,
                    )
                    .with_chunked_threshold(usize::MAX),
                );
            }
            ranges
        });
        let result = Command::new("mpv")
            .args([
                "--no-config",
                "--vo=null",
                "--ao=null",
                "--untimed",
                "--no-ytdl",
                "--stream-lavf-o-append=request_size=1048576",
                "--term-playing-msg=opened",
                "--term-status-msg=pos=${=time-pos}",
                answer["url"].as_str().unwrap(),
            ])
            .output()
            .unwrap();
        let ranges = worker.join().unwrap();
        let log = String::from_utf8_lossy(&result.stdout);
        let status = String::from_utf8_lossy(&result.stderr);
        assert!(
            status.contains("pos=9.") || log.contains("pos=9."),
            "{log} {status}"
        );
        assert!(result.status.success() && log.contains("opened"), "{log}");
        assert_eq!(ranges.first().map(|r| r.0), Some(LIMIT), "{ranges:?}");
        assert!(ranges.iter().all(|r| r.0 >= LIMIT), "{ranges:?}");
    }
}
