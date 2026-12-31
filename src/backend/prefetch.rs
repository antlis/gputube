//! Finding a video's streams sooner: kept answers, a faster lookup, and a yt-dlp that stays running.
//!
//! mpv finds a video's streams by running yt-dlp, which takes seconds. mpv is pointed at this
//! program as its yt-dlp (`ytdl_hook-ytdl_path`, with `ENV` set), and on Unix the app runs its own
//! yt-dlp calls through it too (`ytdlp`). Windows has no helper: the shim answers from kept files
//! and runs yt-dlp for the rest. What it does with a request:
//!
//! 1. A single-video request it has an answer for (kept from a lookup the app made ahead of time,
//!    for a row the pointer rests on or the next video) is answered from the file. mpv's usual
//!    path stays in charge of chapters, titles, subtitles and the format. What a kept answer
//!    skips is YouTube's "watched" ping, which yt-dlp sends as part of that command, so the ping
//!    is sent in the background instead.
//! 2. Any other single-video request gets one full yt-dlp lookup. (Skipping HLS/DASH first is
//!    fast for ordinary videos, but live streams have no formats without their manifest, so it
//!    only made every live stream run yt-dlp twice.) A failed lookup is retried with YouTube's
//!    Android client, whose HLS formats still resolve for some long-running live streams.
//! 3. The run goes to the helper (`ytdl_helper.py`: yt-dlp already loaded, one fork per request)
//!    when it is up, else to the real yt-dlp.

use std::fs::File;
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicU64, Ordering};
use std::io::Read;
#[cfg(unix)]
use std::io::{Seek, SeekFrom, Write};
#[cfg(unix)]
use std::os::fd::{AsFd, AsRawFd};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

use crate::backend::store::{self, Config};
use crate::backend::tools;
use crate::backend::yt;
use crate::platform::{self, ipc};

/// Set in the environment of whatever runs this program as yt-dlp (see `run_shim`).
pub const ENV: &str = "GPUTUBE_YTDL_SHIM";
/// Where the helper listens, for the same.
pub const SOCK_ENV: &str = "GPUTUBE_YTDL_SOCK";
/// Set for mpv while the app's proxy is in use: stream links go to it as http:// (see
/// `proxy::relay_url`).
pub const RELAY_ENV: &str = "GPUTUBE_YTDL_RELAY";

/// How long an answer is used; the stream links in it last hours.
/// YouTube's signed URLs often expire sooner (6-12h); 20 min avoids most 403s.
pub const TTL: Duration = Duration::from_secs(1200);

const HELPER: &str = include_str!("../ytdl_helper.py");
#[cfg(unix)]
const DIRECT_TRIED: &str = "GPUTUBE_DIRECT_TRIED";
const JOIN_BUDGET: Duration = Duration::from_millis(150);

fn dir() -> PathBuf {
    store::cache_dir().join("ytdl")
}

static LOGIN_CHANGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static GENERATION: AtomicU64 = AtomicU64::new(0);

pub(crate) fn generation() -> u64 {
    GENERATION.load(Ordering::Acquire)
}

fn cache_prefix(id: &str, scope: &[u8], audio: Option<&str>) -> String {
    let mut hash = Sha256::new();
    hash.update(scope);
    hash.update([0]);
    hash.update(audio.unwrap_or_default().as_bytes());
    format!("{id}-{:.24}-", format!("{:x}", hash.finalize()))
}

fn prefix(id: &str) -> String {
    let mark = std::fs::read(dir().join("network")).unwrap_or_default();
    cache_prefix(id, &mark, super::stream::audio_track_choice(id).as_deref())
}

fn file(id: &str, format: &str) -> PathBuf {
    let format_key = format!("{:x}", Sha256::digest(format.as_bytes()));
    dir().join(format!("{}{:.24}.json", prefix(id), format_key))
}

fn failure_path(id: &str) -> Option<PathBuf> {
    (id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')))
        .then(|| dir().join(format!("{id}.failure")))
}

/// The last yt-dlp error for a single video, kept beside the answer cache so a playback failure
/// can explain itself. Cleared when the next lookup succeeds.
pub(crate) fn failure_note(id: &str) -> Option<String> {
    let text = std::fs::read_to_string(failure_path(id)?).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.chars().take(800).collect())
}

pub(crate) fn clear_failure(id: &str) {
    if let Some(path) = failure_path(id) {
        let _ = std::fs::remove_file(path);
    }
}

fn record_failure(id: &str, error: &str) {
    let Some(path) = failure_path(id) else { return };
    let note: String = error.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(800).collect();
    if note.is_empty() { return; }
    let _ = std::fs::create_dir_all(dir());
    let _ = std::fs::write(path, note);
}

/// The newest answer kept for the video `id`, whatever its format: for what it says besides the
/// links to play (see `storyboard`). Not checked for age: nothing is played from it.
pub(crate) fn kept_answer(id: &str) -> Option<Vec<u8>> {
    let prefix = prefix(id);
    let newest = std::fs::read_dir(dir())
        .ok()?
        .flatten()
        .filter(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            // Not the `.lock` beside an answer, which is newer and empty.
            name.starts_with(&prefix) && name.ends_with(".json")
        })
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .max()?;
    std::fs::read(newest.1).ok()
}

fn fresh(path: &Path) -> bool {
    remaining(path).is_some()
}

pub(super) fn fresh_answer(id: &str, format: &str) -> Option<Vec<u8>> {
    let path = file(id, format);
    if remaining(&path)? < Duration::from_secs(60) { return None; }
    std::fs::read(path).ok()
}

/// A pasted link needs both metadata and playable streams. Resolve once where
/// possible and publish the exact answer mpv's hook will request.
pub(crate) fn resolve_link(id: &str, format: &str) -> Option<yt::Video> {
    let path = file(id, format);
    let turn = wait_turn(&path, JOIN_BUDGET);
    if fresh(&path) && let Ok(json) = std::fs::read(&path)
        && let Some(video) = yt::resolved_video(id, &json) {
        return Some(video);
    }
    let _turn = turn?;
    let json = super::stream::resolve(id, format)?;
    let video = yt::resolved_video(id, &json)?;
    keep(&path, &json);
    Some(video)
}

fn remaining(path: &Path) -> Option<Duration> {
    let age = SystemTime::now().duration_since(path.metadata().ok()?.modified().ok()?).ok()?;
    TTL.checked_sub(age).filter(|left| !left.is_zero())
}

/// Where this app's helper listens (its process id keeps instances apart).
fn socket_path() -> PathBuf {
    platform::paths::runtime_dir().join(format!("gputube-ytdl-{}.sock", std::process::id()))
}

/// What to give a program that should run yt-dlp through this one (mpv, `ytdlp`).
pub fn environment() -> Vec<(&'static str, String)> {
    // Windows has no helper socket: the shim answers from the kept files and runs yt-dlp itself.
    #[cfg(windows)]
    let mut env = vec![(ENV, "1".into())];
    #[cfg(unix)]
    let mut env = vec![(ENV, "1".into()), (SOCK_ENV, socket_path().display().to_string())];
    if yt::timing_on() && std::env::var_os(yt::TIMING_TO).is_none() {
        env.push((yt::TIMING_TO, platform::process::own_stderr_path()));
    }
    env
}

