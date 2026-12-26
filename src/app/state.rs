use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Picker {
    Playlists,
    Chapters,
}

/// Tab shown in the Chapters picker.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChapterTab {
    Chapters,
    Transcript,
}

pub(crate) fn chapter_title(index: usize, title: &str) -> String {
    if title.trim().is_empty() { format!("Chapter {}", index + 1) } else { title.to_owned() }
}

/// Keep source indices so filtering never changes a timestamp or chapter number.
pub(crate) fn chapter_matches(chapters: &[(f64, String)], filter: &str) -> Vec<usize> {
    let query = filter.trim().to_lowercase();
    chapters.iter().enumerate().filter_map(|(i, (time, title))| {
        (query.is_empty() || chapter_title(i, title).to_lowercase().contains(&query)
            || fmt_duration(*time).contains(&query)).then_some(i)
    }).collect()
}

/// Reply being written under one comment.
#[derive(Clone)]
pub(crate) struct CommentReplyDraft {
    pub(crate) parent: String,
    pub(crate) author: String,
    pub(crate) params: String,
    pub(crate) reply_uses_create_comment: bool,
    pub(crate) text: String,
    pub(crate) sending: bool,
}

/// Which comment thumb was clicked.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CommentReaction {
    Like,
    Dislike,
}

/// Cut a very long comment to a few lines and characters, like YouTube's initial view.
pub(crate) fn comment_clamp_text(text: &str, max_lines: usize, max_chars: usize) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = lines.iter().take(max_lines).copied().collect::<Vec<_>>().join("\n");
    let mut cut = lines.len() > max_lines;
    if out.chars().count() > max_chars {
        let end = out.char_indices().nth(max_chars).map(|(i, _)| i).unwrap_or(out.len());
        let end = out[..end].rfind(char::is_whitespace).filter(|&i| i > end / 2).unwrap_or(end);
        out.truncate(end);
        cut = true;
    }
    cut.then(|| format!("{}…", out.trim_end()))
}

/// For each reply, the earlier reply it answers: YouTube sends replies flat and starts an
/// answer with "@name", so nest those under the reply they mention (up to three levels).
pub(crate) fn reply_parents(list: &[Comment]) -> Vec<Option<usize>> {
    const MAX_DEPTH: usize = 3;
    let norm = |s: &str| s.trim().trim_start_matches('@').to_lowercase();
    let mut parents: Vec<Option<usize>> = Vec::with_capacity(list.len());
    let mut depth: Vec<usize> = Vec::with_capacity(list.len());
    for (i, c) in list.iter().enumerate() {
        let text = c.text.trim_start();
        let parent = text
            .strip_prefix('@')
            .and_then(|t| t.split(|ch: char| ch.is_whitespace()).next())
            .map(|name| name.trim_end_matches(|ch: char| matches!(ch, ',' | ':' | '.' | '!' | '?')).to_lowercase())
            .filter(|name| !name.is_empty())
            .and_then(|name| (0..i).rev().find(|&j| norm(&list[j].author) == name && list[j].author != c.author));
        let parent = parent.map(|mut j| {
            while depth[j] >= MAX_DEPTH {
                j = parents[j].expect("deep replies have parents");
            }
            j
        });
        depth.push(parent.map(|j| depth[j] + 1).unwrap_or(1));
        parents.push(parent);
    }
    parents
}

/// Cached layout for one loaded reply list: which replies answer each reply, and the
/// nested children of each reply, so large expanded threads don't rescan on every render.
#[derive(Clone, Default)]
pub(crate) struct ReplyTree {
    pub(crate) len: usize,
    pub(crate) children: Vec<Vec<usize>>,
    pub(crate) roots: Vec<usize>,
}

