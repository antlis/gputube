//! Config (~/.config/gputube/config.toml) and local watch history (~/.local/share/gputube/history.json).

use crate::backend::auth::Auth;
use crate::backend::yt::{Group, Video};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, mpsc};

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Config {
    /// Passed to yt-dlp `--cookies-from-browser`, e.g. "firefox" or "firefox:/path/to/profile".
    pub cookies_from_browser: Option<String>,
    /// Netscape cookies.txt, passed to yt-dlp `--cookies`.
    pub cookies_file: Option<String>,
    /// Where the login actually comes from: config.toml's two fields above, or auth.json
    /// written by the Connect panel. Resolved in `load`, never read from config.toml itself.
    #[serde(skip)]
    pub auth: Auth,
    /// Places to send the playing video to: `[cast.<name>]` tables with a `command`.
    #[serde(default)]
    pub cast: std::collections::BTreeMap<String, CastTarget>,
}

/// A cast target: either a `url` (+ `token`) of a receiver that speaks the tg-mpv-bot remote API,
/// which the app then also controls, or a `command` to run with `{url}`, `{start}`, `{id}` and
/// `{title}` filled in (see `cast.rs`).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct CastTarget {
    pub command: Vec<String>,
    pub url: Option<String>,
    pub token: Option<String>,
}

impl Config {
    pub fn load() -> Self {
        let path = config_dir().join("config.toml");
        let mut cfg: Self = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| toml::from_str(&s).map_err(|e| eprintln!("{}: {e}", path.display())).ok())
            .unwrap_or_default();
        cfg.auth = Auth::resolve(cfg.cookies_file.clone(), cfg.cookies_from_browser.clone());
        cfg
    }

    pub fn cookie_args(&self) -> Vec<String> {
        self.auth.cookie_args()
    }

    pub fn has_auth(&self) -> bool {
        !self.auth.is_none()
    }

    /// Comment posting and reactions need the WEB session's cookie/SAPISID login;
    /// the TV device sign-in cannot call those InnerTube endpoints.
    pub fn has_cookie_auth(&self) -> bool {
        matches!(self.auth, Auth::Browser(_) | Auth::CookiesFile(_))
            || (cfg!(debug_assertions) && std::env::var_os("GPUTUBE_COMMENTS_COOKIE_FIXTURE").is_some())
    }
}

/// The app was called jtube, then unbloated-youtube, then UnbloatedTube: move the newest old
/// folders over once so settings, login config, history, downloads and caches survive the renames.
pub fn migrate_old_dirs() {
    for base in [dirs::config_dir(), dirs::data_dir(), dirs::cache_dir()].into_iter().flatten() {
        let new = base.join("gputube");
        for old in ["unbloatedtube", "unbloated-youtube", "jtube"].map(|name| base.join(name)) {
            if old.is_dir() && !new.exists() {
                let _ = std::fs::rename(old, &new);
            }
        }
    }
    if let Some(dir) = crate::platform::paths::session_dir() {
        let (old, new) = (dir.join("unbloatedtube-cookies.txt"), dir.join("gputube-cookies.txt"));
        if old.is_file() && !new.exists() {
            let _ = std::fs::rename(old, new);
        }
    }
}

pub fn config_dir() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("gputube")
}

/// Comment out config.toml's login lines (everything else in the file, including other
/// comments, is left untouched; uncomment to log back in). Ok(false) = no login lines.
pub fn disable_login_in_config() -> Result<bool, String> {
    let path = config_dir().join("config.toml");
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut changed = false;
    let mut out = text
        .lines()
        .map(|line| {
            let key = line.trim_start().split('=').next().unwrap_or("").trim();
            if key == "cookies_from_browser" || key == "cookies_file" {
                changed = true;
                format!("# {line}")
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    if changed {
        if text.ends_with('\n') {
            out.push('\n');
        }
        std::fs::write(&path, out).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(changed)
}

pub fn data_dir() -> PathBuf {
    dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join("gputube")
}

pub fn cache_dir() -> PathBuf {
    dirs::cache_dir().unwrap_or_else(|| PathBuf::from(".")).join("gputube")
}

static WRITE_LOCK: Mutex<()> = Mutex::new(());
static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Write through a temp file in the same directory and rename, so a crash or a concurrent
/// reader never sees half-written JSON.
pub(super) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("data");
    let tmp = parent.join(format!(".{name}.{}.{}.tmp", std::process::id(), TMP_COUNTER.fetch_add(1, Ordering::Relaxed)));
    let write = || -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, path)?;
        if let Ok(dir) = std::fs::File::open(parent) {
            let _ = dir.sync_all();
        }
        Ok(())
    };
    let res = {
        let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        write()
    };
    if let Err(e) = res {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("{}: {e}", path.display()));
    }
    Ok(())
}

struct WriteJob {
    run: Box<dyn FnOnce() -> Result<(), String> + Send>,
    reply: Option<mpsc::Sender<Result<(), String>>>,
}

