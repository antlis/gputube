//! Own the experimental helper for exactly one load. The app keeps the YouTube
//! identity, only mpv sees the two private HTTP tracks.
use super::player::State;
use crate::platform::process;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, SyncSender};
use std::time::{Duration, Instant};

pub(crate) fn enabled(settings: &super::store::Settings) -> bool {
    settings
        .native_sabr
        .unwrap_or_else(|| std::env::var_os("GPUTUBE_SABR_HELPER").is_some())
}

pub(crate) fn helper() -> Option<std::path::PathBuf> {
    let path = std::env::var_os("GPUTUBE_SABR_HELPER")
        .or_else(|| std::env::var_os("GPUTUBE_BUNDLED_SABR_HELPER"))
        .map(std::path::PathBuf::from)
        .or_else(|| {
            let exe = std::env::current_exe().ok()?;
            Some(exe.with_file_name(format!("sabr-probe{}", std::env::consts::EXE_SUFFIX)))
        })?;
    (path.is_absolute() && path.is_file()).then_some(path)
}

pub(crate) enum Action {
    Waiting,
    Load,
    Playing,
    Fallback,
}

pub(crate) struct Session {
    child: Child,
    ready: async_channel::Receiver<String>,
    updates: SyncSender<(i64, f32)>,
    pub id: String,
    pub paused: bool,
    pub position: f64,
    pub source: Option<String>,
    since: Instant,
    last_good: Instant,
    pub height: u32,
}

fn edl(base: &str) -> Option<String> {
    let (port, key) = base.strip_prefix("http://127.0.0.1:")?.split_once('/')?;
    if port.parse::<u16>().ok()? == 0
        || !port.bytes().all(|b| b.is_ascii_digit())
        || key.len() != 32
        || !key.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    Some(format!("edl://{base}/v;!new_stream;{base}/a"))
}

impl Session {
    pub fn spawn(
        id: &str,
        height: u32,
        position: f64,
        paused: bool,
        wake: async_channel::Sender<()>,
    ) -> Option<Self> {
        let path = helper()?;
        if height == 0
            || id.len() != 11
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        {
            return None;
        }
        let mut cmd = Command::new(path);
        cmd.arg("--serve").arg(id).arg(height.to_string());
        Self::launch(cmd, id, height, position, paused, wake)
    }