impl ReplyTree {
    pub(crate) fn new(list: &[Comment]) -> Self {
        let parents = reply_parents(list);
        let mut children = vec![Vec::new(); list.len()];
        let mut roots = Vec::new();
        for (i, parent) in parents.into_iter().enumerate() {
            match parent {
                Some(parent) => children[parent].push(i),
                None => roots.push(i),
            }
        }
        Self { len: list.len(), children, roots }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Tab {
    Subscriptions,
    Playlists,
    History,
    Downloads,
    Search,
    Settings,
}

/// A split being dragged: the column divider, the one between player and recommendations,
/// the one under History's Continue watching, or the one under the Downloads queue.
#[derive(Clone, Copy)]
pub(crate) enum Split {
    Columns,
    Player,
    Continue,
    Downloads,
}

/// Fixed height of one download queue row, shared by the virtualized list and its renderer.
pub(crate) const DOWNLOAD_JOB_ROW_H: f32 = 80.;

/// Comments fetched per page: the first fetch, and each "Load more".
pub(crate) const COMMENTS_PAGE: usize = 40;

/// History entries fetched per page: the first fetch, and each time the list nears its bottom.
pub(crate) const HISTORY_PAGE: usize = 150;

/// Recommendations fetched per "load more" page.
pub(crate) const RECS_PAGE: usize = 30;

/// A row of the History list: a watched-day heading, or a video (index into the filtered list).
#[derive(Clone)]
pub(crate) enum HistoryRow {
    Day(String),
    Video(usize),
}

/// The History list with a heading before each new watched day. A page that starts mid-day has
/// no heading of its own, so its entries stay under the day they continue.
pub(crate) fn history_rows(videos: &[Video]) -> Vec<HistoryRow> {
    let mut rows = Vec::with_capacity(videos.len() + 8);
    let mut day: Option<&str> = None;
    for (i, video) in videos.iter().enumerate() {
        if let Some(watched) = video.watched.as_deref() && day != Some(watched) {
            rows.push(HistoryRow::Day(watched.to_string()));
            day = Some(watched);
        }
        rows.push(HistoryRow::Video(i));
    }
    rows
}

/// The "New uploads" pseudo-channel at the top of Subscriptions.
pub(crate) const FEED_ID: &str = "feed";

/// Where the project lives; opened by the button at the bottom of Settings.
pub(crate) const REPO_URL: &str = "https://github.com/antlis/gputube";

/// A list being fetched. `Loading` already holds whatever has arrived (or the previous list
/// during a refresh), so the UI can show it right away.
#[derive(Clone)]
pub(crate) enum Load<T> {
    Idle,
    Loading(Vec<T>),
    Ready(Vec<T>),
    Failed(String),
}

pub(crate) enum PrefetchState {
    Pending,
    CachedUntil(Instant),
    RetryAfter(Instant),
}

impl PrefetchState {
    pub(crate) fn completed(now: Instant, remaining: Option<Duration>) -> Self {
        match remaining {
            Some(left) => Self::CachedUntil(now + left.min(prefetch::TTL / 2)),
            // Only retry on renewed interest. Foreground playback ignores this backoff.
            None => Self::RetryAfter(now + Duration::from_secs(30)),
        }
    }

    pub(crate) fn skip(&self, now: Instant) -> bool {
        match self {
            Self::Pending => true,
            Self::CachedUntil(until) | Self::RetryAfter(until) => now < *until,
        }
    }
}

/// A video waiting for a prefetch worker; lower priority numbers run first.
#[derive(Clone, Debug)]
pub(crate) struct PrefetchJob {
    pub(crate) priority: u8,
    pub(crate) id: String,
    pub(crate) format: String,
}

impl<T> Load<T> {
    pub(crate) fn items(&self) -> &[T] {
        match self {
            Load::Loading(v) | Load::Ready(v) => v,
            _ => &[],
        }
    }

    pub(crate) fn items_mut(&mut self) -> Option<&mut Vec<T>> {
        match self {
            Load::Loading(v) | Load::Ready(v) => Some(v),
            _ => None,
        }
    }
}

/// A tab listing groups (channels or playlists); clicking one shows its videos.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Lower {
    Recommended,
    Description,
    UpNext,
    Comments,
    WatchLater,
}

/// An entry of the left column's list, for Vim navigation.
#[derive(Clone)]
pub(crate) enum Item {
    Group(Group),
    /// A video and the list it plays from (for Prev / Next).
    Video(Video, Arc<[Video]>),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum ChannelView {
    Videos,
    Shorts,
    /// A channel's live streams (its /streams page).
    Live,
    /// A channel's playlists.
    Playlists,
    /// A channel's description, links and counts.
    About,
}

impl ChannelView {
    /// Whether this channel tab lists videos (rather than playlists or about info).
    pub(crate) fn is_video(self) -> bool {
        matches!(self, ChannelView::Videos | ChannelView::Shorts | ChannelView::Live)
    }
}

#[derive(Clone)]
pub(crate) struct Browser {
    pub(crate) groups: Load<Group>,
    pub(crate) open: Option<Group>,
    pub(crate) videos: Load<Video>,
    /// Videos, Shorts, Live, Playlists or About tab of an open channel.
    pub(crate) view: ChannelView,
    /// Playlists of the open channel's Playlists tab.
    pub(crate) channel_playlists: Load<Group>,
    /// About details of the open channel.
    pub(crate) channel_about: Load<yt::ChannelAbout>,
    /// Whether the About tab's description preview is expanded.
    pub(crate) channel_about_expanded: bool,
}

impl Browser {
    pub(crate) fn new() -> Self {
        Self {
            groups: Load::Idle,
            open: None,
            videos: Load::Idle,
            view: ChannelView::Videos,
            channel_playlists: Load::Idle,
            channel_about: Load::Idle,
            channel_about_expanded: false,
        }
    }

    /// Whether the open group's current tab still needs its first load (or a retry).
    pub(crate) fn open_view_needs_load(&self) -> bool {
        match self.view {
            ChannelView::Playlists => matches!(self.channel_playlists, Load::Idle | Load::Failed(_)),
            ChannelView::About => matches!(self.channel_about, Load::Idle | Load::Failed(_)),
            _ => matches!(self.videos, Load::Idle | Load::Failed(_)),
        }
    }