fn writer() -> Result<&'static mpsc::Sender<WriteJob>, String> {
    static WRITER: OnceLock<Result<mpsc::Sender<WriteJob>, String>> = OnceLock::new();
    WRITER
        .get_or_init(|| {
            let (tx, rx) = mpsc::channel::<WriteJob>();
            std::thread::Builder::new()
                .name("gputube-store".into())
                .spawn(move || {
                    for job in rx {
                        let res = (job.run)();
                        if let Some(reply) = job.reply {
                            let _ = reply.send(res);
                        }
                    }
                })
                .map(|_| tx)
                .map_err(|e| format!("store writer thread failed: {e}"))
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// Serialize `value` and write it on the background store writer, in call order; the receiver
/// delivers the result. Keeps rendering and input handlers off the disk.
pub fn save_data_queued<T: Serialize + Send + 'static>(name: &str, value: T) -> mpsc::Receiver<Result<(), String>> {
    let (reply, rx) = mpsc::channel();
    let name = name.to_string();
    let job = WriteJob {
        run: Box::new(move || {
            let bytes = serde_json::to_vec(&value).map_err(|e| format!("{name}.json: {e}"))?;
            write_atomic(&data_dir().join(format!("{name}.json")), &bytes)
        }),
        reply: Some(reply),
    };
    match writer() {
        Ok(tx) => {
            if let Err(e) = tx.send(job) {
                if let Some(reply) = e.0.reply {
                    let _ = reply.send(Err("store writer stopped".into()));
                }
            }
        }
        Err(e) => {
            if let Some(reply) = job.reply {
                let _ = reply.send(Err(e));
            }
        }
    }
    rx
}

/// Persist settings on the background store writer, in call order, without blocking a click.
pub fn save_settings_queued(settings: Settings) {
    let job = WriteJob {
        run: Box::new(move || {
            let bytes = serde_json::to_vec_pretty(&settings).map_err(|e| format!("settings.json: {e}"))?;
            write_atomic(&Settings::path(), &bytes)
        }),
        reply: None,
    };
    match writer() {
        Ok(tx) => {
            if let Err(_e) = tx.send(job) {
                eprintln!("gputube: settings writer stopped");
            }
        }
        Err(e) => eprintln!("gputube: {e}"),
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Watched {
    pub video: Video,
    /// Seconds into the video where playback stopped.
    pub position: f64,
    /// Watched to the end.
    #[serde(default)]
    pub finished: bool,
    /// Unix time of the last play (local history timestamps; 0 when unknown).
    #[serde(default)]
    pub watched_at: u64,
}

/// Most recent first.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct History {
    pub items: Vec<Watched>,
    #[serde(skip)]
    position_dirty: bool,
}

impl History {
    fn path() -> PathBuf {
        data_dir().join("history.json")
    }

    pub fn load() -> Self {
        let mut history: Self = std::fs::read(Self::path())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        // Local entries have no YouTube day; older saves copied the (now stale) day from the
        // row they were played from.
        for watched in &mut history.items {
            watched.video.watched = None;
        }
        // Sponsored feed tiles used to be saved with their 16-character ad id; those cannot play.
        history.items.retain(|w| w.video.id.len() == 11);
        history
    }

    pub fn save(&mut self) {
        if let Ok(json) = serde_json::to_vec(self) {
            if std::fs::write(Self::path(), json).is_ok() {
                self.position_dirty = false;
            }
        }
    }

    /// Keep the periodic checkpoint, including a final change just before pause.
    pub fn save_progress(&mut self) {
        if self.position_dirty {
            self.save();
        }
    }

    pub fn last(&self) -> Option<&Watched> {
        self.items.first()
    }

    pub fn position(&self, id: &str) -> f64 {
        // A live stream's position is the current HLS timeline (tens of thousands of seconds
        // and moving); resuming it later would seek to an old, unavailable timestamp.
        self.items.iter().find(|w| w.video.id == id && !w.video.live).map_or(0.0, |w| w.position)
    }

    /// Move `video` to the top, keeping a known resume position.
    pub fn touch(&mut self, video: &Video) {
        let position = self.position(&video.id);
        self.items.retain(|w| w.video.id != video.id);
        let finished = self.is_finished(&video.id);
        let mut video = video.clone();
        // A local entry is not a YouTube history row: its day would go stale ("Today").
        video.watched = None;
        let watched_at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        self.items.insert(0, Watched { video, position, finished, watched_at });
        self.items.truncate(1000);
    }

    /// Fill in the channel of an entry that came without one (Shorts in YouTube's history).
    pub fn set_channel(&mut self, id: &str, name: &str, url: &str) {
        if let Some(w) = self.items.iter_mut().find(|w| w.video.id == id && w.video.channel_url.is_none()) {
            w.video.channel = Some(name.to_string());
            w.video.channel_url = Some(url.to_string());
        }
    }

    pub fn set_position(&mut self, id: &str, position: f64, finished: bool) {
        if let Some(w) = self.items.iter_mut().find(|w| w.video.id == id) {
            let (position, finished) = if w.video.live {
                (0., false)
            } else {
                (position, finished || (w.finished && position < 30.))
            };
            self.position_dirty |= w.position != position || w.finished != finished;
            w.position = position;
            w.finished = finished;
        }
    }

    pub fn is_finished(&self, id: &str) -> bool {
        self.items.iter().any(|w| w.video.id == id && w.finished)
    }
}

/// Channels subscribed on this device, kept apart from the account's YouTube subscriptions.
pub fn local_subscriptions() -> Vec<Group> {
    load_data("local_subscriptions").unwrap_or_default()
}

/// One playlist saved on this device.
#[derive(Clone, Serialize, Deserialize)]
pub struct LocalPlaylist {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub videos: Vec<Video>,
}

/// Playlists kept on this device, including the built-in "Watch later" (id `WL`).
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct LocalPlaylists {
    #[serde(default)]
    pub playlists: Vec<LocalPlaylist>,
    #[serde(default)]
    pub next_id: u64,
}

impl LocalPlaylists {
    pub fn load() -> Self {
        let mut lists: Self = load_data("local_playlists").unwrap_or_default();
        lists.ensure_watch_later();
        lists
    }

    pub(crate) fn ensure_watch_later(&mut self) {
        if !self.playlists.iter().any(|p| p.id == "WL") {
            self.playlists.insert(0, LocalPlaylist { id: "WL".into(), title: "Watch later".into(), videos: Vec::new() });
        }
    }

    pub fn groups(&self) -> Vec<Group> {
        self.playlists
            .iter()
            .map(|p| Group {
                id: p.id.clone(),
                title: p.title.clone(),
                url: format!(":local:{}", p.id),
                thumb: p.videos.first().map(|v| v.thumb_url()),
                subscribers: None,
                privacy: None,
            })
            .collect()
    }

    pub fn get(&self, id: &str) -> Option<&LocalPlaylist> {
        self.playlists.iter().find(|p| p.id == id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut LocalPlaylist> {
        self.playlists.iter_mut().find(|p| p.id == id)
    }

    /// Make a new empty playlist and return its id.
    pub fn create(&mut self, title: &str) -> String {
        let id = loop {
            self.next_id += 1;
            let id = format!("local-{}", self.next_id);
            if self.get(&id).is_none() {
                break id;
            }
        };
        self.playlists.push(LocalPlaylist { id: id.clone(), title: title.into(), videos: Vec::new() });
        id
    }

    pub fn rename(&mut self, id: &str, title: &str) -> bool {
        if id == "WL" {
            return false;
        }
        match self.get_mut(id) {
            Some(p) => {
                p.title = title.into();
                true
            }
            None => false,
        }
    }

    pub fn delete(&mut self, id: &str) -> bool {
        if id == "WL" {
            return false;
        }
        let before = self.playlists.len();
        self.playlists.retain(|p| p.id != id);
        self.playlists.len() != before
    }

    /// Add `video` to a playlist; false if the playlist is missing or already holds it.
    pub fn add(&mut self, id: &str, video: &Video) -> bool {
        let Some(p) = self.get_mut(id) else { return false };
        if p.videos.iter().any(|v| v.id == video.id) {
            return false;
        }
        // Watch later puts the newest first, like YouTube's Watch later.
        if id == "WL" {
            p.videos.insert(0, video.clone());
        } else {
            p.videos.push(video.clone());
        }
        true
    }

    pub fn remove(&mut self, id: &str, video_id: &str) -> bool {
        let Some(p) = self.get_mut(id) else { return false };
        let before = p.videos.len();
        p.videos.retain(|v| v.id != video_id);
        p.videos.len() != before
    }

    pub fn watch_later(&self) -> Vec<Video> {
        self.get("WL").map(|p| p.videos.clone()).unwrap_or_default()
    }
}

/// A video removed from Recommended, kept with enough metadata to show in Settings.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub(crate) struct HiddenRecommendation {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub channel: Option<String>,
}

/// A channel blocked from Recommended. Both name and URL are kept because YouTube feeds
/// sometimes omit one; matching either one keeps the block effective across sources.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub(crate) struct BlockedRecommendationChannel {
    pub name: String,
    #[serde(default)]
    pub url: Option<String>,
}

/// Locally hidden recommendation videos and blocked recommendation channels.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct RecommendationFilters {
    pub hidden_videos: Vec<HiddenRecommendation>,
    pub blocked_channels: Vec<BlockedRecommendationChannel>,
    /// Channel display name → canonical channel key seen this session; `None` means ambiguous.
    #[serde(skip)]
    channel_aliases: RefCell<HashMap<String, Option<String>>>,
}

/// An edit made while persisted recommendation filters were still loading.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum RecommendationFilterOp {
    HideVideo(HiddenRecommendation),
    RestoreVideo(String),
    ClearHiddenVideos,
    BlockChannel(BlockedRecommendationChannel),
    UnblockChannel(BlockedRecommendationChannel),
    ClearBlockedChannels,
}