    fn launch(
        mut cmd: Command,
        id: &str,
        height: u32,
        position: f64,
        paused: bool,
        wake: async_channel::Sender<()>,
    ) -> Option<Self> {
        process::die_with_parent(&mut cmd);
        process::no_window(&mut cmd);
        let mut child = cmd
            .stdout(Stdio::piped())
            .stdin(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut stdin = child.stdin.take()?;
        let stdout = child.stdout.take()?;
        let (tx, ready) = async_channel::bounded(1);
        let (updates, rx) = mpsc::sync_channel::<(i64, f32)>(1);
        std::thread::spawn(move || {
            let mut line = String::new();
            if BufReader::new(stdout.take(256))
                .read_line(&mut line)
                .is_ok()
                && line.ends_with('\n')
                && let Some(url) = edl(line.trim_end())
            {
                let _ = tx.try_send(url);
            }
            drop(tx);
            let _ = wake.try_send(());
        });
        std::thread::spawn(move || {
            while let Ok((ms, speed)) = rx.recv() {
                if writeln!(stdin, "{ms} {speed}").is_err() {
                    break;
                }
            }
        });
        let since = Instant::now();
        Some(Self {
            child,
            ready,
            updates,
            id: id.into(),
            paused,
            position,
            source: None,
            since,
            last_good: since,
            height,
        })
    }

    pub fn bootstrap_complete(&self) -> bool {
        self.source.is_none() && self.ready.is_closed()
    }

    pub fn update(&self, position: f64, speed: f32) {
        let _ = self.updates.try_send(((position * 1000.) as i64, speed));
    }

    pub fn poll(&mut self, state: Option<&mut State>, canonical: &str, speed: f32) -> Action {
        if !matches!(self.child.try_wait(), Ok(None)) {
            return Action::Fallback;
        }
        let Some(source) = self.source.as_ref() else {
            return match self.ready.try_recv() {
                Ok(url) => {
                    self.source = Some(url);
                    self.last_good = Instant::now();
                    self.update(self.position, speed);
                    Action::Load
                }
                Err(async_channel::TryRecvError::Empty)
                    if self.since.elapsed() < Duration::from_secs(8) =>
                {
                    Action::Waiting
                }
                _ => Action::Fallback,
            };
        };
        if let Some(s) = state.filter(|s| &s.path == source) {
            // mpv can invent a chapter for each EDL stream, using the local
            // transport URL as its title. These also suppress the chapter fetch.
            if let Some((video, audio)) = source.strip_prefix("edl://").and_then(|s| s.split_once(";!new_stream;")) {
                s.chapters.retain(|(_, title)| title != video && title != audio);
            }
            s.path = canonical.into();
            if s.error.is_some()
                || s.height.is_some_and(|h| h > self.height)
                || (s.ended && s.position + 5.0 < s.duration)
            {
                return Action::Fallback;
            }
            if s.playing && !s.idle && !s.seeking && !s.paused_for_cache {
                self.position = s.position;
                self.paused = s.paused;
                self.last_good = Instant::now();
                self.update(s.position, speed);
            }
        }
        if self.last_good.elapsed() > Duration::from_secs(8) {
            Action::Fallback
        } else {
            Action::Playing
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_loopback_capability_can_become_a_playlist() {
        let valid = "http://127.0.0.1:3210/0123456789abcdef0123456789abcdef";
        assert!(edl(valid).unwrap().ends_with("/a"));
        for bad in [
            valid.replace("3210", "0"),
            valid.replace("127.0.0.1", "example.org"),
            valid.replace("0123", ";abc"),
            format!("{valid}/v"),
        ] {
            assert!(edl(&bad).is_none());
        }
    }

    #[cfg(unix)]
    #[test]
    fn maps_only_the_active_path_and_preserves_resume_on_failure() {
        let mut cmd = Command::new("sh");
        cmd.args([
            "-c",
            "echo http://127.0.0.1:1234/0123456789abcdef0123456789abcdef; cat >/dev/null",
        ]);
        let (wake, events) = async_channel::bounded(1);
        let mut session = Session::launch(cmd, "video", 720, 5., false, wake).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while events.try_recv().is_err() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(session.bootstrap_complete());
        assert!(matches!(session.poll(None, "watch", 1.), Action::Load));
        assert!(!session.bootstrap_complete());
        let mut state = State {
            path: "previous".into(),
            position: 77.,
            playing: true,
            ..Default::default()
        };
        assert!(matches!(
            session.poll(Some(&mut state), "watch", 1.),
            Action::Playing
        ));
        assert_eq!(session.position, 5.);
        state.path = session.source.clone().unwrap();
        let base = "http://127.0.0.1:1234/0123456789abcdef0123456789abcdef";
        state.chapters = vec![(0., format!("{base}/v")), (0., format!("{base}/a")), (0., "Intro".into())];
        state.paused = true;
        assert!(matches!(
            session.poll(Some(&mut state), "watch", 1.),
            Action::Playing
        ));
        assert_eq!(state.path, "watch");
        assert_eq!(state.chapters, vec![(0., "Intro".to_string())]);
        session.child.kill().unwrap();
        session.child.wait().unwrap();
        assert!(matches!(session.poll(None, "watch", 1.), Action::Fallback));
        assert_eq!((session.position, session.paused), (77., true));
    }

    #[cfg(unix)]
    #[test]
    fn dead_helper_returns_to_direct_playback() {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "exit 1"]);
        let mut session =
            Session::launch(cmd, "test", 720, 12., true, async_channel::bounded(1).0).unwrap();
        session.child.wait().unwrap();
        assert!(matches!(session.poll(None, "url", 1.), Action::Fallback));
        assert_eq!((session.position, session.paused), (12., true));
    }
}