    /// Whether the open group's current tab is loading.
    pub(crate) fn open_view_loading(&self) -> bool {
        match self.view {
            ChannelView::Playlists => matches!(self.channel_playlists, Load::Loading(_)),
            ChannelView::About => matches!(self.channel_about, Load::Loading(_)),
            _ => matches!(self.videos, Load::Loading(_)),
        }
    }
}

/// The video is playing on a receiver that speaks the remote API: the app's controls drive it.
pub(crate) struct Casting {
    pub(crate) name: String,
    pub(crate) remote: cast::Remote,
    /// The last answer of the receiver; None until the first one.
    pub(crate) status: Option<cast::Status>,
    /// Whether the receiver has played it yet: it may take seconds to start, and only after that
    /// does "nothing playing" mean it ended.
    pub(crate) seen: bool,
    pub(crate) started: Instant,
    pub(crate) polling: bool,
    /// A list was sent, so the receiver has a queue: Next and Previous drive it.
    pub(crate) listed: bool,
    /// The videos sent (what the receiver's queue position indexes), and which of them were
    /// already put in the YouTube history.
    pub(crate) items: Vec<Video>,
    pub(crate) marked: std::collections::HashSet<usize>,
    /// How many of `items` the receiver has been sent: it takes 200 at a time, the rest follows
    /// when its queue runs low.
    pub(crate) sent: usize,
}

/// An in-progress TV/Google device-code sign-in.
#[derive(Clone, Debug, Default)]
pub(crate) struct DeviceLogin {
    /// Bumped on start/cancel, so a stale browser poll stops updating the UI.
    pub(crate) attempt: u64,
    pub(crate) starting: bool,
    pub(crate) code: Option<crate::backend::oauth::DeviceCode>,
    pub(crate) error: Option<String>,
}

/// Progress of the Connect YouTube / Test connection flow in Settings.
#[derive(Clone, Default)]
pub(crate) enum Connect {
    #[default]
    Idle,
    /// Steps run 1..=3 in the background: profile, session, feed.
    Running(u8),
    /// The step that failed, and why.
    Failed { step: u8, error: String },
    /// Everything passed; `me` is what YouTube showed for the account.
    Done { me: Me },
}

/// Which page the first-run/login modal shows.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum WelcomePanel {
    #[default]
    Choices,
    Cookies,
    Import,
}

/// Progress and result of importing a data export into the local stores.
#[derive(Clone, Default)]
pub(crate) enum DataImportState {
    #[default]
    Idle,
    Loading,
    Preview { parsed: Arc<import::ParsedImport>, summary: import::ImportSummary },
    Failed(String),
    Done(import::ImportSummary),
}

/// The Connect panel's three checks, in order.
pub(crate) const PROBE_STEPS: [&str; 3] = ["Browser profile found", "YouTube session valid", "Subscription feed reachable"];
const DEVICE_PROBE_STEPS: [&str; 3] = ["Google sign-in found", "Google token accepted", "Subscription feed reachable"];

impl Connect {
    /// The three checks with their marks, shown while they run and after they finished.
    pub(crate) fn steps(&self, device: bool) -> Vec<AnyElement> {
        let labels = if device { &DEVICE_PROBE_STEPS } else { &PROBE_STEPS };
        (0..labels.len())
            .map(|i| {
                let n = i as u8 + 1;
                let (mark, mark_color) = match self {
                    Connect::Running(s) if *s > n => ("✓", themed(TEXT)),
                    Connect::Running(s) if *s == n => ("…", themed(ACCENT_TEXT)),
                    Connect::Failed { step, .. } if *step > n => ("✓", themed(TEXT)),
                    Connect::Failed { step, .. } if *step == n => ("✕", themed(ERROR)),
                    Connect::Done { .. } => ("✓", themed(TEXT)),
                    _ => ("·", themed(MUTED)),
                };
                let reached = match self {
                    Connect::Running(s) => *s >= n,
                    Connect::Failed { step, .. } => *step >= n,
                    Connect::Done { .. } => true,
                    Connect::Idle => false,
                };
                div()
                    .px_4()
                    .py(px(1.))
                    .flex()
                    .gap_2()
                    .text_sm()
                    .child(div().w(px(14.)).flex_none().text_color(mark_color).child(mark))
                    .child(div().text_color(if reached { themed(TEXT) } else { themed(MUTED) }).child(labels[i]))
                    .into_any_element()
            })
            .collect()
    }
}

/// A video saved with Download: listed in the Downloads tab and played from its file.
#[derive(Clone, Serialize, serde::Deserialize)]
pub(crate) struct Saved {
    pub(crate) video: Video,
    pub(crate) path: String,
    #[serde(default)]
    pub(crate) kind: DownloadKind,
}

/// Keep only persisted entries whose saved file is still a regular file.
pub(crate) fn present_saved(saved: Vec<Saved>) -> Vec<Saved> {
    saved.into_iter().filter(Saved::present).collect()
}

impl Saved {
    pub(crate) fn key(&self) -> DownloadKey {
        (self.video.id.clone(), self.kind)
    }

    /// Whether the saved file is still a regular file (not a missing path or a directory).
    pub(crate) fn present(&self) -> bool {
        std::path::Path::new(&self.path).is_file()
    }

    /// The persisted library, filtered to files that still exist. Runs off the UI thread;
    /// `prune_library` rechecks files later.
    pub(crate) fn load() -> Vec<Saved> {
        present_saved(store::load_data("downloads").unwrap_or_default())
    }
}

/// The sleep timer: pause at a time, or let the playing video end without starting another.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Sleep {
    At(Instant),
    EndOfVideo,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum DownloadState {
    Queued,
    Downloading,
    Completed,
    Failed,
    Cancelled,
}

/// Whether a download saves the video or only its audio.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, serde::Serialize, serde::Deserialize)]
pub(crate) enum DownloadKind {
    #[default]
    Video,
    Audio,
}

impl DownloadKind {
    pub(crate) fn bit(self) -> u8 {
        match self {
            DownloadKind::Video => 1,
            DownloadKind::Audio => 2,
        }
    }
}

/// Identifies one saved download: the video and whether it is the video or audio file.
pub(crate) type DownloadKey = (String, DownloadKind);

/// A failed job written to `failed_downloads.json`, so it survives restarting the app.
#[derive(Clone, Serialize, serde::Deserialize)]
pub(crate) struct SavedFailed {
    pub(crate) video: Video,
    pub(crate) kind: DownloadKind,
    pub(crate) error: String,
    #[serde(default)]
    pub(crate) batch: Option<DownloadBatch>,
}

/// The playlist or channel a batch of downloads came from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
pub(crate) struct DownloadBatch {
    pub(crate) id: u64,
    pub(crate) label: String,
    pub(crate) kind: DownloadKind,
    pub(crate) index: usize,
    pub(crate) total: usize,
}

#[derive(Clone)]
pub(crate) struct Download {
    pub(crate) video: Video,
    pub(crate) kind: DownloadKind,
    pub(crate) state: DownloadState,
    pub(crate) progress: f32,
    pub(crate) detail: Option<String>,
    pub(crate) result: Option<Result<String, String>>,
    pub(crate) batch: Option<DownloadBatch>,
    pub(crate) cancel_requested: bool,
    pub(crate) attempt: u64,
    pub(crate) cancel: Arc<std::sync::atomic::AtomicBool>,
}

impl Download {
    fn new(video: Video, kind: DownloadKind, batch: Option<DownloadBatch>, attempt: u64) -> Self {
        Self {
            video,
            kind,
            state: DownloadState::Queued,
            progress: 0.,
            detail: None,
            result: None,
            batch,
            cancel_requested: false,
            attempt,
            cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }
    }