/// yt-dlp for the app's own requests. Unix runs it through the shim (helper, kept answers); Windows
/// calls yt-dlp directly.
pub fn ytdlp() -> Command {
    #[cfg(windows)]
    let mut cmd = tools::ytdlp();
    #[cfg(unix)]
    let mut cmd = match platform::process::own_exe() {
        Some(exe) => {
            let mut cmd = Command::new(exe);
            cmd.envs(environment());
            platform::process::no_window(&mut cmd);
            cmd
        }
        None => tools::ytdlp(),
    };
    // Never persist an ephemeral loopback URL in a background lookup.
    cmd.env_remove(super::media_preload::PORT_ENV);
    // Settings → Network: through the app's proxy.
    if let Some(proxy) = crate::backend::proxy::url() {
        cmd.args(["--proxy", &proxy]);
    }
    cmd
}

/// Resolve `id` as mpv's yt-dlp hook would for `format` (the flags are the ones it passes, minus
/// the watched ping) and return its remaining cache lifetime. Blocking: run on a worker.
pub fn fetch(cfg: &Config, id: &str, format: &str, expected: u64) -> Result<Duration, String> {
    let path = file(id, format);
    if expected != generation() { return Err("prefetch superseded".into()); }
    if let Some(left) = remaining(&path) {
        clear_failure(id);
        return Ok(left);
    }
    // A speculative worker never queues behind a foreground lookup.
    let Some(turn) = wait_turn(&path, Duration::ZERO) else {
        return Err("prefetch lock unavailable".into());
    };
    if let Some(left) = remaining(&path) {
        clear_failure(id);
        return Ok(left);
    }
    // Ordinary videos come from YouTube's own player API without starting yt-dlp; anything
    // unusual falls through to the shim/yt-dlp below.
    if let Some(json) = crate::backend::stream::resolve(id, format) {
        keep(&path, &json);
        clear_failure(id);
        return remaining(&path).ok_or_else(|| "direct answer was not cached".into());
    }
    // On Unix the child shim takes the same lock. Release it before spawning
    // and avoid repeating the same failed direct lookup in the child.
    drop(turn);
    if expected != generation() || path != file(id, format) {
        return Err("prefetch superseded".into());
    }
    let mut cmd = ytdlp();
    #[cfg(unix)]
    cmd.env(DIRECT_TRIED, "1");
    cmd.args(["--no-update", "--no-warnings", "-J", "--flat-playlist", "--sub-format", "ass/srt/best", "--format", format]);
    cmd.args(cfg.cookie_args());
    let out = match cmd
        .args(["--sub-langs", "all", "--write-srt", "--no-playlist"])
        .arg("--")
        .arg(format!("https://www.youtube.com/watch?v={id}"))
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .output()
    {
        Ok(out) => out,
        Err(e) => {
            let note = format!("yt-dlp could not start: {e}");
            record_failure(id, &note);
            return Err(note);
        }
    };
    if !out.status.success() || out.stdout.is_empty() {
        let note = yt::short_error(&String::from_utf8_lossy(&out.stderr));
        record_failure(id, &note);
        return Err(note);
    }
    keep(&path, &out.stdout);
    clear_failure(id);
    remaining(&path).ok_or_else(|| "yt-dlp answer was not cached".into())
}

/// Keep an answer, if it is for a video that is not live (a live stream's links are only good
/// for what is on now). Whole before it has its name: mpv may ask at any moment.
fn keep(path: &Path, json: &[u8]) {
    let now = SystemTime::now();
    let Ok(age) = now.duration_since(SystemTime::UNIX_EPOCH) else { return };
    let Some(left) = cache_lifetime(json, age.as_secs()) else { return };
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let publish = || -> std::io::Result<()> {
        std::fs::create_dir_all(dir())?;
        std::fs::write(&tmp, json)?;
        // All readers already check the file age. Backdate short-lived answers
        // before publication so a hit never extends a signed link's lifetime.
        if left < TTL {
            File::options().write(true).open(&tmp)?.set_modified(now - (TTL - left))?;
        }
        std::fs::rename(&tmp, path)
    };
    if publish().is_err() { let _ = std::fs::remove_file(&tmp); }
}

/// Ordinary finished videos only. Stop using the answer a minute before
/// the earliest expiry among its chosen streams, including separate audio.
fn cache_lifetime(json: &[u8], now: u64) -> Option<Duration> {
    let v: serde_json::Value = serde_json::from_slice(json).ok()?;
    let tracks = v["requested_formats"].as_array().map_or(&[][..], Vec::as_slice);
    if v["live_status"].as_str() != Some("not_live") || v["is_live"].as_bool() == Some(true)
        || v["duration"].as_f64()? <= 0. || (tracks.is_empty() && v["url"].as_str().is_none()) {
        return None;
    }
    let mut left = TTL.as_secs();
    for stream in std::iter::once(&v).chain(tracks) {
        let Some(url) = stream["url"].as_str() else { continue };
        let Ok(url) = url::Url::parse(url) else { continue };
        for (_, value) in url.query_pairs().filter(|(k,_)| k == "expire") {
            let expires = value.parse::<u64>().ok()?;
            left = left.min(expires.saturating_sub(now).saturating_sub(60));
        }
    }
    (left > 0).then(|| Duration::from_secs(left))
}

