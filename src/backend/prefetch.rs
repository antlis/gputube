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
//! 2. Any other single-video request is tried with the HLS and DASH manifests skipped (they only
//!    repeat the formats the page lists, and cost half a second). That answer is used only when it
//!    is plainly an ordinary finished video; a live stream, a premiere, anything odd or any
//!    failure is run again, exactly as asked.
//! 3. The run goes to the helper (`ytdl_helper.py`: yt-dlp already loaded, one fork per request)
//!    when it is up, else to the real yt-dlp.

use std::fs::File;
#[cfg(unix)]
use std::io::{Read, Seek, SeekFrom, Write};
#[cfg(unix)]
use std::os::fd::{AsFd, AsRawFd};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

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

fn dir() -> PathBuf {
    store::cache_dir().join("ytdl")
}

fn file(id: &str, format: &str) -> PathBuf {
    // FNV-1a: the format selector is part of the answer, and not fit for a file name.
    let hash = format.bytes().fold(0x811c9dc5u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193));
    dir().join(format!("{id}-{hash:08x}.json"))
}

/// The newest answer kept for the video `id`, whatever its format: for what it says besides the
/// links to play (see `storyboard`). Not checked for age: nothing is played from it.
pub(crate) fn kept_answer(id: &str) -> Option<Vec<u8>> {
    let prefix = format!("{id}-");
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
    path.metadata().and_then(|m| m.modified()).ok().and_then(|t| SystemTime::now().duration_since(t).ok()).is_some_and(|age| age < TTL)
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
    // Settings → Network: through the app's proxy.
    if let Some(proxy) = crate::backend::proxy::url() {
        cmd.args(["--proxy", &proxy]);
    }
    cmd
}

/// Resolve `id` as mpv's yt-dlp hook would for `format` (the flags are the ones it passes, minus
/// the watched ping) and keep the answer. Blocking: run it on a background thread.
pub fn fetch(_cfg: &Config, id: &str, format: &str) -> Result<(), String> {
    let path = file(id, format);
    if fresh(&path) {
        return Ok(());
    }
    // Ordinary videos come from YouTube's own player API without starting yt-dlp; anything
    // unusual falls through to the shim/yt-dlp below.
    if let Some(json) = crate::backend::stream::resolve(id, format) {
        keep(&path, &json);
        return Ok(());
    }
    // The shim keeps the answer itself when it is one worth keeping.
    let out = ytdlp()
        .args(["--no-update", "--no-warnings", "-J", "--flat-playlist", "--sub-format", "ass/srt/best", "--format", format])
        .args(["--sub-langs", "all", "--write-srt", "--no-playlist"])
        .arg("--")
        .arg(format!("https://www.youtube.com/watch?v={id}"))
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("yt-dlp: {e}"))?;
    if !out.status.success() || out.stdout.is_empty() {
        return Err(yt::short_error(&String::from_utf8_lossy(&out.stderr)));
    }
    keep(&path, &out.stdout);
    Ok(())
}