    pub(crate) fn is_pending(&self) -> bool {
        matches!(self.state, DownloadState::Queued | DownloadState::Downloading)
    }

    pub(crate) fn status(&self) -> String {
        match self.state {
            DownloadState::Queued => "Queued for download".into(),
            DownloadState::Downloading if self.cancel_requested => "Cancelling download…".into(),
            DownloadState::Downloading => format!("Downloading… {:.0}%", self.progress),
            DownloadState::Completed => match &self.result {
                Some(Ok(file)) => format!("Downloaded to {file}"),
                _ => "Download complete".into(),
            },
            DownloadState::Failed => match &self.result {
                Some(Err(e)) => format!("Download failed: {e}"),
                _ => "Download failed".into(),
            },
            DownloadState::Cancelled => "Download cancelled".into(),
        }
    }
}

#[derive(Clone)]
pub(crate) struct DownloadBatchSummary {
    id: u64,
    pub(crate) label: String,
    pub(crate) kind: DownloadKind,
    pub(crate) total: usize,
    pub(crate) completed: usize,
    pub(crate) active: usize,
    pub(crate) queued: usize,
    pub(crate) failed: usize,
    pub(crate) cancelled: usize,
}

pub(crate) enum DownloadFinish {
    Completed(Video, DownloadKind, String),
    Failed,
    Cancelled,
    Ignored,
}

/// The app-wide download queue. Jobs are kept in FIFO order; the GpuTube layer starts up to two
/// Downloading jobs at a time. Completed downloads are also written to `library` and remain here
/// for batch progress until removed/deleted.
#[derive(Default)]
pub(crate) struct DownloadQueue {
    pub(crate) jobs: Vec<Download>,
    next_attempt: u64,
    next_batch: u64,
}

impl DownloadQueue {
    fn fresh_attempt(&mut self) -> u64 {
        self.next_attempt = self.next_attempt.wrapping_add(1);
        if self.next_attempt == 0 {
            self.next_attempt = 1;
        }
        self.next_attempt
    }

    pub(crate) fn fresh_batch(&mut self) -> u64 {
        self.next_batch = self.next_batch.wrapping_add(1);
        self.next_batch
    }

    pub(crate) fn pending_job(&self, id: &str, kind: DownloadKind) -> Option<&Download> {
        self.jobs
            .iter()
            .find(|j| j.video.id == id && j.kind == kind && j.state == DownloadState::Downloading)
            .or_else(|| self.jobs.iter().find(|j| j.video.id == id && j.kind == kind && j.state == DownloadState::Queued))
    }

    pub(crate) fn active_label(&self, id: &str, kind: DownloadKind) -> Option<String> {
        self.jobs
            .iter()
            .find(|j| j.video.id == id && j.kind == kind && j.is_pending())
            .map(Download::status)
    }

    pub(crate) fn is_busy_or_done(&self, id: &str, kind: DownloadKind) -> bool {
        self.jobs.iter().any(|j| {
            j.video.id == id
                && j.kind == kind
                && matches!(j.state, DownloadState::Queued | DownloadState::Downloading | DownloadState::Completed)
        })
    }

    pub(crate) fn pending_count(&self) -> usize {
        self.jobs.iter().filter(|j| j.is_pending()).count()
    }

    pub(crate) fn active_count(&self) -> usize {
        self.jobs.iter().filter(|j| j.state == DownloadState::Downloading).count()
    }

    pub(crate) fn has_visible_jobs(&self) -> bool {
        self.jobs.iter().any(|j| j.state != DownloadState::Completed)
    }

    /// Add a video unless it is already downloaded, queued, active or completed. A failed or
    /// cancelled job for the same video is retried in place; `batch` replaces its metadata.
    pub(crate) fn enqueue(&mut self, video: Video, kind: DownloadKind, batch: Option<DownloadBatch>, downloaded: bool) -> bool {
        if downloaded || self.is_busy_or_done(&video.id, kind) {
            return false;
        }
        let attempt = self.fresh_attempt();
        if let Some(job) = self.jobs.iter_mut().find(|j| j.video.id == video.id && j.kind == kind) {
            *job = Download::new(video, kind, batch, attempt);
        } else {
            self.jobs.push(Download::new(video, kind, batch, attempt));
        }
        true
    }

    /// Remove the completed job for exactly this file, leaving any newer job for the same key.
    pub(crate) fn remove_completed(&mut self, id: &str, kind: DownloadKind, path: &str) -> bool {
        let before = self.jobs.len();
        self.jobs.retain(|j| {
            !(j.video.id == id
                && j.kind == kind
                && j.state == DownloadState::Completed
                && j.result.as_ref().and_then(|r| r.as_ref().ok()).is_some_and(|p| p.as_str() == path))
        });
        self.jobs.len() != before
    }