/// Canonical channel page key (channel id, handle, or legacy path) without host,
/// query, or tab suffix. Returns `None` for non-YouTube or unparseable URLs.
fn channel_url_key(url: Option<&str>) -> Option<String> {
    let parsed = url::Url::parse(url?.trim()).ok()?;
    let host = parsed.host_str()?.trim_start_matches("www.").trim_start_matches("m.");
    if host != "youtube.com" {
        return None;
    }
    let mut path = parsed.path().trim_end_matches('/').to_string();
    for suffix in ["/videos", "/shorts", "/streams"] {
        if let Some(stripped) = path.strip_suffix(suffix) {
            path = stripped.to_string();
            break;
        }
    }
    let path = path.trim_end_matches('/');
    if let Some(rest) = path.strip_prefix("/channel/") {
        let id = rest.split('/').next().filter(|id| !id.is_empty())?;
        return Some(format!("channel:{id}"));
    }
    for prefix in ["/@", "/c/", "/user/"] {
        if let Some(rest) = path.strip_prefix(prefix) {
            let segment = rest.split('/').next().filter(|s| !s.is_empty())?;
            return Some(format!("{prefix}{segment}").to_lowercase());
        }
    }
    None
}

fn channel_name_key(name: &str) -> Option<String> {
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_lowercase())
}

impl RecommendationFilters {
    fn learn_channel(&self, name: &str, key: &str) {
        let Some(name) = channel_name_key(name) else { return };
        let mut aliases = self.channel_aliases.borrow_mut();
        let entry = aliases.entry(name).or_insert_with(|| Some(key.to_string()));
        if entry.as_deref().is_some_and(|known| known != key) {
            *entry = None;
        }
    }

    /// Resolve a missing channel URL by a previously observed identity for this display name.
    /// If only blocked records provide the identity, require all matching records to agree.
    fn inferred_channel_key(&self, name: &str) -> Option<String> {
        let normalized = channel_name_key(name)?;
        let observed = self.channel_aliases.borrow().get(&normalized).cloned();
        if matches!(observed, Some(None)) {
            return None;
        }
        let mut keys: Vec<String> = self
            .blocked_channels
            .iter()
            .filter(|blocked| channel_name_key(&blocked.name).as_deref() == Some(normalized.as_str()))
            .filter_map(|blocked| channel_url_key(blocked.url.as_deref()))
            .collect();
        if let Some(Some(known)) = observed {
            keys.push(known);
        }
        keys.sort_unstable();
        keys.dedup();
        (keys.len() == 1).then(|| keys.pop().unwrap())
    }
    pub(crate) fn load() -> Self {
        load_data("recommendation_filters").unwrap_or_default()
    }

    /// Replace with persisted filters, then replay edits made while loading in order so removals
    /// and undos are not reverted by the loaded file.
    pub(crate) fn merge_loaded(&mut self, loaded: Self, ops: &[RecommendationFilterOp]) {
        let aliases = self.channel_aliases.borrow().clone();
        *self = loaded;
        for (name, key) in aliases {
            match key {
                Some(key) => self.learn_channel(&name, &key),
                None => {
                    self.channel_aliases.borrow_mut().insert(name, None);
                }
            }
        }
        for op in ops {
            self.apply_op(op);
        }
    }

    fn apply_op(&mut self, op: &RecommendationFilterOp) {
        match op {
            RecommendationFilterOp::HideVideo(record) => {
                if !self.video_hidden(&record.id) {
                    self.hidden_videos.insert(0, record.clone());
                }
            }
            RecommendationFilterOp::RestoreVideo(id) => {
                self.restore_video(id);
            }
            RecommendationFilterOp::ClearHiddenVideos => {
                self.clear_hidden_videos();
            }
            RecommendationFilterOp::BlockChannel(record) => {
                if !self.blocked_channels.contains(record) {
                    self.blocked_channels.insert(0, record.clone());
                }
            }
            RecommendationFilterOp::UnblockChannel(record) => {
                self.unblock_channel(record);
            }
            RecommendationFilterOp::ClearBlockedChannels => {
                self.clear_blocked_channels();
            }
        }
    }

    /// Persist through the shared store writer so UI handlers never block and edits apply in order.
    pub(crate) fn save(&self) {
        let _ = save_data_queued("recommendation_filters", self.clone());
    }

    pub(crate) fn video_hidden(&self, id: &str) -> bool {
        self.hidden_videos.iter().any(|v| v.id == id)
    }

    pub(crate) fn channel_blocked(&self, video: &Video) -> bool {
        let url = channel_url_key(video.channel_url.as_deref());
        let name = video.channel.as_deref().map(str::trim).filter(|name| !name.is_empty());
        if let (Some(name), Some(url)) = (name, url.as_deref()) {
            self.learn_channel(name, url);
        }
        let inferred = if url.is_none() { name.and_then(|name| self.inferred_channel_key(name)) } else { None };
        self.blocked_channels.iter().any(|blocked| {
            let blocked_url = channel_url_key(blocked.url.as_deref());
            match (url.as_deref(), blocked_url.as_deref()) {
                (Some(video), Some(blocked)) => video == blocked,
                // Incomplete metadata can still match a blocked URL when the channel name maps to one identity.
                (None, Some(blocked)) => inferred.as_deref() == Some(blocked),
                // Legacy records without a URL can only be matched by name.
                (_, None) => name.is_some_and(|name| blocked.name.trim().eq_ignore_ascii_case(name)),
            }
        })
    }