/// Keep an answer, if it is for a video that is not live (a live stream's links are only good
/// for what is on now). Whole before it has its name: mpv may ask at any moment.
fn keep(path: &Path, json: &[u8]) {
    if !finished(json) {
        return;
    }
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    if std::fs::create_dir_all(dir()).is_ok() && std::fs::write(&tmp, json).and_then(|()| std::fs::rename(&tmp, path)).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// An ordinary finished video: not live, not upcoming, with a length and streams to play.
fn finished(json: &[u8]) -> bool {
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(json) else { return false };
    v["live_status"].as_str() == Some("not_live")
        && v["is_live"].as_bool() != Some(true)
        && v["duration"].as_f64().is_some_and(|d| d > 0.)
        && (v["requested_formats"].as_array().is_some_and(|f| !f.is_empty()) || v["url"].as_str().is_some())
}

/// The network route the kept answers were looked up through changed (Settings → Network): drop
/// them all. Their stream links carry the address they were asked from (`ip=`), and the video
/// servers refuse them from any other, e.g. links from with a VPN once it is off. `route` is
/// remembered next to them, so a change between runs counts too.
pub fn network_changed(route: &str) {
    let mark = dir().join("network");
    if std::fs::read_to_string(&mark).ok().as_deref() == Some(route) {
        return;
    }
    for entry in std::fs::read_dir(dir()).into_iter().flatten().flatten() {
        if entry.path().extension().is_some_and(|e| e == "json") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    let _ = std::fs::create_dir_all(dir());
    let _ = std::fs::write(mark, route);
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
        if !fresh(&entry.path()) {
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

/// The single-video lookup tried first, with the manifests skipped; its answer if it is an
/// ordinary finished video (see `finished`), else None and the caller runs the real request.
#[cfg(unix)]
fn quick(args: &[String]) -> Option<Vec<u8>> {
    let nothing = File::options().write(true).open("/dev/null").ok()?;
    let mut tried = vec!["--extractor-args".to_string(), "youtube:skip=hls,dash".to_string()];
    tried.extend_from_slice(args);
    match captured(&tried, &nothing)? {
        (0, json) => finished(&json).then_some(json),
        _ => None,
    }
}

/// `run`, its output kept instead of printed: the exit code and the output.
#[cfg(unix)]
fn captured(args: &[String], err: &File) -> Option<(i32, Vec<u8>)> {
    std::fs::create_dir_all(dir()).ok()?;
    let path = dir().join(format!("quick-{}-{:x}", std::process::id(), SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).ok()?.as_nanos()));
    let mut capture = File::options().read(true).write(true).create_new(true).open(&path).ok()?;
    let _ = std::fs::remove_file(&path);
    let code = run(args, &capture, err);
    let mut out = Vec::new();
    // The run wrote through the same open file: read it from the start.
    capture.seek(SeekFrom::Start(0)).ok()?;
    capture.read_to_end(&mut out).ok()?;
    Some((code, out))
}

/// An answer as mpv gets it: with `RELAY_ENV` set, its links to YouTube's servers as http://, for
/// the app's proxy to fetch (see `proxy::relay_url`).
fn for_mpv(json: Vec<u8>) -> Vec<u8> {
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

/// Be mpv's yt-dlp (or the app's): see the module docs.
#[cfg(unix)]
pub fn run_shim() -> ! {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let stdout = File::from(std::io::stdout().as_fd().try_clone_to_owned().expect("stdout"));
    let stderr = err_file();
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
    // One lookup of a video at a time: a click while it is being looked up ahead waits for that
    // answer instead of starting a second lookup that takes as long again.
    let _turn = ask.as_ref().and_then(|(id, format)| wait_turn(&file(id, format)));
    let mut json = ask.as_ref().map(|(id, format)| file(id, format)).filter(|p| fresh(p)).and_then(|p| std::fs::read(p).ok());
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
        if std::env::var_os(RELAY_ENV).is_none() {
            if let Some(fast) = crate::backend::stream::resolve(id, format) {
                keep(&file(id, format), &fast);
                log("fast lookup");
                json = Some(fast);
            }
        }
        if json.is_none() {
            json = quick(&fast);
            if let Some(json) = &json {
                keep(&file(id, format), json);
                log("quick lookup");
            }
        }
    }
    if let Some(json) = json {
        // mpv closed the pipe: nobody wants an answer, and yt-dlp must not run a second time.
        done(if (&stdout).write_all(&for_mpv(json)).is_ok() { 0 } else { 1 });
    }
    // Links for the app's proxy: the answer is rewritten before mpv gets it.
    if std::env::var_os(RELAY_ENV).is_some() {
        let mut answer = captured(&fast, &stderr);
        if answer.as_ref().is_none_or(|(code, _)| *code != 0) && jar.is_some() && ask.is_some() {
            answer = captured(&args, &stderr);
        }
        let (code, json) = answer.unwrap_or((1, Vec::new()));
        log("full lookup");
        done(if (&stdout).write_all(&for_mpv(json)).is_ok() { code } else { 1 });
    }
    // Everything else, and a single video that is not the ordinary kind (live, premiere, odd):
    // exactly what was asked.
    let mut code = run(&fast, &stdout, &stderr);
    // Kept cookies YouTube no longer takes: once more with the browser's own. Only for a single
    // video, whose failed run printed nothing (a list may have printed half of itself).
    if code != 0 && jar.is_some() {
        if ask.is_some() {
            code = run(&args, &stdout, &stderr);
            // The browser's own cookies worked: the kept ones were the problem.
            if code == 0 {
                crate::backend::account::forget_kept();
            }
        } else {
            // Not rerun (it may have printed half a list), but the next run shouldn't use them.
            crate::backend::account::forget_kept();
        }
    }
    if code == 127 {
        eprintln!("gputube: cannot run yt-dlp");
    }
    log("full lookup");
    done(code)
}

/// mpv's yt-dlp on Windows: a kept answer when the app looked this video up already, else yt-dlp
/// itself. The helper and the quick lookup are Unix-only (they pass file descriptors around).
#[cfg(windows)]
pub fn run_shim() -> ! {
    use std::io::Write as _;
    let args: Vec<String> = std::env::args().skip(1).collect();
    let ask = request(&args);
    let mut json = ask.as_ref().map(|(id, format)| file(id, format)).filter(|p| fresh(p)).and_then(|p| std::fs::read(p).ok());
    if json.is_none() && std::env::var_os(RELAY_ENV).is_none() {
        if let Some((id, format)) = &ask {
            if let Some(fast) = crate::backend::stream::resolve(id, format) {
                keep(&file(id, format), &fast);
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
    let code = tools::ytdlp()
        .args(args)
        .status()
        .map_or(127, |status| status.code().unwrap_or(1));
    std::process::exit(code)
}

/// Wait (up to 15 s) until no other lookup of the video whose answer goes to `answer` runs, and
/// hold off others until the returned lock file is closed (this process ends).
fn wait_turn(answer: &Path) -> Option<File> {
    std::fs::create_dir_all(dir()).ok()?;
    let lock = File::options().create(true).truncate(false).write(true).open(answer.with_extension("lock")).ok()?;
    let start = std::time::Instant::now();
    while !platform::fs::try_lock_exclusive(&lock) {
        if start.elapsed() > Duration::from_secs(15) {
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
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

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|a| a.to_string()).collect()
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
    fn a_format_has_a_file_of_its_own() {
        assert_ne!(file("jNQXAC9IVRw", "best"), file("jNQXAC9IVRw", "bestvideo+bestaudio"));
        assert_eq!(file("jNQXAC9IVRw", "best"), file("jNQXAC9IVRw", "best"));
    }

    fn video(extra: &str) -> Vec<u8> {
        format!(r#"{{"id":"x","requested_formats":[{{"format_id":"1"}}]{extra}}}"#).into_bytes()
    }

    #[test]
    fn only_an_ordinary_finished_video_counts() {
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