    /// Queue a whole playlist/channel batch with one pass over existing jobs.
    pub(crate) fn enqueue_batch(&mut self, videos: Vec<Video>, downloaded: &HashSet<&str>, label: &str, kind: DownloadKind) -> (usize, usize) {
        let busy: HashSet<(String, DownloadKind)> = self
            .jobs
            .iter()
            .filter(|j| matches!(j.state, DownloadState::Queued | DownloadState::Downloading | DownloadState::Completed))
            .map(|j| (j.video.id.clone(), j.kind))
            .collect();
        let mut replace: HashMap<(String, DownloadKind), usize> = self
            .jobs
            .iter()
            .enumerate()
            .filter(|(_, j)| matches!(j.state, DownloadState::Failed | DownloadState::Cancelled))
            .map(|(i, j)| ((j.video.id.clone(), j.kind), i))
            .collect();
        let mut seen = HashSet::new();
        let mut queued = Vec::new();
        let mut skipped = 0usize;
        for video in videos {
            let key = (video.id.clone(), kind);
            if downloaded.contains(video.id.as_str()) || busy.contains(&key) || !seen.insert(key) {
                skipped += 1;
            } else {
                queued.push(video);
            }
        }
        let total = queued.len();
        let batch_id = self.fresh_batch();
        let mut added = 0usize;
        for (i, video) in queued.into_iter().enumerate() {
            let key = (video.id.clone(), kind);
            let attempt = self.fresh_attempt();
            let batch = Some(DownloadBatch { id: batch_id, label: label.to_string(), kind, index: i + 1, total });
            let job = Download::new(video, kind, batch, attempt);
            if let Some(idx) = replace.remove(&key) {
                self.jobs[idx] = job;
            } else {
                self.jobs.push(job);
            }
            added += 1;
        }
        (added, skipped)
    }

    pub(crate) fn next_queued(&self) -> Option<usize> {
        self.jobs.iter().position(|j| j.state == DownloadState::Queued)
    }

    pub(crate) fn mark_downloading(&mut self, index: usize) -> Option<(Video, DownloadKind, u64, Arc<std::sync::atomic::AtomicBool>)> {
        let job = self.jobs.get_mut(index)?;
        if job.state != DownloadState::Queued {
            return None;
        }
        job.state = DownloadState::Downloading;
        job.progress = 0.;
        job.detail = None;
        job.cancel_requested = false;
        Some((job.video.clone(), job.kind, job.attempt, job.cancel.clone()))
    }

    pub(crate) fn update_progress(&mut self, id: &str, attempt: u64, progress: f32, detail: Option<String>) -> bool {
        let Some(job) = self.jobs.iter_mut().find(|j| j.video.id == id && j.attempt == attempt) else { return false };
        if job.state != DownloadState::Downloading || job.cancel_requested {
            return false;
        }
        job.progress = progress.clamp(0., 100.);
        job.detail = detail;
        true
    }

    pub(crate) fn cancel(&mut self, attempt: u64) -> bool {
        let Some(job) = self.jobs.iter_mut().find(|j| j.attempt == attempt) else { return false };
        match job.state {
            DownloadState::Queued => {
                job.state = DownloadState::Cancelled;
                job.cancel_requested = false;
                true
            }
            DownloadState::Downloading if !job.cancel_requested => {
                job.cancel_requested = true;
                job.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                true
            }
            _ => false,
        }
    }

    pub(crate) fn retry(&mut self, attempt: u64) -> bool {
        let Some(i) = self.jobs.iter().position(|j| j.attempt == attempt) else { return false };
        if !matches!(self.jobs[i].state, DownloadState::Failed | DownloadState::Cancelled) {
            return false;
        }
        let video = self.jobs[i].video.clone();
        let kind = self.jobs[i].kind;
        let batch = self.jobs[i].batch.clone();
        let attempt = self.fresh_attempt();
        self.jobs[i] = Download::new(video, kind, batch, attempt);
        true
    }

    /// Retry every failed job, leaving queued/active jobs untouched.
    pub(crate) fn retry_failed(&mut self) -> usize {
        let attempts: Vec<u64> = self.jobs.iter().filter(|j| j.state == DownloadState::Failed).map(|j| j.attempt).collect();
        attempts.into_iter().filter(|&attempt| self.retry(attempt)).count()
    }

     pub(crate) fn remove(&mut self, attempt: u64) -> bool {
         let Some(i) = self.jobs.iter().position(|j| j.attempt == attempt) else { return false };
         if self.jobs[i].is_pending() {
             return false;
         }
         self.jobs.remove(i);
         true
     }

     /// Failed jobs only: queued/active work and completed files have their own stores.
     pub(crate) fn failed_jobs(&self) -> Vec<SavedFailed> {
         self.jobs
             .iter()
             .filter(|j| j.state == DownloadState::Failed)
             .map(|j| SavedFailed {
                 video: j.video.clone(),
                 kind: j.kind,
                 error: match &j.result {
                     Some(Err(e)) => e.clone(),
                     _ => "Download failed".into(),
                 },
                 batch: j.batch.clone(),
             })
             .collect()
     }

     /// Bring back failed jobs after a restart; batches keep their grouping and order.
     pub(crate) fn restore_failed(&mut self, jobs: Vec<SavedFailed>) {
         let mut batch_ids = HashMap::new();
         for saved in jobs {
             let batch = saved.batch.map(|b| {
                 let id = *batch_ids.entry(b.id).or_insert_with(|| self.fresh_batch());
                 DownloadBatch { id, ..b }
             });
             let attempt = self.fresh_attempt();
             let mut job = Download::new(saved.video, saved.kind, batch, attempt);
             job.state = DownloadState::Failed;
             job.result = Some(Err(saved.error));
             self.jobs.push(job);
         }
     }

    pub(crate) fn finish(&mut self, id: &str, attempt: u64, result: Result<String, String>) -> DownloadFinish {
        let Some(job) = self.jobs.iter_mut().find(|j| j.video.id == id && j.attempt == attempt) else {
            return DownloadFinish::Ignored;
        };
        if job.state != DownloadState::Downloading {
            return DownloadFinish::Ignored;
        }
        let cancelled = job.cancel_requested || result.as_ref().is_err_and(|e| e == "Cancelled");
        if cancelled {
            job.state = DownloadState::Cancelled;
            job.cancel_requested = false;
            return DownloadFinish::Cancelled;
        }
        match result {
            Ok(path) => {
                job.state = DownloadState::Completed;
                job.progress = 100.;
                job.result = Some(Ok(path.clone()));
                DownloadFinish::Completed(job.video.clone(), job.kind, path)
            }
            Err(e) => {
                job.state = DownloadState::Failed;
                job.result = Some(Err(e));
                DownloadFinish::Failed
            }
        }
    }