    pub(crate) fn hides(&self, video: &Video) -> bool {
        self.video_hidden(&video.id) || self.channel_blocked(video)
    }

    pub(crate) fn hide_video(&mut self, video: &Video) -> Option<HiddenRecommendation> {
        if self.video_hidden(&video.id) {
            return None;
        }
        let record = HiddenRecommendation {
            id: video.id.clone(),
            title: video.title.clone(),
            channel: video.channel.clone(),
        };
        self.hidden_videos.insert(0, record.clone());
        Some(record)
    }

    pub(crate) fn restore_video(&mut self, id: &str) -> bool {
        let before = self.hidden_videos.len();
        self.hidden_videos.retain(|v| v.id != id);
        self.hidden_videos.len() != before
    }

    pub(crate) fn clear_hidden_videos(&mut self) -> bool {
        let had = !self.hidden_videos.is_empty();
        self.hidden_videos.clear();
        had
    }

    pub(crate) fn block_channel(&mut self, video: &Video) -> Option<BlockedRecommendationChannel> {
        if self.channel_blocked(video) {
            return None;
        }
        let name = video.channel.as_deref().map(str::trim).filter(|name| !name.is_empty()).map(str::to_string)
            .or_else(|| video.channel_url.clone())?;
        let record = BlockedRecommendationChannel { name, url: video.channel_url.clone() };
        self.blocked_channels.insert(0, record.clone());
        Some(record)
    }

    pub(crate) fn unblock_channel(&mut self, channel: &BlockedRecommendationChannel) -> bool {
        let before = self.blocked_channels.len();
        self.blocked_channels.retain(|c| c != channel);
        self.blocked_channels.len() != before
    }

    pub(crate) fn clear_blocked_channels(&mut self) -> bool {
        let had = !self.blocked_channels.is_empty();
        self.blocked_channels.clear();
        had
    }
}

/// Small app state kept in the data dir (e.g. the Up next queue).
/// Read a JSON data file. If the file exists but cannot be parsed, keep a copy beside it so
/// the next save cannot destroy the user's data.
fn load_data_file<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let bytes = std::fs::read(path).ok()?;
    match serde_json::from_slice(&bytes) {
        Ok(value) => Some(value),
        Err(e) => {
            let mut backup = path.with_extension("json.bak");
            let mut n = 1;
            while backup.exists() {
                backup = path.with_extension(format!("json.bak.{n}"));
                n += 1;
            }
            match std::fs::copy(path, &backup) {
                Ok(_) => eprintln!("gputube: could not read {} ({e}); saved a copy as {}", path.display(), backup.display()),
                Err(copy_err) => eprintln!("gputube: could not read {} ({e}), and could not back it up: {copy_err}", path.display()),
            }
            None
        }
    }
}

pub fn load_data<T: DeserializeOwned>(name: &str) -> Option<T> {
    load_data_file(&data_dir().join(format!("{name}.json")))
}

pub fn save_data<T: Serialize>(name: &str, value: &T) -> Result<(), String> {
    let bytes = serde_json::to_vec(value).map_err(|e| format!("{name}.json: {e}"))?;
    std::fs::write(data_dir().join(format!("{name}.json")), bytes).map_err(|e| format!("{name}.json: {e}"))
}

fn list_path(key: &str) -> PathBuf {
    cache_dir().join("lists").join(format!("{key}.json"))
}

/// Last complete copy of a list (subscriptions, history, …), shown instantly on startup.
pub fn load_list<T: DeserializeOwned>(key: &str) -> Option<Vec<T>> {
    serde_json::from_slice(&std::fs::read(list_path(key)).ok()?).ok()
}

pub fn save_list<T: Serialize>(key: &str, items: &[T]) {
    if let Ok(json) = serde_json::to_vec(items) {
        let dir = cache_dir().join("lists");
        if std::fs::create_dir_all(&dir).is_ok() {
            let _ = std::fs::write(list_path(key), json);
        }
    }
}

/// Drop a cached list (it belongs to the account that was active when it was fetched).
pub fn clear_list(key: &str) {
    let _ = std::fs::remove_file(list_path(key));
}

/// The height of one list row as the UI draws it (`ui::ROW_H`; a test keeps the two equal).
const ROW_H: f32 = 64.;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScrollbarMode {
    Hidden,
    #[default]
    OnHover,
    Always,
}

/// Presentation policy for embedded video. Decoding is configured independently.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoRendering {
    #[default]
    Automatic,
    GpuTextures,
    #[serde(other)]
    Native,
}

pub(crate) use super::accent::AccentColor;

/// Where the workspace tab strip sits around the main panes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TabPosition {
    #[default]
    Top,
    Bottom,
    Left,
    Right,
    /// No tab strip; switch tabs with keyboard shortcuts or Ctrl+K.
    Hidden,
}

impl TabPosition {
    pub fn vertical(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }
}

/// How vertical tabs present themselves; horizontal tabs always show their names.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerticalTabStyle {
    /// Narrow rail with the tab's initial.
    #[default]
    Compact,
    /// Wide sidebar with truncated tab names.
    Expanded,
    /// A thin edge until hovered, then the wide sidebar.
    Hover,
}

/// Which left-column tab is selected on startup.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartupTab {
    #[default]
    Recommended,
    Subscriptions,
    Playlists,
    History,
    Downloads,
    WatchLater,
    UpNext,
}

/// Which physical side holds the video player; the menu/list column takes the other side.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColumnLayout {
    /// Player and lower pane on the left, header tabs and menu list on the right (default).
    #[default]
    VideoLeft,
    /// Header tabs and menu list on the left, player and lower pane on the right.
    VideoRight,
}

impl ColumnLayout {
    /// Whether the menu/list column is on the physical left (the previous layout).
    pub fn menu_left(self) -> bool {
        matches!(self, Self::VideoRight)
    }
}

