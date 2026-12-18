//! Where the programs the app runs come from. On Windows the installer puts them in `runtime/`
//! next to the exe; on Linux the AppImage no longer bundles them, so they are found on `PATH`
//! (Nix/AUR packages put them there too). Reading `PATH` and `current_exe()` is enough: launching
//! each tool to ask its version would make a slow `yt-dlp` hold up the window.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::backend::store;

#[cfg(windows)]
const SUFFIX: &str = ".exe";
#[cfg(not(windows))]
const SUFFIX: &str = "";

/// The name the OS would look for, e.g. `yt-dlp.exe` on Windows.
pub(crate) fn exe_name(name: &str) -> String {
    format!("{name}{SUFFIX}")
}

#[cfg(unix)]
fn executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn executable(_: &Path) -> bool {
    true
}

fn app_dir() -> Option<PathBuf> {
    std::env::current_exe().ok()?.parent().map(Path::to_path_buf)
}

/// A program shipped in `runtime/<name>/` beside the app. On Linux a package that ships a yt-dlp
/// can name it with `GPUTUBE_BUNDLED_YTDLP`; the rest are found through `PATH`.
fn bundled(name: &str) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let path = app_dir()?.join("runtime").join(name).join(exe_name(name));
        path.is_file().then_some(path)
    }
    #[cfg(not(windows))]
    {
        if name == "yt-dlp" {
            std::env::var_os("GPUTUBE_BUNDLED_YTDLP")
                .map(PathBuf::from)
                .filter(|p| p.is_file())
        } else {
            None
        }
    }
}

/// The yt-dlp the updater keeps in the user's data folder. It wins over the one in `runtime/`, so
/// a release-installed copy never has to be written into Program Files.
pub(crate) fn data_ytdlp() -> PathBuf {
    store::data_dir().join("bin").join(exe_name("yt-dlp"))
}

/// The yt-dlp shipped with the app, for `ytdlp_update::keep_fresh`.
pub(crate) fn bundled_ytdlp() -> Option<PathBuf> {
    bundled("yt-dlp")
}

/// Find `name` in `path` as something the OS would run.
fn in_path(path: &OsStr, name: &str) -> Option<PathBuf> {
    for dir in std::env::split_paths(path) {
        let direct = dir.join(exe_name(name));
        if direct.is_file() && executable(&direct) {
            return Some(direct);
        }
        #[cfg(windows)]
        {
            let exts = std::env::var_os("PATHEXT").unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD".into());
            for ext in exts.to_string_lossy().split(';') {
                let ext = ext.trim();
                if ext.is_empty() {
                    continue;
                }
                let candidate = dir.join(format!("{name}{ext}"));
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

/// Where `name` actually lives. Windows prefers our private copies; Linux leaves the order to
/// AppRun's `PATH` (yours, then the data folder, then the AppImage's fallbacks).
#[cfg(windows)]
fn resolve(name: &str) -> Option<PathBuf> {
    if name == "yt-dlp" {
        let copy = data_ytdlp();
        if copy.is_file() {
            return Some(copy);
        }
    }
    bundled(name).or_else(|| in_path(&std::env::var_os("PATH").unwrap_or_default(), name))
}

#[cfg(not(windows))]
fn resolve(name: &str) -> Option<PathBuf> {
    in_path(&std::env::var_os("PATH").unwrap_or_default(), name)
}

/// `PATH` for a child process, with our private folders first. mpv's yt-dlp hook looks up
/// `yt-dlp` by name, and yt-dlp looks up `ffmpeg`/`deno` the same way, so they all get the copies
/// that came with the app. The user's `PATH` stays behind them.
#[cfg(windows)]
fn child_path() -> Option<OsString> {
    let mut dirs = vec![store::data_dir().join("bin")];
    for name in ["yt-dlp", "ffmpeg", "deno", "mpv"] {
        if let Some(dir) = bundled(name).and_then(|p| p.parent().map(Path::to_path_buf)) {
            dirs.push(dir);
        }
    }
    let old = std::env::var_os("PATH").unwrap_or_default();
    dirs.extend(std::env::split_paths(&old));
    std::env::join_paths(dirs).ok()
}

#[cfg(not(windows))]
fn child_path() -> Option<OsString> {
    None
}

fn command(name: &str) -> Command {
    let mut cmd = match resolve(name) {
        Some(path) => Command::new(path),
        None => Command::new(exe_name(name)),
    };
    if let Some(path) = child_path() {
        cmd.env("PATH", path);
    }
    crate::platform::process::no_window(&mut cmd);
    cmd
}

pub(crate) fn ytdlp() -> Command {
    command("yt-dlp")
}

pub(crate) fn mpv() -> Command {
    command("mpv")
}

/// Lines to show at startup, empty when everything needed is there. An installed copy counts as
/// found on every platform.
pub(crate) fn missing() -> Vec<String> {
    let mut out = Vec::new();
    if resolve("yt-dlp").is_none() {
        out.push("yt-dlp not found — install it and put it on PATH (Windows: winget install yt-dlp.yt-dlp).".into());
    }
    if cfg!(windows) && resolve("mpv").is_none() {
        out.push("mpv not found — install it and put it on PATH.".into());
    }
    if resolve("deno").is_none() {
        out.push("Optional: deno not found — some videos need it for YouTube's JavaScript challenges.".into());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_only_runnable_tools_on_path() {
        let root = std::env::temp_dir().join(format!("gputube-tools-{}", std::process::id()));
        let dir = root.join("bin");
        std::fs::create_dir_all(&dir).unwrap();
        let path = std::env::join_paths([&dir]).unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let file = dir.join("tool");
            std::fs::write(&file, "").unwrap();
            assert!(in_path(&path, "tool").is_none(), "a plain file is not a program");
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
            assert!(in_path(&path, "tool").is_some());
        }
        #[cfg(windows)]
        {
            std::fs::write(dir.join("tool.exe"), "").unwrap();
            assert!(in_path(&path, "tool").is_some());
        }
        assert!(in_path(&path, "absent").is_none());
        std::fs::remove_dir_all(root).unwrap();
    }
}