    pub(crate) fn batch_summaries(&self) -> Vec<DownloadBatchSummary> {
        let mut out: Vec<DownloadBatchSummary> = Vec::new();
        for job in &self.jobs {
            let Some(batch) = &job.batch else { continue };
            let idx = match out.iter().position(|s| s.id == batch.id) {
                Some(idx) => idx,
                None => {
                    out.push(DownloadBatchSummary {
                        id: batch.id,
                        label: batch.label.clone(),
                        kind: batch.kind,
                        total: batch.total,
                        completed: 0,
                        active: 0,
                        queued: 0,
                        failed: 0,
                        cancelled: 0,
                    });
                    out.len() - 1
                }
            };
            let summary = &mut out[idx];
            summary.total = summary.total.max(batch.total);
            match job.state {
                DownloadState::Completed => summary.completed += 1,
                DownloadState::Downloading => summary.active += 1,
                DownloadState::Queued => summary.queued += 1,
                DownloadState::Failed => summary.failed += 1,
                DownloadState::Cancelled => summary.cancelled += 1,
            }
        }
        out
    }
}

/// A draggable 5px bar between two panes.
/// A list that failed (most often without a login) may load again after the login changed.
pub(crate) fn clear_failed<T>(load: &mut Load<T>) {
    if matches!(load, Load::Failed(_)) {
        *load = Load::Idle;
    }
}

/// Friendlier wording for a session YouTube rejected: the browser cookies expired.
/// Whether a list's error reads like a login problem (and not, say, a network one).
pub(crate) fn looks_like_login_error(error: &str) -> bool {
    let e = error.to_lowercase();
    ["sign in", "sign-in", "log in", "login", "cookie", "unauthorized", "403"].iter().any(|p| e.contains(p))
}

pub(crate) fn session_hint(error: String) -> String {
    if error.contains("no longer accepts") {
        error
    } else if error.contains("cookies database") {
        "Couldn't find that browser's profile: is it installed, and has it been opened once?".into()
    } else if error.contains("no YouTube login cookies") {
        "That browser has no YouTube login cookies: open youtube.com in it while signed in, then try again (signing in only at accounts.google.com is not enough; Chromium browsers also need an unlocked keyring).".into()
    } else if error.contains("no longer valid") {
        // yt-dlp's wording when YouTube rotated the cookies it was given.
        crate::backend::account::SIGNED_OUT.into()
    } else if error.contains("refused") || error.to_lowercase().contains("sign in") {
        format!("{error} — your YouTube session may have expired; sign in to YouTube in your browser, then try again")
    } else {
        error
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::account::SIGNED_OUT;

    #[test]
    fn chapter_filter_preserves_original_seek_targets_and_order() {
        let chapters = vec![(0., "Intro".into()), (61.5, "Part One".into()), (124., "Outro".into()), (3601., "PART Two".into())];
        let matches = chapter_matches(&chapters, "  pArt ");
        assert_eq!(matches, vec![1, 3]);
        assert_eq!(chapters[matches[0]].0, 61.5);
        assert_eq!(chapter_matches(&chapters, "1:00:01"), vec![3]);
        assert_eq!(chapter_matches(&chapters, "  "), vec![0, 1, 2, 3]);
        assert!(chapter_matches(&chapters, "missing").is_empty());
        assert!(chapter_matches(&[], "").is_empty());
    }

    #[test]
    fn unnamed_chapters_keep_their_original_numbers_when_filtered() {
        let chapters = vec![(0., "Intro".into()), (12., "  ".into()), (30., String::new())];
        assert_eq!(chapter_matches(&chapters, "chapter 3"), vec![2]);
        assert_eq!(chapter_title(1, &chapters[1].1), "Chapter 2");
    }

    #[test]
    fn a_login_youtube_no_longer_accepts_is_a_login_problem() {
        assert!(looks_like_login_error(SIGNED_OUT));
        // Said once, not wrapped in a second hint.
        assert_eq!(session_hint(SIGNED_OUT.to_string()), SIGNED_OUT);
    }

    #[test]
    fn yt_dlps_rotated_cookies_get_the_same_message() {
        let yt_dlp = "The provided YouTube account cookies are no longer valid";
        assert!(looks_like_login_error(yt_dlp));
        assert_eq!(session_hint(yt_dlp.to_string()), SIGNED_OUT);
    }

    #[test]
    fn long_comments_clamp_to_lines_and_characters() {
        assert_eq!(comment_clamp_text("short", 5, 400), None);
        assert_eq!(comment_clamp_text("a\nb\nc", 2, 400).as_deref(), Some("a\nb…"));
        let long = "word ".repeat(200);
        let clamped = comment_clamp_text(&long, 5, 400).unwrap();
        assert!(clamped.chars().count() <= 401 && clamped.ends_with("word…"));
        assert!(comment_clamp_text(&"é".repeat(500), 5, 400).is_some());
    }

    #[test]
    fn replies_nest_under_the_reply_they_answer() {
        let c = |author: &str, text: &str| Comment { author: author.into(), text: text.into(), ..Default::default() };
        let list = vec![
            c("@ann", "first"),
            c("@bob", "@ann agreed"),
            c("@cat", "unrelated"),
            c("@ann", "@bob, thanks"),
            c("@dan", "@nobody hi"),
            c("@bob", "@ann np"),
            c("@ann", "@bob ok"),
        ];
        assert_eq!(reply_parents(&list), vec![None, Some(0), None, Some(1), None, Some(1), Some(1)]);
        let tree = ReplyTree::new(&list);
        assert_eq!(tree.len, list.len());
        assert_eq!(tree.roots, vec![0, 2, 4]);
        assert_eq!(tree.children[0], vec![1]);
        assert_eq!(tree.children[1], vec![3, 5, 6]);
    }

    #[test]
    fn history_rows_without_days_are_plain_rows() {
        let video = |id: &str| Video {
            id: id.into(),
            title: id.into(),
            channel: None,
            channel_url: None,
            duration: None,
            short: false,
            views: None,
            watched: None,
            live: false,
        };
        let videos = [video("a"), video("b")];
        let rows = history_rows(&videos);
        assert!(matches!(rows[0], HistoryRow::Video(0)));
        assert!(matches!(rows[1], HistoryRow::Video(1)));
        assert_eq!(rows.len(), 2);
    }

    #[test]
    fn history_rows_put_one_heading_before_each_day() {
        let video = |id: &str, watched: Option<&str>| Video {
            id: id.into(),
            title: id.into(),
            channel: None,
            channel_url: None,
            duration: None,
            short: false,
            views: None,
            watched: watched.map(String::from),
            live: false,
        };
        let videos = [video("a", Some("Dec 5")), video("b", Some("Dec 5")), video("c", Some("Dec 4")), video("d", None), video("e", None)];
        let rows = history_rows(&videos);
        assert!(matches!(&rows[0], HistoryRow::Day(d) if d == "Dec 5"));
        assert!(matches!(rows[1], HistoryRow::Video(0)));
        assert!(matches!(rows[2], HistoryRow::Video(1)));
        assert!(matches!(&rows[3], HistoryRow::Day(d) if d == "Dec 4"));
        assert!(matches!(rows[4], HistoryRow::Video(2)));
        assert!(matches!(rows[5], HistoryRow::Video(3)));
        assert!(matches!(rows[6], HistoryRow::Video(4)));
        assert_eq!(rows.len(), 7);
    }

    fn download_video(id: &str) -> Video {
        Video {
            id: id.into(),
            title: format!("Video {id}"),
            channel: None,
            channel_url: None,
            duration: None,
            short: false,
            views: None,
            watched: None,
            live: false,
        }
    }

    #[test]
    fn download_batch_enqueue_skips_duplicates_and_replaces_failed_jobs() {
        let mut queue = DownloadQueue::default();
        assert!(queue.enqueue(download_video("a"), DownloadKind::Video, None, false));
        let (_, _, attempt, _) = queue.mark_downloading(0).unwrap();
        assert!(matches!(queue.finish("a", attempt, Err("network up".into())), DownloadFinish::Failed));
        let downloaded: HashSet<&str> = ["c"].into_iter().collect();
        let (added, skipped) =
            queue.enqueue_batch(vec![download_video("a"), download_video("a"), download_video("b"), download_video("c")], &downloaded, "Playlist", DownloadKind::Video);
        assert_eq!((added, skipped), (2, 2));
        assert_eq!(queue.jobs.len(), 2);
        let batches: Vec<_> = queue.jobs.iter().map(|j| j.batch.as_ref().unwrap()).collect();
        assert_eq!((batches[0].index, batches[0].total), (1, 2));
        assert_eq!((batches[1].index, batches[1].total), (2, 2));
        assert_eq!(batches[0].id, batches[1].id);
        assert!(queue.jobs.iter().all(|j| j.state == DownloadState::Queued && j.kind == DownloadKind::Video));
    }

    #[test]
    fn removing_a_completed_download_leaves_other_jobs_alone() {
        let mut queue = DownloadQueue::default();
        assert!(queue.enqueue(download_video("a"), DownloadKind::Video, None, false));
        let (_, _, attempt, _) = queue.mark_downloading(0).unwrap();
        assert!(matches!(queue.finish("a", attempt, Ok("/tmp/old.mp4".into())), DownloadFinish::Completed(_, _, _)));
        assert!(!queue.remove_completed("a", DownloadKind::Video, "/tmp/new.mp4"));
        assert_eq!(queue.jobs.len(), 1);
        assert!(queue.remove_completed("a", DownloadKind::Video, "/tmp/old.mp4"));
        assert!(queue.jobs.is_empty());
        assert!(queue.enqueue(download_video("b"), DownloadKind::Video, None, false));
        assert!(!queue.remove_completed("b", DownloadKind::Video, "/tmp/b.mp4"));
        assert_eq!(queue.jobs.len(), 1);
    }

    #[test]
    fn download_queue_skips_duplicates_and_limits_by_state() {
        let mut queue = DownloadQueue::default();
        let next = std::cell::Cell::new(0);
        let batch = |kind, i, total| Some(DownloadBatch {
            id: next.replace(next.get() + 1),
            label: "Playlist".into(),
            kind,
            index: i,
            total,
        });
        assert!(queue.enqueue(download_video("a"), DownloadKind::Audio, batch(DownloadKind::Audio, 1, 2), false));
        assert!(queue.enqueue(download_video("a"), DownloadKind::Video, None, false));
        assert!(!queue.enqueue(download_video("a"), DownloadKind::Video, None, false));
        assert!(!queue.enqueue(download_video("b"), DownloadKind::Video, None, true));
        assert!(queue.enqueue(download_video("b"), DownloadKind::Video, batch(DownloadKind::Video, 2, 2), false));
        assert_eq!(queue.pending_count(), 3);
        let (_, kind_a, attempt_a, cancel_a) = queue.mark_downloading(0).unwrap();
        assert_eq!(kind_a, DownloadKind::Audio);
        let (_, kind_av, attempt_av, _) = queue.mark_downloading(1).unwrap();
        assert_eq!(kind_av, DownloadKind::Video);
        let (_, _, attempt_b, _) = queue.mark_downloading(2).unwrap();
        assert!(queue.update_progress("a", attempt_a, 42., Some("1 MiB/s".into())));
        assert!(queue.cancel(attempt_a));
        assert!(cancel_a.load(std::sync::atomic::Ordering::Relaxed));
        let finish = queue.finish("a", attempt_a, Err("Cancelled".into()));
        assert!(matches!(finish, DownloadFinish::Cancelled));
        fn audio_job(q: &DownloadQueue) -> &Download {
            q.jobs.iter().find(|j| j.video.id == "a" && j.kind == DownloadKind::Audio).unwrap()
        }
        assert_eq!(audio_job(&queue).state, DownloadState::Cancelled);
        assert!(queue.retry(attempt_a));
        assert_eq!(audio_job(&queue).state, DownloadState::Queued);
        let audio_idx = queue.jobs.iter().position(|j| j.video.id == "a" && j.kind == DownloadKind::Audio).unwrap();
        let (_, _, attempt_a2, _) = queue.mark_downloading(audio_idx).unwrap();
        assert!(matches!(queue.finish("a", attempt_a2, Err("network down".into())), DownloadFinish::Failed));
        assert_eq!(audio_job(&queue).state, DownloadState::Failed);
        assert!(queue.retry(attempt_a2));
        assert_eq!(audio_job(&queue).state, DownloadState::Queued);
        assert!(matches!(queue.finish("b", attempt_b, Ok("/tmp/b.mp4".into())), DownloadFinish::Completed(_, DownloadKind::Video, _)));
        assert_eq!(queue.jobs.iter().find(|j| j.video.id == "b").unwrap().state, DownloadState::Completed);
        assert_eq!(queue.pending_job("a", DownloadKind::Video).unwrap().kind, DownloadKind::Video);
        assert!(queue.is_busy_or_done("a", DownloadKind::Video));
        assert!(queue.is_busy_or_done("a", DownloadKind::Audio));
        assert!(queue.has_visible_jobs());
        let summary = queue.batch_summaries();
        assert_eq!(summary.len(), 2);
        let audio = summary.iter().find(|s| s.kind == DownloadKind::Audio).unwrap();
        assert_eq!((audio.completed, audio.queued, audio.total), (0, 1, 2));
        let video = summary.iter().find(|s| s.kind == DownloadKind::Video).unwrap();
        assert_eq!((video.completed, video.queued, video.total), (1, 0, 2));
        assert!(!queue.remove(attempt_av));
        assert!(queue.cancel(attempt_av));
        assert!(matches!(queue.finish("a", attempt_av, Err("Cancelled".into())), DownloadFinish::Cancelled));
        assert!(queue.remove(attempt_av));
        let queued_audio = audio_job(&queue).attempt;
        assert!(queue.cancel(queued_audio));
        assert!(queue.remove(queued_audio));
        assert!(!queue.has_visible_jobs());

        let mut same_title = DownloadQueue::default();
        for (id, batch_id) in [("a", 1), ("b", 2)] {
            let batch = Some(DownloadBatch { id: batch_id, label: "Playlist".into(), kind: DownloadKind::Video, index: 1, total: 1 });
            assert!(same_title.enqueue(download_video(id), DownloadKind::Video, batch, false));
        }
        let summaries = same_title.batch_summaries();
        assert_eq!(summaries.len(), 2, "same-titled batches stay separate");
        assert!(summaries.iter().all(|s| s.total == 1 && s.queued == 1));
    }

     #[test]
     fn failed_downloads_survive_restore_and_retry() {
         let mut queue = DownloadQueue::default();
         let batch = Some(DownloadBatch { id: 7, label: "Playlist".into(), kind: DownloadKind::Video, index: 2, total: 3 });
         assert!(queue.enqueue(download_video("a"), DownloadKind::Video, batch, false));
         let (_, _, attempt, _) = queue.mark_downloading(0).unwrap();
         assert!(matches!(queue.finish("a", attempt, Err("HTTP 403".into())), DownloadFinish::Failed));
         let saved = queue.failed_jobs();
         assert_eq!(saved.len(), 1);
         let mut restored = DownloadQueue::default();
         restored.restore_failed(saved);
         assert_eq!(restored.jobs.len(), 1);
         let job = &restored.jobs[0];
         assert_eq!(job.state, DownloadState::Failed);
         assert_eq!(job.status(), "Download failed: HTTP 403");
         assert_eq!(job.batch.as_ref().unwrap().label, "Playlist");
         assert_eq!(restored.batch_summaries()[0].failed, 1);
         assert_eq!(restored.retry_failed(), 1);
         assert_eq!(restored.jobs[0].state, DownloadState::Queued);
         assert!(restored.failed_jobs().is_empty());
     }

     #[test]
     fn retry_failed_requeues_only_failed_jobs() {
        let mut queue = DownloadQueue::default();
        for id in ["a", "b", "c"] {
            assert!(queue.enqueue(download_video(id), DownloadKind::Video, None, false));
        }
        let (_, _, attempt_a, _) = queue.mark_downloading(0).unwrap();
        let (_, _, attempt_b, _) = queue.mark_downloading(1).unwrap();
        assert!(matches!(queue.finish("a", attempt_a, Err("HTTP 403".into())), DownloadFinish::Failed));
        assert!(matches!(queue.finish("b", attempt_b, Err("HTTP 403".into())), DownloadFinish::Failed));
        assert_eq!(queue.retry_failed(), 2);
        assert!(queue.jobs.iter().all(|j| j.state == DownloadState::Queued));
        assert_eq!(queue.retry_failed(), 0);
    }
}