/// In-app preferences, written by gputube itself (~/.config/gputube/settings.json).
/// Kept apart from config.toml so saving never rewrites the user's hand-edited file.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Tab selected in the left column at startup (falls back to the first visible tab).
    pub startup_tab: StartupTab,
    /// Which side the video player column sits on; the menu/list column takes the other.
    pub column_layout: ColumnLayout,
    pub subscriptions: bool,
    pub playlists: bool,
    pub history: bool,
    /// Compact 64px video rows; off uses 84px rows with two-line titles.
    pub compact_rows: bool,
    /// History's Continue watching list is collapsed to its heading.
    pub continue_collapsed: bool,
    /// Use subscriptions, playlists and history saved on this device instead of YouTube's.
    pub local_only: bool,
    /// Counts next to the Subscriptions, Playlists and History tabs.
    pub tab_counts: bool,
    pub scrollbars: ScrollbarMode,
    pub recommendations: bool,
    pub custom_recs: bool,
    pub rec_topics: String,
    pub mix_topics: bool,
    pub hide_watched_recs: bool,
    /// In this video picker in the player controls, for videos that have chapters.
    pub chapters: bool,
    /// Description tab under the player; the description is fetched when the tab is opened.
    pub description: bool,
    /// Transcript tab under the player: the captions as text, searchable, a click jumps there.
    pub transcript: bool,
    /// Comments tab under the player; comments are fetched only when the tab is opened.
    pub comments: bool,
    /// Downloads tab on the left: the videos saved with Download, played from the file.
    pub downloads_tab: bool,
    /// Watch later tab in the left menu; the list is fetched when the tab is first opened.
    pub watch_later_tab: bool,
    pub shorts: bool,
    /// Vim-style keys: j/k move a selection in lists, f shows click hints.
    pub vim: bool,
    /// Desktop notifications for uploads of channels with the bell on.
    pub notifications: bool,
    /// How often to check for new uploads, in minutes.
    pub notify_minutes: u32,
    /// Draw minimize / maximize / close, for desktops (or tiling WMs) without a title bar.
    pub window_buttons: bool,
    pub light_theme: bool,
    pub accent_color: AccentColor,
    /// Skip optional menu, panel and toast fades and layout animations; playback controls stay immediate.
    pub reduce_motion: bool,
    /// Animate column collapse/expand, pane shifts and the picker side panel.
    pub animations: bool,
    /// Workspace tab strip placement around the main panes.
    pub tab_position: TabPosition,
    /// Vertical tab strip presentation (when `tab_position` is left or right).
    pub vertical_tabs: VerticalTabStyle,
    /// Ctrl+K quick jump categories.
    pub quick_jump_tabs: bool,
    pub quick_jump_channels: bool,
    pub quick_jump_playlists: bool,
    pub quick_jump_videos: bool,
    pub quick_jump_panels: bool,
    pub quick_jump_settings: bool,
    pub quick_jump_actions: bool,
    pub quick_jump_commands: bool,
    pub quick_jump_links: bool,
    pub quick_jump_live: bool,
    pub subscribe_button: bool,
    pub save_button: bool,
    pub like_button: bool,
    pub dislike_button: bool,
    pub watch_later_button: bool,
    pub share_button: bool,
    pub subtitles_button: bool,
    pub cast_button: bool,
    pub share_time_button: bool,
    pub browser_button: bool,
    /// Back / forward buttons through the videos played (first in the row under the progress bar).
    pub history_buttons: bool,
    pub download_button: bool,
    /// Video info: view counts, upload date, channel subscriber counts.
    pub show_views: bool,
    pub show_date: bool,
    /// Like and dislike counts of the playing video, from the Return YouTube Dislike API.
    pub show_votes: bool,
    pub show_subs: bool,
    /// Settings → Network: "direct", "bypass" (split the first packet, see proxy.rs) or "proxy".
    pub connection: String,
    /// How Bypass splits: "both", "tls" or "tcp".
    pub bypass_method: String,
    /// The proxy for "proxy": socks5://… or http://….
    pub proxy: String,
    /// DeArrow: community titles and thumbnails instead of clickbait ones (see dearrow.rs).
    pub dearrow_titles: bool,
    pub dearrow_thumbs: bool,
    /// Player
    /// None preserves the original GPUTUBE_SABR_HELPER opt-in.
    pub native_sabr: Option<bool>,
    pub autoplay: bool,
    pub max_quality: u32,
    /// Skip AV1, which many GPUs can't decode in hardware.
    pub prefer_hw_codecs: bool,
    pub hwdec: bool,
    pub video_rendering: VideoRendering,
    /// Resolve videos before they are played (the one under the pointer, the next one).
    pub prefetch: bool,
    /// mpv's own on-screen controls and key bindings over the video (off: only the app's).
    pub native_controls: bool,
    /// The app's own control bar, drawn by mpv over the video on hover (see controls.lua).
    pub video_controls: bool,
    pub speed: f32,
    /// Volume, 0-100.
    pub volume: f32,
    /// Volume bar next to the speed button.
    pub volume_control: bool,
    pub sponsorblock: bool,
    /// SponsorBlock segment categories to skip (its API names, e.g. "sponsor", "selfpromo").
    pub skip_segments: Vec<String>,
    pub audio_only: bool,
    /// Show subtitles on videos; the CC button or V toggles this for later videos too.
    pub subtitles: bool,
    /// Subtitle language code(s), e.g. "en" or "en,ru"; empty = the system language.
    pub sub_lang: String,
    /// Command that casts the video (see `cast.rs`), e.g. `catt -d "Living Room" cast {url}`; when
    /// set it replaces the `[cast.*]` targets of config.toml.
    pub cast_command: String,
    /// Also use YouTube's automatic (and translated) captions when a video has none of its own.
    pub sub_auto: bool,
    /// Subtitle size, as mpv's `sub-scale` (1 = normal).
    pub sub_scale: f32,
    /// Per-video quality override (video_id -> height). 0 = audio only.
    #[serde(default)]
    pub quality_override: std::collections::HashMap<String, u32>,
    /// Extra mpv command-line options, space separated.
    pub mpv_args: String,
    /// Where downloads go; empty = the system Downloads folder. `~/` is expanded.
    pub download_dir: String,
    /// Comma-separated words: videos whose title says one are hidden from feeds, channels,
    /// recommendations and search (not from your own lists).
    pub hide_words: String,
    /// Left column width, as a fraction of the window.
    pub split: f32,
    /// Player height in the right column, as a fraction of the window.
    pub player: f32,
    /// Height of History's Continue watching list, in pixels.
    pub continue_height: f32,
    /// Height of the Downloads queue panel, in pixels.
    pub downloads_queue_height: f32,
    /// The first-run "Connect YouTube" screen was already dismissed. Missing from an
    /// existing settings.json means false, so launching logged out shows it once as the
    /// login screen; logging out sets it back to false.
    #[serde(default)]
    pub welcome_seen: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            startup_tab: StartupTab::default(),
            column_layout: ColumnLayout::default(),
            subscriptions: true,
            playlists: true,
            history: true,
            compact_rows: true,
            continue_collapsed: false,
            local_only: false,
            tab_counts: true,
            scrollbars: ScrollbarMode::default(),
            recommendations: true,
            custom_recs: false,
            rec_topics: String::new(),
            mix_topics: true,
            hide_watched_recs: false,
            chapters: true,
            description: true,
            transcript: true,
            comments: false,
            downloads_tab: true,
            watch_later_tab: false,
            shorts: true,
            vim: false,
            notifications: true,
            notify_minutes: 15,
            window_buttons: !cfg!(windows),
            light_theme: true,
            accent_color: AccentColor::Red,
            reduce_motion: false,
            animations: true,
            tab_position: TabPosition::default(),
            vertical_tabs: VerticalTabStyle::default(),
            quick_jump_tabs: true,
            quick_jump_channels: true,
            quick_jump_playlists: true,
            quick_jump_videos: true,
            quick_jump_panels: true,
            quick_jump_settings: true,
            quick_jump_actions: true,
            quick_jump_commands: true,
            quick_jump_links: true,
            quick_jump_live: true,
            subscribe_button: true,
            save_button: true,
            like_button: false,
            dislike_button: false,
            share_button: true,
            subtitles_button: true,
            cast_button: true,
            share_time_button: true,
            browser_button: true,
            history_buttons: true,
            download_button: true,
            watch_later_button: true,
            show_views: true,
            show_date: true,
            show_votes: true,
            show_subs: true,
            connection: "direct".into(),
            bypass_method: "tls".into(),
            proxy: String::new(),
            dearrow_titles: false,
            dearrow_thumbs: false,
            native_sabr: None,
            autoplay: true,
            max_quality: 1080,
            // On by default: software-decoding 1080p AV1/VP9 stutters on many laptops, and
            // auto-safe falls back to the CPU when the GPU can't decode a video.
            prefer_hw_codecs: true,
            hwdec: true,
            video_rendering: VideoRendering::default(),
            prefetch: true,
            native_controls: false,
            video_controls: true,
            speed: 1.0,
            volume: 100.,
            volume_control: true,
            sponsorblock: false,
            skip_segments: ["sponsor", "selfpromo", "interaction"].map(String::from).to_vec(),
            audio_only: false,
            subtitles: false,
            sub_lang: String::new(),
            cast_command: String::new(),
            sub_auto: true,
            sub_scale: 1.0,
            mpv_args: String::new(),
            download_dir: String::new(),
            hide_words: String::new(),
            split: 0.5,
            player: 0.62,
            continue_height: 4. * ROW_H,
            downloads_queue_height: 240.,
            welcome_seen: false,
            quality_override: std::collections::HashMap::new(),
        }
    }
}