/// A shared marker lets the app and mpv's resolver subprocesses agree on
/// the current cache namespace. Never persist the route's proxy credentials.
pub fn network_changed(route: &str) -> bool {
    let cfg = Config::load();
    let identity = format!("{route}\0{:?}\0{:?}", cfg.auth, super::oauth::account().map(|a| (a.name, a.handle)));
    let scope = format!("{:x}", Sha256::digest(identity.as_bytes()));
    let mark = dir().join("network");
    if !LOGIN_CHANGED.swap(false, Ordering::AcqRel) && std::fs::read_to_string(&mark).ok().is_some_and(|s| s.starts_with(&format!("{scope}:"))) {
        return false;
    }
    let version = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_nanos();
    let value = format!("{scope}:{version}");
    if store::write_atomic(&mark, value.as_bytes()).is_err() {
        let _ = std::fs::remove_file(&mark);
    }
    GENERATION.fetch_add(1, Ordering::Release);
    for entry in std::fs::read_dir(dir()).into_iter().flatten().flatten() {
        if entry.path().extension().is_some_and(|e| e == "json") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    true
}

pub(crate) fn login_changed() {
    // Reconnecting the same browser profile can select a different account.
    LOGIN_CHANGED.store(true, Ordering::Release);
    super::media_preload::cancel();
}

/// Refresh both halves of a failed direct lookup. Limit visitor invalidation
/// to the active account, route, language and quality.
pub(crate) fn reject_media(id: &str, format: &str) {
    reject_track(id, format, None);
}

pub(crate) fn reject_track(id: &str, format: &str, error: Option<&str>) {
    if super::proxy::is_direct() {
        let path = file(id, format);
        super::stream::reject_direct_answer(&path);
        // Keep the user's dub selection on the direct path. Otherwise let
        // the next foreground shim verify both tracks before retrying mpv.
        if super::stream::audio_track_choice(id).is_none() {
            let itag = error
                .and_then(|e| e.strip_prefix("HTTP error 403 (itag "))
                .and_then(|v| v.strip_suffix(')'))
                .and_then(|v| v.parse::<u32>().ok());
            let _ = std::fs::write(path.with_extension("retry"), itag.map(|n| n.to_string()).unwrap_or_default());
        }
    }
    forget(id);
}

// Preserve the alternate audio preference if yt-dlp cannot verify a retry
// and the built-in resolver needs to handle it instead.
fn direct_format<'a>(format: &'a str, retry: Option<&'a [String]>) -> &'a str {
    retry
        .and_then(|args| args.windows(2).find(|pair| pair[0] == "--format"))
        .map_or(format, |pair| pair[1].as_str())
}

fn checked_retry(path: &Path, args: &[String]) -> Option<Vec<String>> {
    if !args.iter().any(|a| a == "--mark-watched") {
        return None;
    }
    let marker = path.with_extension("retry");
    let age = marker.metadata().ok()?.modified().ok()?.elapsed().ok()?;
    let rejected = std::fs::read_to_string(&marker).ok()?.parse::<u32>().ok();
    std::fs::remove_file(marker).ok()?;
    if age > Duration::from_secs(30) {
        return None;
    }
    let mut checked = vec!["--check-formats".to_owned(), "--socket-timeout".into(), "5".into(), "--retries".into(), "1".into()];
    checked.extend_from_slice(args);
    // A small yt-dlp probe can succeed even when mpv's first range for
    // Opus fails. Prefer a different audio representation on recovery,
    // preserving the requested video constraints and original fallback.
    if let Some(i) = checked.iter().position(|a| a == "--format")
        && let Some(format) = checked.get_mut(i + 1)
        && format.contains("bestaudio")
    {
        let mut alternate = format.replace("bestaudio", "bestaudio[ext=m4a]");
        if let Some(itag) = rejected {
            // Quote the ID. yt-dlp compares unquoted digits as numbers, but format IDs are strings.
            alternate = alternate.replace("bestvideo", &format!("bestvideo[format_id!=\"{itag}\"]"));
        }
        *format = format!("{alternate}/{format}");
    }
    Some(checked)
}

/// Drop the kept answers for a video (every format): the app found their streams unplayable.
pub fn forget(id: &str) {
    for entry in std::fs::read_dir(dir()).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.strip_prefix(id).is_some_and(|rest| rest.starts_with('-') && rest.ends_with(".json")) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Drop answers and helper sockets nobody can use any more (background thread, at startup).
pub fn sweep() {
    for entry in std::fs::read_dir(dir()).into_iter().flatten().flatten() {
        if entry.file_name() != "network" && !fresh(&entry.path()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    // Player scripts the helper keeps in yt-dlp's cache (see `ytdl_helper.py`): a few MB per
    // player version, and YouTube moves to a new one every week or so.
    if let Some(ytdlp_cache) = dirs::cache_dir().map(|d| d.join("yt-dlp")) {
        let old = |p: &Path| p.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > Duration::from_secs(14 * 86400));
        let kept = [("gputube-player", ""), ("challenge-solver", "player")];
        for (section, prefix) in kept {
            for entry in std::fs::read_dir(ytdlp_cache.join(section)).into_iter().flatten().flatten() {
                if entry.file_name().to_string_lossy().starts_with(prefix) && old(&entry.path()) {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
    }
    // A helper socket whose app is gone (killed, so never cleaned up).
    ipc::remove_stale_sockets(&platform::paths::runtime_dir(), "gputube-ytdl-");
}

/// The python interpreter and the script of the installed yt-dlp, found by following its
/// launcher (a shell wrapper, as on Nix, or the script pip and pipx install). None for what has
/// no script to load, such as the standalone binary: that one is simply run each time.
#[cfg(unix)]
fn find_script() -> Option<(PathBuf, PathBuf)> {
    let mut script = std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join("yt-dlp")).find(|p| p.is_file())?;
    for _ in 0..4 {
        let mut head = vec![0u8; 8192];
        let n = File::open(&script).ok()?.read(&mut head).ok()?;
        let text = String::from_utf8(head[..n].to_vec()).ok()?;
        let first = text.strip_prefix("#!")?.lines().next()?.to_string();
        let mut words = first.split_whitespace();
        let interpreter = words.next()?;
        let name = Path::new(interpreter).file_name()?.to_str()?;
        if name == "env" {
            let python = words.find(|w| !w.starts_with('-') && w.starts_with("python"))?;
            let found = std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(python)).find(|p| p.is_file())?;
            return Some((found, script));
        }
        if name.starts_with("python") {
            return Some((PathBuf::from(interpreter), script));
        }
        // A shell wrapper: follow the last absolute path it runs (`exec -a "$0" "/…/.yt-dlp-wrapped"`).
        let whole = std::fs::read_to_string(&script).ok()?;
        let line = whole.lines().rev().find(|l| l.trim_start().starts_with("exec "))?;
        script = line.split('"').skip(1).step_by(2).filter(|s| s.starts_with('/')).last().map(PathBuf::from)?;
    }
    None
}

/// Start the helper (background thread; it lives as long as the app). Without one, requests are
/// served by yt-dlp itself, only slower.
#[cfg(unix)]
pub fn start_helper() {
    std::thread::spawn(|| {
        let Some((python, script)) = find_script() else { return };
        let socket = socket_path();
        let mut cmd = Command::new(python);
        cmd.env("PYCRYPTODOME_DISABLE_GMP", "1")
            .env("PYTHONUTF8", "1")
            .args(["-c", HELPER])
            .arg(&socket)
            .arg(&script)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        platform::process::no_window(&mut cmd);
        // The helper ends with the thread that started it (PR_SET_PDEATHSIG's rule), hence the wait
        // below: this thread lives as long as the app.
        platform::process::die_with_parent(&mut cmd);
        if let Ok(mut child) = cmd.spawn() {
            let _ = child.wait();
            let _ = std::fs::remove_file(socket);
        }
    });
}

/// No Unix-socket helper on Windows; each lookup runs yt-dlp directly.
#[cfg(windows)]
pub fn start_helper() {}

/// Remove the helper's socket when the app ends (the helper goes with it, but cannot clean up).
pub fn cleanup() {
    let _ = std::fs::remove_file(socket_path());
}

/// Hand a run to the helper: it writes into `out` and `err`; the exit code when `wait`.
/// None when the helper cannot be reached (nothing was run then).
#[cfg(unix)]
fn helper_run(args: &[String], out: &File, err: &File, wait: bool) -> Option<i32> {
    let mut stream = ipc::Stream::connect(std::env::var_os(SOCK_ENV)?).ok()?;
    let payload = serde_json::to_vec(&serde_json::json!({ "argv": args })).ok()?;
    ipc::send_with_fds(&stream, &payload, &[out.as_raw_fd(), err.as_raw_fd()]).ok()?;
    if !wait {
        return Some(0);
    }
    let mut answer = String::new();
    stream.read_to_string(&mut answer).ok();
    // The helper going away mid-run leaves no code: that run failed.
    Some(answer.trim().parse().unwrap_or(1))
}

#[cfg(windows)]
fn helper_run(_: &[String], _: &File, _: &File, _: bool) -> Option<i32> {
    None
}

/// Run yt-dlp with `args`: by the helper, else itself. Output goes to the given files.
fn run(args: &[String], out: &File, err: &File) -> i32 {
    helper_run(args, out, err, true).unwrap_or_else(|| {
        let (Ok(out), Ok(err)) = (out.try_clone(), err.try_clone()) else { return 127 };
        // 127: there is no yt-dlp to run.
        tools::ytdlp().args(args).stdin(Stdio::null()).stdout(out).stderr(err).status().map_or(127, |status| status.code().unwrap_or(1))
    })
}

#[cfg(unix)]
fn err_file() -> File {
    File::from(std::io::stderr().as_fd().try_clone_to_owned().expect("stderr"))
}

/// The video id and format of a command line mpv gives its yt-dlp, when it asks about one video.
fn request(args: &[String]) -> Option<(String, String)> {
    let format = args.iter().position(|a| a == "--format").and_then(|i| args.get(i + 1))?;
    let id = yt::parse_video_link(args.last()?)?.id;
    Some((id, format.clone()))
}

/// The same single-video lookup using YouTube's Android client: its HLS formats still resolve
/// for live streams whose manifest the default clients no longer return.
fn with_android_client(args: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len() + 2);
    out.extend(["--extractor-args".to_string(), "youtube:player_client=android".to_string()]);
    out.extend_from_slice(args);
    out
}

/// `run`, its output kept instead of printed: the exit code, output and stderr text.
#[cfg(unix)]
fn captured(args: &[String], err: &File) -> Option<(i32, Vec<u8>, String)> {
    captured_with(args, Some(err))
}

#[cfg(unix)]
fn captured_quiet(args: &[String]) -> Option<(i32, Vec<u8>, String)> {
    captured_with(args, None)
}

#[cfg(unix)]
fn captured_with(args: &[String], log: Option<&File>) -> Option<(i32, Vec<u8>, String)> {
    std::fs::create_dir_all(dir()).ok()?;
    let stamp = format!("quick-{}-{:x}", std::process::id(), SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).ok()?.as_nanos());
    let open = |suffix: &str| -> Option<File> {
        let path = dir().join(format!("{stamp}-{suffix}"));
        let file = File::options().read(true).write(true).create_new(true).open(&path).ok()?;
        let _ = std::fs::remove_file(&path);
        Some(file)
    };
    let mut capture = open("out")?;
    let mut stderr_capture = open("err")?;
    let code = run(args, &capture, &stderr_capture);
    let mut out = Vec::new();
    // The run wrote through the same open file: read it from the start.
    capture.seek(SeekFrom::Start(0)).ok()?;
    capture.read_to_end(&mut out).ok()?;
    let mut err_bytes = Vec::new();
    stderr_capture.seek(SeekFrom::Start(0)).ok()?;
    stderr_capture.read_to_end(&mut err_bytes).ok()?;
    // Keep mpv's log exactly as before.
    if let Some(mut log) = log {
        let _ = log.write_all(&err_bytes);
    }
    let err_text = String::from_utf8_lossy(&err_bytes).into_owned();
    Some((code, out, err_text))
}

pub(crate) const SEPARATE_ENV: &str = "GPUTUBE_SEPARATE_MPV";

// A standalone window has no app state poll or IPC connection for late chapters.
fn standalone_chapters(json: &[u8]) -> Option<Vec<u8>> {
    let mut answer: serde_json::Value = serde_json::from_slice(json).ok()?;
    if answer["gputube_deferred_chapters"] != true {
        return None;
    }
    let list = crate::backend::stream::fetch_chapters(answer["id"].as_str()?, answer["duration"].as_f64()?).ok()?;
    answer["chapters"] = serde_json::Value::Array(list);
    serde_json::to_vec(&answer).ok()
}

/// Rewrite media links for the app's proxy when `RELAY_ENV` is set.
fn for_mpv(json: Vec<u8>) -> Vec<u8> {
    let json = if std::env::var_os(SEPARATE_ENV).is_some() {
        standalone_chapters(&json).unwrap_or(json)
    } else {
        json
    };
    fn walk(v: &mut serde_json::Value) {
        match v {
            serde_json::Value::String(s) => {
                if let Some(url) = crate::backend::proxy::relay_url(s) {
                    *s = url;
                }
            }
            serde_json::Value::Array(a) => a.iter_mut().for_each(walk),
            serde_json::Value::Object(o) => o.values_mut().for_each(walk),
            _ => {}
        }
    }
    if std::env::var_os(RELAY_ENV).is_none() {
        if std::env::var_os(SEPARATE_ENV).is_none() && super::media_preload::enabled() {
            return super::media_preload::rewrite(json);
        }
        return json;
    }
    // One JSON document per line (a list prints one per entry).
    let mut out = Vec::with_capacity(json.len());
    for line in json.split_inclusive(|&b| b == b'\n') {
        match serde_json::from_slice::<serde_json::Value>(line) {
            Ok(mut v) => {
                walk(&mut v);
                out.extend_from_slice(&serde_json::to_vec(&v).unwrap_or_else(|_| line.to_vec()));
                out.push(b'\n');
            }
            Err(_) => out.extend_from_slice(line),
        }
    }
    out
}

/// Choose a live HLS variant the connection can carry. yt-dlp's selector takes the highest
/// resolution allowed (often 1080p60 at 5.5 Mbps over AVC HLS); on a slower link mpv stalls
/// before every segment. Probe the top variant's next segment and keep the best height that fits
/// with some headroom, leaving audio and non-HLS formats alone.
fn tune_live(json: Vec<u8>) -> Vec<u8> {
    tune_live_with(json, probe_hls)
}

fn tune_live_with(json: Vec<u8>, probe: impl Fn(&serde_json::Value) -> Option<u64>) -> Vec<u8> {
    let Ok(mut v) = serde_json::from_slice::<serde_json::Value>(&json) else { return json };
    if v["live_status"].as_str() != Some("is_live") || v["is_live"].as_bool() != Some(true) {
        return json;
    }
    let split = v["requested_formats"].as_array().is_some();
    let video = if split {
        v["requested_formats"].as_array().and_then(|req| req.iter().find(|f| f["height"].as_u64().is_some()).cloned())
    } else {
        let id = v["format_id"].as_str();
        v["formats"]
            .as_array()
            .and_then(|formats| formats.iter().find(|f| id.is_some() && f["format_id"].as_str() == id).cloned())
            .or_else(|| v["height"].as_u64().map(|_| v.clone()))
    };
    let Some(video) = video else { return json };
    let max_h = video["height"].as_u64().unwrap_or(0);
    if max_h > 0 {
        // An explicit per-video quality pick wins over the automatic live probe.
        let picked = v["id"].as_str().is_some_and(|id| !id.is_empty() && crate::backend::store::Settings::load().quality_override.contains_key(id));
        if picked || max_h <= 480 {
            return json;
        }
    } else {
        return json;
    }
    let mut candidates: Vec<serde_json::Value> = v["formats"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|f| {
            f["protocol"].as_str().is_some_and(|p| p.starts_with("m3u8"))
                && f["vcodec"].as_str().is_some_and(|c| c != "none")
                && f["height"].as_u64().is_some_and(|h| h > 0 && h <= max_h)
                && f["url"].as_str().is_some()
        })
        .cloned()
        .collect();
    candidates.sort_by_key(|f| std::cmp::Reverse(f["height"].as_u64().unwrap_or(0)));
    if candidates.len() <= 1 {
        return json;
    }
    // A failed probe means a slow or flaky link: step down to the lowest variant.
    let speed = probe(&candidates[0]);
    let chosen = match speed {
        Some(bps) => {
            let budget = (bps as f64 * 0.7) as u64;
            candidates
                .iter()
                .find(|f| (f["tbr"].as_f64().unwrap_or(0.0) * 1000.0) as u64 <= budget)
                .or_else(|| candidates.last())
                .unwrap()
                .clone()
        }
        None => candidates.last().unwrap().clone(),
    };
    if chosen["format_id"] == video["format_id"] {
        return json;
    }
    let audio = if split {
        v["requested_formats"].as_array().and_then(|req| req.iter().find(|f| f["vcodec"].as_str() == Some("none")).cloned())
    } else {
        None
    };
    if split {
        let mut requested = vec![chosen.clone()];
        if let Some(audio) = audio.clone() {
            requested.push(audio);
        }
        v["requested_formats"] = serde_json::Value::Array(requested);
    }
    let vid = chosen["format_id"].as_str().unwrap_or("").to_string();
    let aid = audio.as_ref().and_then(|a| a["format_id"].as_str()).unwrap_or("");
    let format_id = if aid.is_empty() { vid } else { format!("{vid}+{aid}") };
    for key in ["url", "manifest_url", "ext", "protocol", "vcodec", "acodec", "width", "height", "fps", "tbr", "http_headers"] {
        if let Some(val) = chosen.get(key) {
            v[key] = val.clone();
        }
    }
    v["format_id"] = serde_json::json!(format_id);
    serde_json::to_vec(&v).unwrap_or(json)
}

/// Download the next 1-second segment of an HLS media playlist and return the measured bits/s.
fn probe_hls(format: &serde_json::Value) -> Option<u64> {
    let url = format["url"].as_str()?;
    let headers = format["http_headers"].as_object();
    let fetch = |u: &str, timeout: Duration| -> Option<ureq::Response> {
        let mut req = crate::backend::http::agent().get(u).timeout(timeout);
        if let Some(h) = headers {
            for (k, val) in h {
                if let Some(v) = val.as_str() {
                    req = req.set(k, v);
                }
            }
        }
        req.call().ok()
    };
    let playlist = fetch(url, Duration::from_secs(5))?.into_string().ok()?;
    let segment = playlist.lines().rev().find(|l| {
        let l = l.trim();
        !l.is_empty() && !l.starts_with('#')
    })?.trim().to_string();
    let start = Instant::now();
    let mut response = fetch(&segment, Duration::from_secs(10))?;
    let mut reader = response.into_reader();
    let mut buf = [0u8; 16384];
    let mut total = 0u64;
    loop {
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => total += n as u64,
            Err(_) => break,
        }
    }
    let secs = start.elapsed().as_secs_f64();
    (total > 0 && secs > 0.02).then(|| (total as f64 * 8.0 / secs) as u64)
}

/// Remove cookie and other credential flags before `--` for an anonymous retry.
#[cfg(unix)]
fn without_cookies(args: &[String]) -> Vec<String> {
    const VALUE_FLAGS: &[&str] = &[
        "--cookies",
        "--cookies-from-browser",
        "--username",
        "-u",
        "--password",
        "-p",
        "--twofactor",
        "-2",
        "--netrc-location",
        "--netrc-cmd",
        "--video-password",
        "--ap-mso",
        "--ap-username",
        "--ap-password",
        "--client-certificate",
        "--client-certificate-key",
        "--client-certificate-password",
    ];
    const BOOLEAN_FLAGS: &[&str] = &["--netrc", "-n", "--ap-list-mso"];
    let end = args.iter().position(|a| a == "--").unwrap_or(args.len());
    let mut out = Vec::with_capacity(args.len());
    let mut i = 0;
    while i < args.len() {
        if i < end && VALUE_FLAGS.contains(&args[i].as_str()) {
            i += if i + 1 < args.len() && args[i + 1] != "--" { 2 } else { 1 };
            continue;
        }
        if i < end && BOOLEAN_FLAGS.contains(&args[i].as_str()) {
            i += 1;
            continue;
        }
        if i < end
            && VALUE_FLAGS
                .iter()
                .any(|flag| args[i].strip_prefix(flag).is_some_and(|rest| rest.starts_with('=')))
        {
            i += 1;
            continue;
        }
        out.push(args[i].clone());
        i += 1;
    }
    out
}

/// A cookie-authenticated yt-dlp lookup can report no formats for a public live stream that
/// anonymous yt-dlp still resolves; retry only for that failure shape, and treat a bare
/// "no formats" error as live only when the caller already identified a live stream.
#[cfg(unix)]
fn live_cookie_retry_needed(error: &str, live_hint: bool) -> bool {
    let lower = error.to_ascii_lowercase();
    lower.contains("this live event")
        || lower.contains("live stream")
        || (live_hint && lower.contains("no video formats found"))
}

#[cfg(unix)]
fn single_video_fallback_args(fast: &[String], error: &str, live_hint: bool) -> Vec<Vec<String>> {
    if !live_cookie_retry_needed(error, live_hint) {
        return Vec::new();
    }
    let anonymous = without_cookies(fast);
    let mut out = vec![with_android_client(fast)];
    if anonymous.as_slice() != fast {
        out.push(with_android_client(&anonymous));
        out.push(anonymous);
    }
    out
}

#[cfg(unix)]
fn retry_anonymous_capture(
    fast: &[String],
    answer: Option<(i32, Vec<u8>, String)>,
    _stderr: &File,
    live_hint: bool,
) -> Option<(i32, Vec<u8>, String)> {
    let failed_live = answer.as_ref().is_some_and(|(code, _, error)| *code != 0 && *code != 127 && live_cookie_retry_needed(error, live_hint));
    if !failed_live {
        return answer;
    }
    let anonymous = without_cookies(fast);
    if anonymous.as_slice() == fast {
        return answer;
    }
    captured_quiet(&with_android_client(&anonymous))
        .filter(|(code, _, _)| *code == 0)
        .or_else(|| captured_quiet(&anonymous).filter(|(code, _, _)| *code == 0))
        .or(answer)
}

/// Be mpv's yt-dlp (or the app's): see the module docs.
#[cfg(unix)]
pub fn run_shim() -> ! {
    let args = with_app_cookies(std::env::args().skip(1).collect());
    let stdout = File::from(std::io::stdout().as_fd().try_clone_to_owned().expect("stdout"));
    let mut stderr = err_file();
    let started = std::time::Instant::now();
    let ask = request(&args);
    let log = |how: &str| {
        if let Some((id, _)) = &ask {
            let who = if args.iter().any(|a| a == "--mark-watched") { "to play" } else { "ahead" };
            yt::timing(&format!("yt-dlp {id} {who}: {how}"), started);
        }
    };
    let (fast, jar) = kept_cookies(&args);
    let done = |code: i32| -> ! {
        if let Some(jar) = &jar {
            let _ = std::fs::remove_file(jar);
        }
        std::process::exit(code)
    };
    let finish = |code: i32, note: Option<&str>| -> ! {
        if let Some((id, _)) = &ask {
            if code == 0 {
                clear_failure(id);
            } else if let Some(note) = note.filter(|n| !n.trim().is_empty()) {
                record_failure(id, &yt::short_error(note));
            }
        }
        done(code)
    };
    // Capture once, before the lookup. Never publish a late result in a new namespace.
    let answer_path = ask.as_ref().map(|(id,format)| file(id,format));
    let _turn = answer_path.as_ref().and_then(|path| wait_turn(path, JOIN_BUDGET));
    let retry = answer_path.as_deref().and_then(|path| checked_retry(path, &fast));
    if let Some(path) = &answer_path
        && let Some(checked) = retry.as_ref()
        && let Some((0, data, _)) = captured(checked, &stderr)
        && !data.is_empty()
    {
        log("verified retry");
        let data = tune_live(data);
        keep(path, &data);
        finish(if (&stdout).write_all(&for_mpv(data)).is_ok() { 0 } else { 1 }, None);
    }
    let mut json = answer_path.as_ref().filter(|p| fresh(p)).and_then(|p| std::fs::read(p).ok());
    let mut direct_live: Option<Option<Vec<u8>>> = None;
    if json.is_some() {
        if args.iter().any(|a| a == "--mark-watched") {
            // The ping a fresh run would have sent; nobody waits for it (nor for its output).
            if let Ok(null) = File::options().write(true).open("/dev/null") {
                if helper_run(&args, &null, &null, false).is_none() {
                    let mut cmd = tools::ytdlp();
                    cmd.args(&args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
                    platform::process::own_group(&mut cmd);
                    let _ = cmd.spawn();
                }
            }
        }
        log("kept answer");
    } else if let Some((id, format)) = &ask {
        if std::env::var_os(RELAY_ENV).is_none() && std::env::var_os(DIRECT_TRIED).is_none() {
            match crate::backend::stream::lookup(id, direct_format(format, retry.as_deref())) {
                crate::backend::stream::Lookup::Answer(fast) => {
                    if let Some(path) = &answer_path { keep(path, &fast); }
                    log("fast lookup");
                    json = Some(fast);
                }
                crate::backend::stream::Lookup::Live(fallback) => direct_live = Some(fallback),
                crate::backend::stream::Lookup::Unavailable => {}
            }
        }
    }
    if let Some(json) = json {
        // mpv closed the pipe: nobody wants an answer, and yt-dlp must not run a second time.
        finish(if (&stdout).write_all(&for_mpv(json)).is_ok() { 0 } else { 1 }, None);
    }
    // Links for the app's proxy: the answer is rewritten before mpv gets it.
    if std::env::var_os(RELAY_ENV).is_some() {
        let mut answer = captured(&fast, &stderr);
        if answer.as_ref().is_none_or(|(code, _, _)| *code != 0) && jar.is_some() && ask.is_some() {
            answer = captured(&args, &stderr);
        }
        if ask.is_some() && answer.as_ref().is_none_or(|(code, _, _)| *code != 0) {
            answer = captured(&with_android_client(&fast), &stderr).filter(|(code, _, _)| *code == 0).or(answer);
        }
        if ask.is_some() {
            answer = retry_anonymous_capture(&fast, answer, &stderr, direct_live.is_some());
        }
        let (code, json, err_text) = answer.unwrap_or((1, Vec::new(), String::new()));
        log("full lookup");
        let json = if ask.is_some() { tune_live(json) } else { json };
        finish(if (&stdout).write_all(&for_mpv(json)).is_ok() { code } else { 1 }, Some(&err_text));
    }
    // Everything else, and a single video that is not the ordinary kind (live, premiere, odd):
    // exactly what was asked.
    if ask.is_some() {
        let live_detected = direct_live.is_some();
        let mut answer = if live_detected {
            captured_quiet(&with_android_client(&fast))
        } else {
            captured(&fast, &stderr)
        };
        if !live_detected {
            if answer.as_ref().is_none_or(|(code, _, _)| *code != 0) && jar.is_some() {
                answer = captured(&args, &stderr);
                if answer.as_ref().is_some_and(|(code, _, _)| *code == 0) {
                    crate::backend::account::forget_kept();
                }
            }
            if answer.as_ref().is_none_or(|(code, _, _)| *code != 0) {
                answer = captured(&with_android_client(&fast), &stderr).filter(|(code, _, _)| *code == 0).or(answer);
            }
        }
        if live_detected && answer.as_ref().is_none_or(|(code, _, _)| *code != 0) {
            if let Some(fallback) = direct_live.as_ref().and_then(|f| f.clone()) {
                answer = Some((0, fallback, String::new()));
            } else if let Some((_, _, err_text)) = &answer {
                let _ = stderr.write_all(err_text.as_bytes());
            }
        }
        answer = retry_anonymous_capture(&fast, answer, &stderr, live_detected);
        let (code, json, err_text) = answer.unwrap_or((1, Vec::new(), String::new()));
        log("full lookup");
        if code == 127 {
            eprintln!("gputube: cannot run yt-dlp");
        }
        let json = tune_live(json);
        if code == 0 {
            if let Some(path) = &answer_path {
                keep(path, &json);
            }
        }
        finish(if (&stdout).write_all(&for_mpv(json)).is_ok() { code } else { 1 }, Some(&err_text));
    }
    let single_video = ask.is_none() && args.iter().rev().find_map(|a| yt::parse_video_link(a)).is_some();
    if single_video {
        let (mut code, mut data, mut err_text) = captured_quiet(&fast).unwrap_or_else(|| {
            let code = run(&fast, &stdout, &stderr);
            (code, Vec::new(), String::new())
        });
        if code != 0 && jar.is_some() {
            // The kept cookies may be stale; the next lookup should use the browser's own.
            crate::backend::account::forget_kept();
        }
        if code != 0 && code != 127 {
            for args in single_video_fallback_args(&fast, &err_text, false) {
                if let Some((fallback_code, fallback_data, fallback_err)) = captured_quiet(&args)
                    && fallback_code == 0
                {
                    code = 0;
                    data = fallback_data;
                    err_text = fallback_err;
                    break;
                }
            }
        }
        if code == 127 {
            eprintln!("gputube: cannot run yt-dlp");
        }
        if !err_text.is_empty() {
            let _ = stderr.write_all(err_text.as_bytes());
        }
        log("full lookup");
        done(if (&stdout).write_all(&for_mpv(data)).is_ok() { code } else { 1 });
    }
    let code = run(&fast, &stdout, &stderr);
    if code != 0 && jar.is_some() {
        // Not rerun (it may have printed half a list), but the next run shouldn't use them.
        crate::backend::account::forget_kept();
    }
    if code == 127 {
        eprintln!("gputube: cannot run yt-dlp");
    }
    log("full lookup");
    done(code)
}

/// mpv's yt-dlp on Windows: a kept answer when the app looked this video up already, else yt-dlp
/// itself. The helper is Unix-only (it passes file descriptors around).
#[cfg(windows)]
pub fn run_shim() -> ! {
    use std::io::Write as _;
    let args = with_app_cookies(std::env::args().skip(1).collect());
    let ask = request(&args);
    // Capture once, before the lookup. Never publish a late result in a new namespace.
    let answer_path = ask.as_ref().map(|(id,format)| file(id,format));
    let _turn = answer_path.as_ref().and_then(|path| wait_turn(path, JOIN_BUDGET));
    let retry = answer_path.as_deref().and_then(|path| checked_retry(path, &args));
    if let Some(path) = &answer_path
        && let Some(checked) = retry.as_ref()
        && let Ok(out) = tools::ytdlp().args(checked).output()
        && out.status.success() && !out.stdout.is_empty()
    {
        if let Some((id, _)) = &ask {
            clear_failure(id);
        }
        let data = tune_live(out.stdout);
        keep(path, &data);
        let ok = std::io::stdout().write_all(&for_mpv(data)).is_ok();
        std::process::exit(if ok { 0 } else { 1 });
    }
    let mut json = answer_path.as_ref().filter(|p| fresh(p)).and_then(|p| std::fs::read(p).ok());
    if json.is_none() && std::env::var_os(RELAY_ENV).is_none() {
        if let Some((id, format)) = &ask {
            if let Some(fast) = crate::backend::stream::resolve(id, direct_format(format, retry.as_deref())) {
                if let Some(path) = &answer_path { keep(path, &fast); }
                json = Some(fast);
            }
        }
    }
    if let Some(json) = json {
        if args.iter().any(|a| a == "--mark-watched") {
            // The ping a fresh run would have sent; nobody waits for it (nor for its output).
            let mut cmd = tools::ytdlp();
            cmd.args(&args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            platform::process::own_group(&mut cmd);
            let _ = cmd.spawn();
        }
        let ok = std::io::stdout().write_all(&for_mpv(json)).is_ok();
        std::process::exit(if ok { 0 } else { 1 })
    }
    if let Some((id, _)) = &ask {
        match tools::ytdlp().args(args).output() {
            Ok(out) => {
                if out.status.success() {
                    clear_failure(id);
                } else {
                    record_failure(id, &yt::short_error(&String::from_utf8_lossy(&out.stderr)));
                }
                let json = tune_live(out.stdout);
                let ok = std::io::stdout().write_all(&for_mpv(json)).is_ok();
                let _ = std::io::stderr().write_all(&out.stderr);
                std::process::exit(if ok { out.status.code().unwrap_or(1) } else { 1 });
            }
            Err(e) => {
                record_failure(id, &format!("yt-dlp could not start: {e}"));
                eprintln!("gputube: cannot run yt-dlp: {e}");
                std::process::exit(127);
            }
        }
    }
    let code = tools::ytdlp()
        .args(args)
        .status()
        .map_or(127, |status| status.code().unwrap_or(1));
    std::process::exit(code)
}

/// Add the app's configured login cookies (browser or cookies.txt; none for Google TV
/// sign-in) to a yt-dlp request from mpv. Signed-in yt-dlp works when anonymous YouTube asks
/// for a bot check; a request that already names cookies is left alone.
fn with_app_cookies(args: Vec<String>) -> Vec<String> {
    let has_cookies = args.iter().any(|a| a == "--cookies" || a.starts_with("--cookies=") || a == "--cookies-from-browser" || a.starts_with("--cookies-from-browser="));
    if has_cookies {
        return args;
    }
    let extra = crate::backend::store::Config::load().cookie_args();
    if extra.is_empty() {
        return args;
    }
    let pos = args.iter().position(|a| a == "--").unwrap_or(args.len().saturating_sub(1));
    let mut out = Vec::with_capacity(args.len() + extra.len());
    out.extend_from_slice(&args[..pos]);
    out.extend(extra);
    out.extend_from_slice(&args[pos..]);
    out
}

/// Give a matching in-flight lookup a bounded head start. A published answer
/// is atomic, so a reader can use it even while the producer still owns the lock.
fn wait_turn(answer: &Path, budget: Duration) -> Option<File> {
    std::fs::create_dir_all(answer.parent()?).ok()?;
    let lock = File::options().create(true).truncate(false).write(true).open(answer.with_extension("lock")).ok()?;
    let start = std::time::Instant::now();
    while !platform::fs::try_lock_exclusive(&lock) {
        let remaining = budget.saturating_sub(start.elapsed());
        if remaining.is_zero() || fresh(answer) {
            return None;
        }
        std::thread::sleep(remaining.min(Duration::from_millis(10)));
    }
    Some(lock)
}

/// `args` with `--cookies-from-browser` replaced by a copy of the cookies the app kept from that
/// browser (see `account::kept_copy`): reading the browser costs about two seconds a run. The
/// copy's path comes back for deleting it; without kept cookies, `args` stay as they are.
fn kept_cookies(args: &[String]) -> (Vec<String>, Option<PathBuf>) {
    let end = args.iter().position(|a| a == "--").unwrap_or(args.len());
    // A run that saves a jar of its own (the app reading the browser's cookies) must read the
    // browser: with two --cookies, yt-dlp would take neither the browser nor the kept ones.
    if args[..end].iter().any(|a| a == "--cookies" || a.starts_with("--cookies=")) {
        return (args.to_vec(), None);
    }
    let found = args[..end].iter().enumerate().find_map(|(i, a)| match a.strip_prefix("--cookies-from-browser") {
        Some("") => args.get(i + 1).map(|spec| (i, 2, spec.clone())),
        Some(rest) => rest.strip_prefix('=').map(|spec| (i, 1, spec.to_string())),
        None => None,
    });
    let Some((i, n, spec)) = found else { return (args.to_vec(), None) };
    let Some(jar) = crate::backend::account::kept_copy(&spec) else { return (args.to_vec(), None) };
    let mut out = args.to_vec();
    out.splice(i..i + n, ["--cookies".to_string(), jar.display().to_string()]);
    (out, Some(jar))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn live_cookie_error_retries_without_cookies() {
        assert!(live_cookie_retry_needed("ERROR: [youtube] x: No video formats found!", true));
        assert!(!live_cookie_retry_needed("ERROR: [youtube] x: No video formats found!", false));
        assert!(live_cookie_retry_needed("This live event will begin in 5 minutes", false));
        assert!(live_cookie_retry_needed("Premieres in 2 hours: live stream", false));
        assert!(!live_cookie_retry_needed("Requested format is not available", true));
        assert!(!live_cookie_retry_needed("ERROR: [youtube] live123: HTTP Error 403", true));
        assert!(!live_cookie_retry_needed("HTTP Error 403: Forbidden", true));
        let args: Vec<String> = [
            "--no-update", "--cookies-from-browser", "brave", "--cookies", "/tmp/c.txt", "--cookies=x",
            "--cookies-from-browser=firefox", "--username", "u", "-u", "du", "--password=p", "-p", "dp",
            "-2", "123456", "--twofactor", "654321", "--netrc", "-n", "--netrc-location", "/tmp/n",
            "--netrc-cmd", "printf secret", "--netrc-cmd=printf secret", "--video-password", "v",
            "--video-password=vp", "--ap-username", "apu", "--ap-password=app", "--ap-mso", "mso",
            "--ap-list-mso", "--client-certificate", "cert", "--client-certificate-key=key",
            "--client-certificate-password", "pw", "--format", "best", "--", "https://www.youtube.com/watch?v=live",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        assert_eq!(
            without_cookies(&args),
            ["--no-update", "--format", "best", "--", "https://www.youtube.com/watch?v=live"]
                .into_iter()
                .map(String::from)
                .collect::<Vec<_>>()
        );
        let clean: Vec<String> = ["--format", "best", "--", "url"].into_iter().map(String::from).collect();
        assert_eq!(without_cookies(&clean), clean);
        assert!(single_video_fallback_args(&args, "HTTP Error 403", true).is_empty());
        assert!(single_video_fallback_args(&args, "No video formats found!", false).is_empty());
        let fallbacks = single_video_fallback_args(&args, "No video formats found!", true);
        assert_eq!(fallbacks.len(), 3);
        assert!(fallbacks[0].contains(&"--cookies".to_string()));
        assert!(!fallbacks[1].contains(&"--cookies".to_string()));
        assert_eq!(fallbacks[2], without_cookies(&args));
    }

    #[test]
    fn live_hls_adapts_combined_and_split_formats() {
        let formats = serde_json::json!([
            {"format_id": "301", "height": 1080, "protocol": "m3u8_native", "vcodec": "avc1", "url": "https://hls/301.m3u8", "tbr": 5552.6},
            {"format_id": "300", "height": 720, "protocol": "m3u8_native", "vcodec": "avc1", "url": "https://hls/300.m3u8", "tbr": 2922.2},
            {"format_id": "94", "height": 480, "protocol": "m3u8_native", "vcodec": "avc1", "url": "https://hls/94.m3u8", "tbr": 1282.5}
        ]);
        let combined = serde_json::json!({
            "live_status": "is_live",
            "is_live": true,
            "format_id": "301",
            "height": 1080,
            "url": "https://hls/301.m3u8",
            "formats": formats.clone(),
        });
        let slow = tune_live_with(serde_json::to_vec(&combined).unwrap(), |_| Some(3_000_000));
        let slow: serde_json::Value = serde_json::from_slice(&slow).unwrap();
        assert_eq!(slow["format_id"], "94");
        assert_eq!(slow["url"], "https://hls/94.m3u8");
        assert!(slow.get("requested_formats").is_none());
        let fast = tune_live_with(serde_json::to_vec(&combined).unwrap(), |_| Some(10_000_000));
        let fast: serde_json::Value = serde_json::from_slice(&fast).unwrap();
        assert_eq!(fast["format_id"], "301");

        let split = serde_json::json!({
            "live_status": "is_live",
            "is_live": true,
            "format_id": "301+251",
            "requested_formats": [
                {"format_id": "301", "height": 1080, "protocol": "m3u8_native", "vcodec": "avc1", "url": "https://hls/301.m3u8", "tbr": 5552.6},
                {"format_id": "251", "height": 0, "protocol": "m3u8_native", "vcodec": "none", "acodec": "opus", "url": "https://hls/251.m3u8"}
            ],
            "formats": formats.clone(),
        });
        let tuned = tune_live_with(serde_json::to_vec(&split).unwrap(), |_| Some(3_000_000));
        let tuned: serde_json::Value = serde_json::from_slice(&tuned).unwrap();
        assert_eq!(tuned["format_id"], "94+251");
        assert_eq!(tuned["requested_formats"][0]["format_id"], "94");
        assert_eq!(tuned["requested_formats"][1]["format_id"], "251");
    }

    #[test]
    fn click_can_join_prefetch_or_proceed_after_timeout() {
        let dir = std::env::temp_dir().join(format!("gputube-join-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let answer = dir.join("video.json");
        let producer = wait_turn(&answer, Duration::ZERO).unwrap();
        assert!(wait_turn(&answer, Duration::ZERO).is_none());
        assert!(wait_turn(&answer, Duration::from_millis(1)).is_none());
        std::thread::scope(|scope| {
            let path = &answer;
            scope.spawn(move || {
                let tmp = path.with_extension("tmp");
                std::fs::write(&tmp, b"ready").unwrap();
                std::fs::rename(tmp, path).unwrap();
                drop(producer);
            });
            let _reader = wait_turn(&answer, Duration::from_secs(2));
            assert_eq!(std::fs::read(&answer).unwrap(), b"ready");
        });
        std::fs::remove_file(&answer).unwrap();
        assert!(wait_turn(&answer, Duration::from_secs(1)).is_some());
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|a| a.to_string()).collect()
    }

    #[test]
    fn only_a_foreground_retry_checks_formats_and_only_once() {
        let path = std::env::temp_dir().join(format!("gputube-retry-{}.json", std::process::id()));
        let marker = path.with_extension("retry");
        std::fs::write(&marker, []).unwrap();
        assert!(checked_retry(&path, &args(&["--format", "best"])).is_none());
        let play = args(&["--mark-watched", "--format", "bestvideo[height<=?720]+bestaudio/best", "--", "url"]);
        let checked = checked_retry(&path, &play).unwrap();
        assert!(checked.ends_with(&args(&["--", "url"])));
        assert!(checked.contains(&"bestvideo[height<=?720]+bestaudio[ext=m4a]/best/bestvideo[height<=?720]+bestaudio/best".to_string()));
        assert_eq!(checked[0], "--check-formats");
        assert!(direct_format(&play[2], Some(&checked)).contains("bestaudio[ext=m4a]"));
        assert_eq!(direct_format(&play[2], None), play[2]);
        assert!(checked_retry(&path, &play).is_none());
        std::fs::write(&marker, "303").unwrap();
        let checked = checked_retry(&path, &play).unwrap();
        let alternate = direct_format(&play[2], Some(&checked));
        assert!(alternate.starts_with("bestvideo[format_id!=\"303\"][height<=?720]"));
        assert!(alternate.ends_with(&play[2]));
        let file = std::fs::File::create(marker).unwrap();
        file.set_modified(SystemTime::UNIX_EPOCH).unwrap();
        drop(file);
        assert!(checked_retry(&path, &play).is_none());
    }

    #[test]
    fn a_single_video_request_is_recognised() {
        let a = args(&["--no-warnings", "-J", "--format", "bv+ba", "--mark-watched", "--no-playlist", "--", "https://youtu.be/jNQXAC9IVRw"]);
        assert_eq!(request(&a), Some(("jNQXAC9IVRw".into(), "bv+ba".into())));
    }

    #[test]
    fn other_requests_are_not() {
        assert_eq!(request(&args(&["--version"])), None);
        assert_eq!(request(&args(&["--format", "b", "--", "https://www.youtube.com/@mkbhd"])), None);
        assert_eq!(request(&args(&["-J", "--", "https://youtu.be/jNQXAC9IVRw"])), None);
    }

    #[test]
    fn cache_names_separate_audio_choices_and_generations() {
        let initial = cache_prefix("id", b"account-a:1", None);
        for other in [cache_prefix("id", b"account-b:1", None), cache_prefix("id", b"account-a:2", None),
            cache_prefix("id", b"account-a:1", Some("dub"))] {
            assert_ne!(other, initial);
            assert!(!other.contains("account"));
        }
    }

    #[test]
    fn a_format_has_a_file_of_its_own() {
        assert_ne!(file("jNQXAC9IVRw", "best"), file("jNQXAC9IVRw", "bestvideo+bestaudio"));
        assert_eq!(file("jNQXAC9IVRw", "best"), file("jNQXAC9IVRw", "best"));
    }

    fn video(extra: &str) -> Vec<u8> {
        format!(r#"{{"id":"x","requested_formats":[{{"format_id":"1"}}]{extra}}}"#).into_bytes()
    }

    #[test]
    fn signed_audio_limits_video_cache_lifetime() {
        let data = br#"{"live_status":"not_live","duration":12,
          "url":"https://example.org/v?expire=3000",
          "requested_formats":[{"url":"https://example.org/a?x=1&expire=1170"}]}"#;
        assert_eq!(cache_lifetime(data,1000),Some(Duration::from_secs(110)));
        assert_eq!(cache_lifetime(data,1110),None);
        assert_eq!(cache_lifetime(data,1200),None);
        let unsigned = br#"{"live_status":"not_live","duration":12,"url":"https://example.org/v"}"#;
        assert_eq!(cache_lifetime(unsigned,1000),Some(TTL));
    }

    #[test]
    fn only_an_ordinary_finished_video_counts() {
        let finished = |json: &[u8]| cache_lifetime(json, 0).is_some();
        assert!(finished(&video(r#","live_status":"not_live","is_live":false,"duration":19"#)));
        // Live, upcoming, over-but-still-processing, no length, nothing to play, not even JSON.
        assert!(!finished(&video(r#","live_status":"is_live","is_live":true"#)));
        assert!(!finished(&video(r#","live_status":"is_live","is_live":false,"duration":19"#)));
        assert!(!finished(&video(r#","live_status":"is_upcoming","duration":19"#)));
        assert!(!finished(&video(r#","live_status":"post_live","duration":19"#)));
        assert!(!finished(&video(r#","live_status":"was_live","duration":19"#)));
        assert!(!finished(&video(r#","live_status":"not_live""#)));
        assert!(!finished(&video(r#","duration":19"#)));
        assert!(!finished(br#"{"live_status":"not_live","duration":19}"#));
        assert!(!finished(b"not json"));
    }

    #[cfg(unix)]
    #[test]
    fn the_script_behind_a_launcher_is_found() {
        let dir = std::env::temp_dir().join(format!("ytdl-find-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wrapped = dir.join(".yt-dlp-wrapped");
        std::fs::write(&wrapped, "#!/usr/bin/python3\nimport sys\n").unwrap();
        let wrapper = dir.join("yt-dlp");
        std::fs::write(&wrapper, format!("#!/bin/bash -e\nexport A=\"b\"\nexec -a \"$0\" \"{}\"  \"$@\"\n", wrapped.display())).unwrap();
        let old = std::env::var_os("PATH");
        // SAFETY: only this test touches PATH, and no other test reads it.
        unsafe { std::env::set_var("PATH", &dir) };
        let found = find_script();
        // The shell wrapper is followed to the python script behind it.
        assert_eq!(found, Some((PathBuf::from("/usr/bin/python3"), wrapped.clone())));
        // A script that is not text (the standalone binary) has none.
        std::fs::write(&wrapper, [0x7f, b'E', b'L', b'F', 0xff, 0xfe]).unwrap();
        assert_eq!(find_script(), None);
        if let Some(old) = old {
            unsafe { std::env::set_var("PATH", old) };
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
