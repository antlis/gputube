//! On-disk thumbnail cache (~/.cache/gputube/thumbs/<id>.jpg).

use std::io::Read;
use std::path::PathBuf;
use std::sync::{Condvar, Mutex};

/// Downloads at once: enough to fill a screen quickly, few enough that a long list doesn't
/// queue dozens of requests ahead of the rows you are looking at.
const PARALLEL: usize = 8;
static RUNNING: Mutex<usize> = Mutex::new(0);
static FREED: Condvar = Condvar::new();

pub fn path(id: &str) -> PathBuf {
    crate::backend::store::cache_dir().join("thumbs").join(format!("{id}.jpg"))
}

/// Drop thumbnails cached at the old 320x180 size once, so they are fetched again at 720p.
pub fn migrate_hq() {
    let dir = crate::backend::store::cache_dir().join("thumbs");
    let marker = dir.join(".hq720");
    if marker.exists() {
        return;
    }
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(marker, b"1");
}

pub fn download(url: &str, dest: &PathBuf) -> Result<(), String> {
    let mut running = FREED.wait_while(RUNNING.lock().unwrap(), |n| *n >= PARALLEL).unwrap();
    *running += 1;
    drop(running);
    let res = fetch(url, dest);
    *RUNNING.lock().unwrap() -= 1;
    FREED.notify_one();
    res
}

fn get(url: &str) -> Result<ureq::Response, ureq::Error> {
    match crate::backend::http::agent().get(url).call() {
        // Signed links (a video's storyboard sheets) are refused with HTTP 403 when asked through the
        // app's network route (Settings → Network, seen with the bypass route) but not directly:
        // ask directly once.
        Err(ureq::Error::Status(403, _)) => crate::backend::http::direct().get(url).call(),
        other => other,
    }
}

fn fetch(url: &str, dest: &PathBuf) -> Result<(), String> {
    let resp = match get(url) {
        Ok(resp) => resp,
        // Old videos have no 720p still: use the 16:9 320x180 one instead.
        Err(ureq::Error::Status(_, _)) if url.ends_with("/hq720.jpg") => {
            let fallback = format!("{}/mqdefault.jpg", url.trim_end_matches("/hq720.jpg"));
            get(&fallback).map_err(|e| e.to_string())?
        }
        Err(e) => return Err(e.to_string()),
    };
    let mut bytes = Vec::new();
    resp.into_reader().take(2 << 20).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    // DeArrow's thumbnail server answers "not rendered" with an empty reply (and no error).
    if bytes.is_empty() {
        return Err("no image".into());
    }
    std::fs::create_dir_all(dest.parent().unwrap()).map_err(|e| e.to_string())?;
    // Write via a temp file so a half-written jpg is never picked up by the UI.
    let tmp = dest.with_extension("part");
    std::fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    std::fs::rename(tmp, dest).map_err(|e| e.to_string())
}