impl Settings {
    fn path() -> PathBuf {
        config_dir().join("settings.json")
    }

    pub fn load() -> Self {
        let bytes = std::fs::read(Self::path()).ok();
        let raw = bytes.as_deref().and_then(|b| serde_json::from_slice::<serde_json::Value>(b).ok());
        let mut s: Self = raw.as_ref().and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
        if let Some(raw) = raw {
            apply_legacy_settings(&mut s, &raw);
        }
        s
    }

    pub fn save(&self) {
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            let _ = std::fs::write(Self::path(), json);
        }
    }
}

/// Carry old settings forward: `history_local` became the single `local_only` switch.
fn apply_legacy_settings(s: &mut Settings, raw: &serde_json::Value) {
    if raw.get("local_only").is_none() && raw.get("history_local").and_then(|v| v.as_bool()) == Some(true) {
        s.local_only = true;
    }
}

/// Videos you've seen in a channel's list or played, for the "new" counts on Subscriptions.
#[derive(Default, Serialize, Deserialize)]
pub struct Seen {
    pub ids: std::collections::HashSet<String>,
    /// Set once the first feed has been recorded, so a fresh install doesn't show everything as new.
    #[serde(default)]
    pub baseline: bool,
}

impl Seen {
    fn path() -> PathBuf {
        data_dir().join("seen.json")
    }

    pub fn load() -> Self {
        std::fs::read(Self::path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        if let Ok(json) = serde_json::to_vec(self) {
            let _ = std::fs::write(Self::path(), json);
        }
    }
}

/// A user-made group of channels ("Music", "Tech", …), kept only in this app.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct ChannelGroup {
    pub name: String,
    /// Channel ids (or handles, for channels without a known id).
    pub channels: Vec<String>,
}

/// Per-channel switches (by channel id): muted in New uploads, notify on upload.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct ChannelFlags {
    #[serde(default)]
    pub muted: std::collections::HashSet<String>,
    #[serde(default)]
    pub notify: std::collections::HashSet<String>,
    /// Videos already notified about, so restarts don't repeat them.
    #[serde(default)]
    pub notified: std::collections::HashSet<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_cookie_logins_can_write_comments() {
        let with = |auth| Config { auth, ..Default::default() };
        assert!(with(Auth::Browser("firefox".into())).has_cookie_auth());
        assert!(with(Auth::CookiesFile(PathBuf::from("/tmp/cookies.txt"))).has_cookie_auth());
        assert!(!with(Auth::Device).has_cookie_auth());
        assert!(!with(Auth::None).has_cookie_auth());
    }

    #[test]
    fn recommendation_defaults_preserve_existing_preferences() {
        let mut settings: Settings = serde_json::from_str(r#"{"recommendations":false}"#).unwrap();
        assert!(!settings.recommendations && !settings.custom_recs);
        assert!(settings.mix_topics && !settings.hide_watched_recs);
        settings.rec_topics = "Rust, cooking".into();
        let saved = serde_json::to_string(&settings).unwrap();
        let loaded: Settings = serde_json::from_str(&saved).unwrap();
        assert_eq!(loaded.rec_topics, settings.rec_topics);
        assert!(Settings::default().recommendations);
        assert!(!settings.reduce_motion && !Settings::default().reduce_motion);
        assert!(settings.animations && Settings::default().animations);
    }

    #[test]
    fn older_settings_files_default_newer_fields_without_resetting_the_rest() {
        let legacy = r#"{"recommendations":false,"rec_topics":"Rust, cooking","vim":true,"scrollbars":"always"}"#;
        let settings: Settings = serde_json::from_str(legacy).unwrap();
        assert!(!settings.recommendations);
        assert_eq!(settings.rec_topics, "Rust, cooking");
        assert!(settings.vim);
        assert_eq!(settings.scrollbars, ScrollbarMode::Always);
        assert_eq!(settings.compact_rows, Settings::default().compact_rows);
        assert_eq!(settings.continue_collapsed, Settings::default().continue_collapsed);
        assert_eq!(settings.reduce_motion, Settings::default().reduce_motion);
        assert!(settings.animations);
        assert_eq!(settings.accent_color, AccentColor::Red);
        assert!(settings.quick_jump_tabs && settings.quick_jump_channels && settings.quick_jump_playlists);
        assert!(settings.quick_jump_videos && settings.quick_jump_panels && settings.quick_jump_settings);
        assert!(settings.quick_jump_actions && settings.quick_jump_commands && settings.quick_jump_links && settings.quick_jump_live);
    }

    #[test]
    fn startup_tab_round_trips_and_defaults_to_recommended() {
        assert_eq!(Settings::default().startup_tab, StartupTab::Recommended);
        let parsed: Settings = serde_json::from_str(r#"{"startup_tab":"watch_later"}"#).unwrap();
        assert_eq!(parsed.startup_tab, StartupTab::WatchLater);
        let legacy: Settings = serde_json::from_str(r#"{"vim":true}"#).unwrap();
        assert_eq!(legacy.startup_tab, StartupTab::Recommended);
    }

    #[test]
    fn column_layout_round_trips_and_defaults_to_video_left() {
        assert_eq!(Settings::default().column_layout, ColumnLayout::VideoLeft);
        assert!(!ColumnLayout::VideoLeft.menu_left() && ColumnLayout::VideoRight.menu_left());
        let parsed: Settings = serde_json::from_str(r#"{"column_layout":"video_right"}"#).unwrap();
        assert_eq!(parsed.column_layout, ColumnLayout::VideoRight);
        let saved = serde_json::to_string(&parsed).unwrap();
        assert!(saved.contains(r#""column_layout":"video_right""#));
        let legacy: Settings = serde_json::from_str(r#"{"vim":true}"#).unwrap();
        assert_eq!(legacy.column_layout, ColumnLayout::VideoLeft);
    }

    #[test]
    fn accent_color_round_trips_and_defaults_to_red() {
        assert_eq!(Settings::default().accent_color, AccentColor::Red);
        let parsed: Settings = serde_json::from_str(r#"{"accent_color":"blue"}"#).unwrap();
        assert_eq!(parsed.accent_color, AccentColor::Blue);
        let saved = serde_json::to_string(&parsed).unwrap();
        assert!(saved.contains(r#""accent_color":"blue""#));
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(old.accent_color, AccentColor::Red);
    }

    #[test]
    fn the_row_height_matches_the_ui() {
        assert_eq!(super::ROW_H, crate::ui::ROW_H);
    }

    #[test]
    fn local_history_does_not_keep_a_youtube_day() {
        let mut history = History::default();
        history.touch(&Video {
            id: "id".into(),
            title: "title".into(),
            channel: None,
            channel_url: None,
            duration: None,
            short: false,
            views: None,
            watched: Some("Today".into()),
            live: false,
        });
        assert_eq!(history.items[0].video.watched, None);
    }

    #[test]
    fn live_position_is_not_kept_as_a_resume_point() {
        let mut history = History::default();
        let video = Video {
            id: "live".into(),
            title: "Live".into(),
            channel: None,
            channel_url: None,
            duration: None,
            short: false,
            views: None,
            watched: None,
            live: true,
        };
        history.touch(&video);
        history.set_position(&video.id, 797499.0, false);
        assert_eq!(history.position(&video.id), 0.0);
        assert_eq!(history.items[0].position, 0.0);
        assert!(!history.position_dirty);
    }

    #[test]
    fn history_only_checkpoints_changed_progress() {
        let mut history = History::default();
        let video = serde_json::from_str(r#"{"id":"abcdefghijk","title":"Fixture"}"#).unwrap();
        history.touch(&video);
        history.set_position(&video.id, 12., false);
        history.set_position(&video.id, 12., false);
        assert!(history.position_dirty);
        let mut loaded: History = serde_json::from_slice(&serde_json::to_vec(&history).unwrap()).unwrap();
        loaded.set_position(&video.id, 12., false);
        assert!(!loaded.position_dirty);
        loaded.set_position(&video.id, 0., true);
        assert!(loaded.position_dirty);
        loaded.set_position(&video.id, 2., false);
        assert!(loaded.is_finished(&video.id));
        loaded.set_position(&video.id, 31., false);
        assert!(!loaded.is_finished(&video.id));
    }

    #[test]
    fn local_history_records_when_a_video_was_watched() {
        let mut history = History::default();
        history.touch(&Video {
            id: "id".into(),
            title: "title".into(),
            channel: None,
            channel_url: None,
            duration: None,
            short: false,
            views: None,
            watched: None,
            live: false,
        });
        assert!(history.items[0].watched_at > 0);
        let old: History = serde_json::from_str(r#"{"items":[{"video":{"id":"x","title":"t"},"position":1.0}]}"#).unwrap();
        assert_eq!(old.items[0].watched_at, 0);
    }

    #[test]
    fn local_only_is_off_by_default() {
        assert!(!Settings::default().local_only);
    }

    #[test]
    fn workspace_tab_settings_default_to_top_and_compact() {
        let s = Settings::default();
        assert_eq!(s.tab_position, TabPosition::Top);
        assert_eq!(s.vertical_tabs, VerticalTabStyle::Compact);
        // Older settings.json files take the defaults, while saved positions round-trip.
        let legacy: Settings = serde_json::from_value(serde_json::json!({"light_theme": true})).unwrap();
        assert_eq!(legacy.tab_position, TabPosition::Top);
        assert_eq!(legacy.vertical_tabs, VerticalTabStyle::Compact);
        let saved: Settings = serde_json::from_value(serde_json::json!({
            "tab_position": "left", "vertical_tabs": "hover"
        })).unwrap();
        assert_eq!(saved.tab_position, TabPosition::Left);
        assert_eq!(saved.vertical_tabs, VerticalTabStyle::Hover);
        let hidden: Settings = serde_json::from_value(serde_json::json!({ "tab_position": "hidden" })).unwrap();
        assert_eq!(hidden.tab_position, TabPosition::Hidden);
    }

    #[test]
    fn old_history_local_setting_turns_on_local_only() {
        let raw = serde_json::json!({ "history_local": true });
        let mut s: Settings = serde_json::from_value(raw.clone()).unwrap();
        apply_legacy_settings(&mut s, &raw);
        assert!(s.local_only);
        assert!(!serde_json::to_string(&s).unwrap().contains("history_local"));
    }

    #[test]
    fn local_playlists_keep_watch_later_and_videos() {
        let mut lists = LocalPlaylists::default();
        lists.ensure_watch_later();
        assert!(lists.get("WL").is_some());
        let id = lists.create("Music");
        assert_eq!(id, "local-1");
        let video = Video {
            id: "vid".into(),
            title: "Video".into(),
            channel: None,
            channel_url: None,
            duration: None,
            short: false,
            views: None,
            watched: None,
            live: false,
        };
        assert!(lists.add(&id, &video));
        assert!(!lists.add(&id, &video));
        assert_eq!(lists.get(&id).unwrap().videos.len(), 1);
        assert!(lists.rename(&id, "Tracks"));
        assert_eq!(lists.get(&id).unwrap().title, "Tracks");
        assert!(lists.remove(&id, "vid"));
        assert!(lists.delete(&id));
        assert!(lists.get(&id).is_none());
        assert!(!lists.delete("WL"));
    }

    #[test]
    fn recommendation_filters_hide_videos_and_block_channels() {
        let video = Video {
            id: "aaaaaaaaaaa".into(),
            title: "Suggested".into(),
            channel: Some("Example Channel".into()),
            channel_url: Some("https://www.youtube.com/channel/UCexample/".into()),
            duration: None,
            short: false,
            views: None,
            watched: None,
            live: false,
        };
        let same_channel = Video { id: "bbbbbbbbbbb".into(), channel_url: None, ..video.clone() };
        let same_channel_page = Video {
            id: "ccccccccccc".into(),
            channel_url: Some("https://www.youtube.com/channel/UCexample/videos?si=123".into()),
            ..video.clone()
        };
        let different_channel_same_name = Video {
            id: "ddddddddddd".into(),
            channel_url: Some("https://www.youtube.com/channel/UCother/".into()),
            ..video.clone()
        };
        let mut filters = RecommendationFilters::default();
        assert!(!filters.hides(&video));
        assert!(filters.hide_video(&video).is_some());
        assert!(filters.hides(&video));
        assert!(filters.hide_video(&video).is_none());
        let blocked = filters.block_channel(&video).unwrap();
        assert!(filters.hides(&same_channel));
        assert!(filters.hides(&same_channel_page));
        assert!(!filters.hides(&different_channel_same_name));
        assert!(filters.block_channel(&video).is_none());
        let mut name_only = RecommendationFilters::default();
        name_only.blocked_channels.push(BlockedRecommendationChannel { name: "Example Channel".into(), url: None });
        assert!(name_only.channel_blocked(&same_channel));
        assert!(filters.restore_video(&video.id));
        assert!(!filters.video_hidden(&video.id));
        assert!(filters.hides(&video)); // the channel is still blocked
        assert!(filters.unblock_channel(&blocked));
        assert!(!filters.hides(&same_channel));
        assert!(!filters.hides(&video));
    }

    #[test]
    fn url_less_recommendations_use_known_channel_identity() {
        let filters = RecommendationFilters {
            blocked_channels: vec![BlockedRecommendationChannel {
                name: "Example Channel".into(),
                url: Some("https://www.youtube.com/channel/UCexample".into()),
            }],
            ..Default::default()
        };
        let url_less = Video {
            id: "aaaaaaaaaaa".into(),
            title: "Suggested".into(),
            channel: Some("Example Channel".into()),
            channel_url: None,
            duration: None,
            short: false,
            views: None,
            watched: None,
            live: false,
        };
        let other = Video {
            id: "bbbbbbbbbbb".into(),
            channel_url: Some("https://www.youtube.com/channel/UCother".into()),
            ..url_less.clone()
        };
        assert!(filters.channel_blocked(&url_less));
        assert!(!filters.channel_blocked(&other));
        assert!(!filters.channel_blocked(&url_less));
    }

    #[test]
    fn merging_loaded_recommendation_filters_keeps_changes_made_during_load() {
        let new_video = HiddenRecommendation {
            id: "new".into(),
            title: "New".into(),
            channel: None,
        };
        let new_channel = BlockedRecommendationChannel {
            name: "New Channel".into(),
            url: None,
        };
        let ops = vec![
            RecommendationFilterOp::HideVideo(new_video.clone()),
            RecommendationFilterOp::BlockChannel(new_channel.clone()),
        ];
        let mut loaded = RecommendationFilters::default();
        loaded.hidden_videos.push(new_video);
        loaded.hidden_videos.push(HiddenRecommendation {
            id: "old".into(),
            title: "Old".into(),
            channel: None,
        });
        loaded.blocked_channels.push(new_channel);
        loaded.blocked_channels.push(BlockedRecommendationChannel {
            name: "Old Channel".into(),
            url: Some("https://www.youtube.com/channel/UCold".into()),
        });
        let mut current = RecommendationFilters::default();

        current.merge_loaded(loaded, &ops);

        assert_eq!(
            current.hidden_videos.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(),
            vec!["new", "old"]
        );
        assert_eq!(
            current.blocked_channels.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
            vec!["New Channel", "Old Channel"]
        );
    }

    #[test]
    fn undo_during_recommendation_filter_load_is_not_reverted() {
        let video = HiddenRecommendation {
            id: "old".into(),
            title: "Old".into(),
            channel: None,
        };
        let channel = BlockedRecommendationChannel {
            name: "Old Channel".into(),
            url: Some("https://www.youtube.com/channel/UCold".into()),
        };
        let loaded = RecommendationFilters {
            hidden_videos: vec![video.clone()],
            blocked_channels: vec![channel.clone()],
            ..RecommendationFilters::default()
        };
        let ops = vec![
            RecommendationFilterOp::HideVideo(video.clone()),
            RecommendationFilterOp::RestoreVideo(video.id),
            RecommendationFilterOp::BlockChannel(channel.clone()),
            RecommendationFilterOp::UnblockChannel(channel),
        ];
        let mut current = RecommendationFilters::default();

        current.merge_loaded(loaded, &ops);

        assert!(current.hidden_videos.is_empty());
        assert!(current.blocked_channels.is_empty());
    }

    #[test]
    fn corrupt_data_file_is_backed_up() {
        let dir = std::env::temp_dir().join(format!(
            "gputube-store-test-{}-{}",
            std::process::id(),
            TMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("local_playlists.json");
        std::fs::write(&path, b"{not json").unwrap();
        assert!(load_data_file::<LocalPlaylists>(&path).is_none());
        let backup = dir.join("local_playlists.json.bak");
        assert_eq!(std::fs::read(&backup).unwrap(), b"{not json");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn atomic_write_replaces_the_file_without_leaving_temp_files() {
        let dir = std::env::temp_dir().join(format!(
            "gputube-store-test-{}-{}",
            std::process::id(),
            TMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("data.json");
        write_atomic(&path, b"one").unwrap();
        write_atomic(&path, b"two").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        let temp_files: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(temp_files.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
