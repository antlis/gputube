use super::*;

/// Background job shared between yt-dlp and the UI poll task.
#[derive(Default)]
struct DownloadSink {
    progress: f32,
    detail: Option<String>,
    result: Option<Result<String, String>>,
}

/// Audio-only format; m4a needs no ffmpeg post-processing. Falls back to any audio-only stream.
const AUDIO_FORMAT: &str = "bestaudio[ext=m4a]/bestaudio";

/// Folder name for a playlist/channel batch; safe as one path component and never empty.
fn batch_dir_name(label: &str) -> String {
    let cleaned: String = label
        .chars()
        .map(|c| if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c })
        .take(120)
        .collect();
    let trimmed = cleaned.trim_matches(|c: char| c == '.' || c.is_whitespace());
    if trimmed.is_empty()
        || matches!(trimmed, "." | "..")
        || !matches!(std::path::Path::new(trimmed).components().next(), Some(std::path::Component::Normal(_)))
    {
        "Playlist".into()
    } else {
        trimmed.to_string()
    }
}

/// Publish the loaded library; if downloads changed while it loaded, keep those changes.
fn merge_loaded_library(current: &mut Vec<Saved>, loaded: Vec<Saved>, changed: bool) {
    if changed {
        let have: HashSet<DownloadKey> = current.iter().map(Saved::key).collect();
        current.extend(loaded.into_iter().filter(|s| !have.contains(&s.key())));
    } else {
        *current = loaded;
    }
}
/// Saved entries among `videos` whose cached presence is stale because the file is gone.
fn stale_download_keys(
    videos: &[Video],
    library: &[Saved],
    downloads_present: &HashMap<String, u8>,
    kind: DownloadKind,
) -> Vec<DownloadKey> {
    let ids: HashSet<&str> = videos.iter().map(|v| v.id.as_str()).collect();
    library
        .iter()
        .filter(|s| s.kind == kind && ids.contains(s.video.id.as_str()))
        .filter(|s| downloads_present.get(&s.video.id).is_some_and(|bits| bits & kind.bit() != 0))
        .filter(|s| !s.present())
        .map(Saved::key)
        .collect()
}

impl GpuTube {
    /// Keep failed jobs across restarts so they can still be retried.
    fn persist_failed_downloads(&self) {
        if self.library_loading {
            return;
        }
        let _ = store::save_data_queued("failed_downloads", self.downloads.failed_jobs());
    }

    fn save_library(&self) {
        if !self.library_loading {
            let _ = store::save_data_queued("downloads", self.library.clone());
        }
    }

    /// Publish the download library and failed jobs loaded off the UI thread.
    pub(crate) fn finish_library_load(
        &mut self,
        mut loaded: Vec<Saved>,
        failed: Vec<SavedFailed>,
        started_revision: u64,
        cx: &mut Context<Self>,
    ) {
        let changed_during_load = self.library_revision != started_revision;
        merge_loaded_library(&mut self.library, loaded, changed_during_load);
        let saved: HashSet<DownloadKey> = self.library.iter().map(Saved::key).collect();
        let jobs: HashSet<DownloadKey> = self.downloads.jobs.iter().map(|j| (j.video.id.clone(), j.kind)).collect();
        let failed = failed
            .into_iter()
            .filter(|f| {
                let key = (f.video.id.clone(), f.kind);
                !saved.contains(&key) && !jobs.contains(&key)
            })
            .collect();
        self.downloads.restore_failed(failed);
        self.downloads_present.clear();
        for saved in &self.library {
            *self.downloads_present.entry(saved.video.id.clone()).or_insert(0) |= saved.kind.bit();
        }
        self.library_loading = false;
        self.library_revision = self.library_revision.wrapping_add(1);
        if changed_during_load {
            self.save_library();
        }
        self.persist_failed_downloads();
        if self.tab == Tab::Downloads && !self.downloads_on() {
            let first = self.tab_list().first().copied().unwrap_or(Tab::Settings);
            self.select_tab(first, cx);
        } else {
            cx.notify();
        }
    }

    fn download_dir(&self) -> PathBuf {
        let home = dirs::home_dir().unwrap_or_default();
        match self.settings.download_dir.trim() {
            "" => dirs::download_dir().unwrap_or_else(|| home.join("Downloads")),
            d => d.strip_prefix("~/").map_or_else(|| PathBuf::from(d), |rest| home.join(rest)),
        }
    }

    /// Queue `video` with yt-dlp in the background, using the player's quality settings.
    pub(crate) fn download(&mut self, video: Video, cx: &mut Context<Self>) {
        self.download_kind(video, DownloadKind::Video, cx);
    }

    /// Queue an audio-only download for `video`.
    pub(crate) fn download_audio(&mut self, video: Video, cx: &mut Context<Self>) {
        self.download_kind(video, DownloadKind::Audio, cx);
    }

    fn download_kind(&mut self, video: Video, kind: DownloadKind, cx: &mut Context<Self>) {
        if self.downloads_deleting_keys.iter().any(|(id, k)| id == &video.id && *k == kind) {
            self.notice = Some("That download is being deleted; try again once it finishes.".into());
            cx.notify();
            return;
        }
        let stale = stale_download_keys(std::slice::from_ref(&video), &self.library, &self.downloads_present, kind);
        if !stale.is_empty() {
            self.forget_downloads(&stale);
        }
        let downloaded = self.is_downloaded_kind(&video.id, kind);
        if self.downloads.enqueue(video.clone(), kind, None, downloaded) {
            self.persist_failed_downloads();
            let what = if kind == DownloadKind::Audio { "Queued audio download" } else { "Queued download" };
            self.notice = Some(format!("{what}: {}", video.title));
            self.pump_downloads(cx);
        }
        cx.notify();
    }

    /// Queue the active playlist/channel list. Server lists are resolved completely in the
    /// background first; a local playlist is already in memory.
    pub(crate) fn download_all(&mut self, tab: Tab, kind: DownloadKind, cx: &mut Context<Self>) {
        let Some(group) = self.browser_ref(tab).open.clone() else { return };
        let label = group.title.clone();
        if tab == Tab::Playlists && self.local_data() {
            if let Some(p) = self.local_playlists.get(&group.id) {
                let videos = p.videos.clone();
                self.enqueue_download_batch(videos, label, kind, cx);
                return;
            }
        }
        let view = self.browser_ref(tab).view;
        let Some(page) = (match view {
            ChannelView::Shorts => Some("shorts"),
            ChannelView::Live => Some("streams"),
            ChannelView::Videos => Some("videos"),
            ChannelView::Playlists | ChannelView::About => None,
        }) else {
            return;
        };
        let url = match tab {
            Tab::Subscriptions => super::browse::channel_url(&group.url, page),
            _ => group.url.clone(),
        };
        self.fetch_download_batch(label, url, tab == Tab::Subscriptions, kind, cx);
    }

    /// Right-click Download playlist: queue every video in the playlist.
    pub(crate) fn download_playlist(&mut self, group: Group, kind: DownloadKind, cx: &mut Context<Self>) {
        self.close_playlist_menu();
        let label = group.title.clone();
        if self.local_data() {
            if let Some(p) = self.local_playlists.get(&group.id) {
                let videos = p.videos.clone();
                self.enqueue_download_batch(videos, label, kind, cx);
                return;
            }
        }
        self.fetch_download_batch(label, group.url.clone(), false, kind, cx);
    }

    /// Resolve a playlist or channel list in the background, then queue it for download.
    fn fetch_download_batch(&mut self, label: String, url: String, channel: bool, kind: DownloadKind, cx: &mut Context<Self>) {
        let cfg = self.cfg.clone();
        self.notice = Some(format!("Loading {label} for download…"));
        cx.notify();
        let task = blocking::unblock(move || {
            let mut out = Vec::new();
            let res = if channel {
                yt::group_videos_all(&cfg, &url, &mut |v| out.push(v))
            } else {
                yt::playlist_videos(&cfg, &url, &mut |v| out.push(v))
            };
            res.map(|()| out)
        });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            this.update(cx, |this, cx| match res {
                Ok(videos) => this.enqueue_download_batch(videos, label, kind, cx),
                Err(e) => {
                    this.notice = Some(format!("Couldn't list {label}: {e}"));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Add a batch of videos to the queue, skipping completed/queued/active duplicates.
    pub(crate) fn enqueue_download_batch(&mut self, videos: Vec<Video>, label: String, kind: DownloadKind, cx: &mut Context<Self>) {
        if videos.is_empty() {
            self.notice = Some(format!("No videos to download in {label}"));
            cx.notify();
            return;
        }
        let stale = stale_download_keys(&videos, &self.library, &self.downloads_present, kind);
        if !stale.is_empty() {
            self.forget_downloads(&stale);
        }
        let downloaded: HashSet<&str> = self
            .downloads_present
            .iter()
            .filter(|(_, bits)| **bits & kind.bit() != 0)
            .map(|(id, _)| id.as_str())
            .chain(
                self.downloads_deleting_keys
                    .iter()
                    .filter(|(_, k)| *k == kind)
                    .map(|(id, _)| id.as_str()),
            )
            .collect();
        let (added, skipped) = self.downloads.enqueue_batch(videos, &downloaded, &label, kind);
        self.persist_failed_downloads();
        if added > 0 {
            self.pump_downloads(cx);
        }
        self.notice = Some(match (added, skipped) {
            (0, _) => format!("Nothing new to download from {label} ({skipped} already downloaded or queued)"),
            (_, 0) => format!("Added {added} to download queue from {label}"),
            _ => format!("Added {added} to download queue · {skipped} already downloaded or queued"),
        });
        cx.notify();
    }

    /// Start queued jobs while the concurrency limit allows.
    pub(crate) fn pump_downloads(&mut self, cx: &mut Context<Self>) {
        const MAX_ACTIVE: usize = 2;
        while self.downloads.active_count() < MAX_ACTIVE {
            let Some(index) = self.downloads.next_queued() else { break };
            let batch = self.downloads.jobs.get(index).and_then(|j| j.batch.as_ref().map(|b| b.label.clone()));
            let Some((video, kind, attempt, cancel)) = self.downloads.mark_downloading(index) else { break };
            self.start_download(video, batch, kind, attempt, cancel, cx);
        }
    }

    fn start_download(&mut self, video: Video, batch: Option<String>, kind: DownloadKind, attempt: u64, cancel: Arc<std::sync::atomic::AtomicBool>, cx: &mut Context<Self>) {
        let base = self.download_dir();
        let dir = batch.map(|label| base.join(batch_dir_name(&label))).unwrap_or(base);
        let format = if kind == DownloadKind::Audio { AUDIO_FORMAT.to_string() } else { player::format(&self.settings) };
        let cfg = self.cfg.clone();
        let (url, title, id) = (video.url(), video.title.clone(), video.id.clone());
        let shared = Arc::new(Mutex::new(DownloadSink::default()));
        let sink = shared.clone();
        let cancel_worker = cancel.clone();
        blocking::unblock(move || {
            if let Err(e) = std::fs::create_dir_all(&dir) {
                sink.lock().unwrap().result = Some(Err(format!("cannot create {}: {e}", dir.display())));
                return;
            }
            let res = yt::download(&cfg, &url, &title, &format, &dir, cancel_worker, |p| {
                let mut sink = sink.lock().unwrap();
                sink.progress = p.percent;
                sink.detail = p.detail;
            });
            let mut sink = sink.lock().unwrap();
            sink.result = Some(res);
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(250)).await;
                let (progress, detail, result) = {
                    let sink = shared.lock().unwrap();
                    (sink.progress, sink.detail.clone(), sink.result.clone())
                };
                let done = result.is_some();
                let updated = this
                    .update(cx, |this, cx| {
                        if let Some(result) = result {
                            if let DownloadFinish::Completed(video, kind, path) = this.downloads.finish(&id, attempt, result) {
                                this.add_to_library(video, kind, path);
                            }
                            this.persist_failed_downloads();
                            this.pump_downloads(cx);
                        } else {
                            this.downloads.update_progress(&id, attempt, progress, detail);
                        }
                        cx.notify();
                    })
                    .is_ok();
                if !updated || done {
                    break;
                }
            }
        })
        .detach();
    }

    pub(crate) fn cancel_download(&mut self, attempt: u64, cx: &mut Context<Self>) {
        if self.downloads.cancel(attempt) {
            self.pump_downloads(cx);
            cx.notify();
        }
    }

    pub(crate) fn retry_download(&mut self, attempt: u64, cx: &mut Context<Self>) {
        if self.downloads.retry(attempt) {
            self.persist_failed_downloads();
            self.pump_downloads(cx);
            cx.notify();
        }
    }

    pub(crate) fn retry_failed_downloads(&mut self, cx: &mut Context<Self>) {
        if self.downloads.retry_failed() > 0 {
            self.persist_failed_downloads();
            self.pump_downloads(cx);
            cx.notify();
        }
    }

    pub(crate) fn remove_download_job(&mut self, attempt: u64, cx: &mut Context<Self>) {
        if self.downloads.remove(attempt) {
            self.persist_failed_downloads();
            self.after_download_removed(cx);
        }
    }

    fn after_download_removed(&mut self, cx: &mut Context<Self>) {
        if self.tab == Tab::Downloads && !self.downloads_on() {
            self.select_tab(self.tab_list()[0], cx);
        } else {
            cx.notify();
        }
    }

    /// The Downloads tab is on and has a queued/active/failed job or a completed download.
    pub(crate) fn downloads_on(&self) -> bool {
        self.settings.downloads_tab
            && (self.library_loading || self.downloads.has_visible_jobs() || !self.library.is_empty())
    }

    /// A finished download goes to the top of the library (replacing an older copy).
    pub(crate) fn add_to_library(&mut self, video: Video, kind: DownloadKind, path: String) {
        let id = video.id.clone();
        self.library.retain(|s| s.video.id != video.id || s.kind != kind);
        self.library.insert(0, Saved { video, path, kind });
        *self.downloads_present.entry(id).or_insert(0) |= kind.bit();
        self.library_revision = self.library_revision.wrapping_add(1);
        self.save_library();
    }

    /// Forget downloads whose file is gone (deleted or moved outside the app).
    pub(crate) fn prune_library(&mut self, cx: &mut Context<Self>) {
        if self.library.is_empty() || self.library_pruning || self.library_loading {
            return;
        }
        self.library_pruning = true;
        let revision = self.library_revision;
        let entries = self.library.clone();
        let task = blocking::unblock(move || {
            entries
                .into_iter()
                .filter(|saved| !saved.present())
                .map(|saved| (saved.key(), saved.path))
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let gone = task.await;
            this.update(cx, |this, cx| {
                this.library_pruning = false;
                if this.library_revision != revision {
                    this.prune_library(cx);
                    return;
                }
                let gone: HashSet<(&str, DownloadKind, &str)> =
                    gone.iter().map(|((id, kind), path)| (id.as_str(), *kind, path.as_str())).collect();
                let before = this.library.len();
                this.library.retain(|s| !gone.contains(&(s.video.id.as_str(), s.kind, s.path.as_str())));
                let removed = this.library.len() != before;
                if removed {
                    let saved: HashSet<DownloadKey> = this.library.iter().map(Saved::key).collect();
                    this.downloads
                        .jobs
                        .retain(|j| j.state != DownloadState::Completed || saved.contains(&(j.video.id.clone(), j.kind)));
                    this.downloads_selected.retain(|key| saved.contains(key));
                    this.library_revision = this.library_revision.wrapping_add(1);
                    this.save_library();
                }
                this.downloads_present.clear();
                for saved in &this.library {
                    *this.downloads_present.entry(saved.video.id.clone()).or_insert(0) |= saved.kind.bit();
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Downloaded files currently selected in the Downloads tab, in library order.
    pub(crate) fn selected_download_keys(&self) -> Vec<DownloadKey> {
        self.library
            .iter()
            .filter(|s| self.downloads_selected.contains(&s.key()))
            .map(Saved::key)
            .collect()
    }

    /// Ask before removing one downloaded file from disk.
    pub(crate) fn request_delete_download(&mut self, id: &str, kind: DownloadKind, cx: &mut Context<Self>) {
        if !self.downloads_deleting && self.library.iter().any(|s| s.video.id == id && s.kind == kind) {
            self.confirm_delete_download = Some(vec![(id.to_string(), kind)]);
            self.sync_embed();
            cx.notify();
        }
    }

    /// Ask before removing the Ctrl/Cmd-clicked downloads from disk.
    pub(crate) fn request_delete_selected_downloads(&mut self, cx: &mut Context<Self>) {
        let keys = self.selected_download_keys();
        if !self.downloads_deleting && !keys.is_empty() {
            self.confirm_delete_download = Some(keys);
            self.sync_embed();
            cx.notify();
        }
    }

    /// Ask before removing every completed download from disk.
    pub(crate) fn request_clean_all_downloads(&mut self, cx: &mut Context<Self>) {
        if !self.downloads_deleting && !self.library.is_empty() {
            self.confirm_delete_download = Some(self.library.iter().map(Saved::key).collect());
            self.sync_embed();
            cx.notify();
        }
    }

    /// Whether either download confirmation dialog is open.
    pub(crate) fn download_confirm_open(&self) -> bool {
        self.confirm_delete_download.is_some() || self.confirm_clear_downloads
    }

    /// Ask before clearing the completed-download list; files stay on disk.
    pub(crate) fn request_clear_downloads_list(&mut self, cx: &mut Context<Self>) {
        if !self.downloads_deleting && !self.library.is_empty() {
            self.confirm_clear_downloads = true;
            self.sync_embed();
            cx.notify();
        }
    }

    pub(crate) fn approve_clear_downloads_list(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.confirm_clear_downloads) {
            self.sync_embed();
            let keys: Vec<DownloadKey> = self.library.iter().map(Saved::key).collect();
            let removed = self.forget_downloads(&keys);
            if removed > 0 {
                self.notice = Some(match removed {
                    1 => "Cleared 1 download from the list; file kept on disk".into(),
                    n => format!("Cleared {n} downloads from the list; files kept on disk"),
                });
                self.after_download_removed(cx);
            } else {
                cx.notify();
            }
        }
    }

    pub(crate) fn cancel_clear_downloads_list(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.confirm_clear_downloads) {
            self.sync_embed();
            cx.notify();
        }
    }

    /// Forget completed downloads from the list without touching their files.
    fn forget_downloads(&mut self, keys: &[DownloadKey]) -> usize {
        if keys.is_empty() {
            return 0;
        }
        let key_set: HashSet<(&str, DownloadKind)> = keys.iter().map(|(id, kind)| (id.as_str(), *kind)).collect();
        let before = self.library.len();
        self.library.retain(|s| !key_set.contains(&(s.video.id.as_str(), s.kind)));
        let removed = before - self.library.len();
        if removed == 0 {
            return 0;
        }
        self.downloads
            .jobs
            .retain(|j| j.state != DownloadState::Completed || !key_set.contains(&(j.video.id.as_str(), j.kind)));
        self.downloads_selected.retain(|key| !key_set.contains(&(key.0.as_str(), key.1)));
        self.downloads_present.clear();
        for saved in &self.library {
            *self.downloads_present.entry(saved.video.id.clone()).or_insert(0) |= saved.kind.bit();
        }
        self.library_revision = self.library_revision.wrapping_add(1);
        self.save_library();
        removed
    }

    pub(crate) fn remove_download_from_list(&mut self, id: &str, kind: DownloadKind, cx: &mut Context<Self>) {
        if self.downloads_deleting {
            return;
        }
        let key = (id.to_string(), kind);
        if self.forget_downloads(std::slice::from_ref(&key)) > 0 {
            self.notice = Some("Removed download from the list; file kept on disk".into());
            self.after_download_removed(cx);
        }
    }

    pub(crate) fn remove_selected_downloads(&mut self, cx: &mut Context<Self>) {
        if self.downloads_deleting {
            return;
        }
        let keys = self.selected_download_keys();
        let removed = self.forget_downloads(&keys);
        if removed > 0 {
            self.notice = Some(match removed {
                1 => "Removed 1 download from the list; file kept on disk".into(),
                n => format!("Removed {n} downloads from the list; files kept on disk"),
            });
            self.after_download_removed(cx);
        }
    }

    /// Toggle a completed download in the Downloads tab selection (Ctrl/Cmd-click).
    pub(crate) fn toggle_download_selection(&mut self, id: &str, kind: DownloadKind, cx: &mut Context<Self>) {
        if !self.library.iter().any(|s| s.video.id == id && s.kind == kind) {
            return;
        }
        let key = (id.to_string(), kind);
        if !self.downloads_selected.remove(&key) {
            self.downloads_selected.insert(key);
        }
        cx.notify();
    }

    pub(crate) fn approve_delete_download(&mut self, cx: &mut Context<Self>) {
        let keys = self.confirm_delete_download.take().unwrap_or_default();
        self.sync_embed();
        self.delete_downloads(&keys, cx);
    }

    pub(crate) fn cancel_delete_download(&mut self, cx: &mut Context<Self>) {
        if self.confirm_delete_download.take().is_some() {
            self.sync_embed();
            cx.notify();
        }
    }

    /// Delete downloaded files off the UI thread, then forget the ones that are gone.
    fn delete_downloads(&mut self, keys: &[DownloadKey], cx: &mut Context<Self>) {
        if keys.is_empty() || self.downloads_deleting {
            return;
        }
        let key_set: HashSet<(&str, DownloadKind)> = keys.iter().map(|(id, kind)| (id.as_str(), *kind)).collect();
        let targets: Vec<(DownloadKey, String)> = self
            .library
            .iter()
            .filter(|s| key_set.contains(&(s.video.id.as_str(), s.kind)))
            .map(|s| (s.key(), s.path.clone()))
            .collect();
        if targets.is_empty() {
            return;
        }
        self.downloads_deleting = true;
        self.downloads_deleting_keys = targets.iter().map(|(key, _)| key.clone()).collect();
        let task = blocking::unblock(move || {
            targets
                .into_iter()
                .map(|(key, path)| {
                    let result = match std::fs::remove_file(&path) {
                        Ok(()) => Ok(true),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
                        Err(e) => Err(e.to_string()),
                    };
                    (key, path, result)
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let results = task.await;
            this.update(cx, |this, cx| this.finish_delete_downloads(results, cx))
                .ok();
        })
        .detach();
    }

    fn finish_delete_downloads(&mut self, results: Vec<(DownloadKey, String, Result<bool, String>)>, cx: &mut Context<Self>) {
        self.downloads_deleting = false;
        self.downloads_deleting_keys.clear();
        let total = results.len();
        let mut deleted = 0usize;
        let mut missing = 0usize;
        let mut deleted_path = None;
        let mut gone = Vec::new();
        let mut errors = Vec::new();
        for (key, path, result) in results {
            match result {
                Ok(true) => {
                    deleted += 1;
                    deleted_path.get_or_insert(path.clone());
                }
                Ok(false) => missing += 1,
                Err(e) => {
                    errors.push((path, e));
                    continue;
                }
            }
            self.downloads.remove_completed(&key.0, key.1, &path);
            gone.push((key, path));
        }
        let gone_set: HashSet<(&str, DownloadKind, &str)> = gone
            .iter()
            .map(|((id, kind), path)| (id.as_str(), *kind, path.as_str()))
            .collect();
        let removed: HashSet<DownloadKey> = self
            .library
            .iter()
            .filter(|s| gone_set.contains(&(s.video.id.as_str(), s.kind, s.path.as_str())))
            .map(Saved::key)
            .collect();
        self.library.retain(|s| !gone_set.contains(&(s.video.id.as_str(), s.kind, s.path.as_str())));
        self.downloads_selected.retain(|key| !removed.contains(key));
        if !removed.is_empty() {
            self.downloads_present.clear();
            for saved in &self.library {
                *self.downloads_present.entry(saved.video.id.clone()).or_insert(0) |= saved.kind.bit();
            }
            self.library_revision = self.library_revision.wrapping_add(1);
            self.save_library();
        }
        let gone = deleted + missing;
        self.notice = Some(if let Some((path, e)) = errors.first() {
            if total == 1 {
                format!("Couldn't delete {path}: {e}")
            } else {
                format!("Deleted {gone} of {total}; couldn't delete {path}: {e}")
            }
        } else if gone == 1 && deleted == 1 {
            format!("Deleted {}", deleted_path.unwrap_or_default())
        } else if gone == 1 {
            "Removed from Downloads".into()
        } else {
            format!("Deleted {gone} downloads")
        });
        if !removed.is_empty() {
            self.after_download_removed(cx);
        } else {
            cx.notify();
        }
    }

    /// Open the folder holding a completed download of `kind`.
    pub(crate) fn open_download_folder(&mut self, id: &str, kind: DownloadKind, cx: &mut Context<Self>) {
        let Some(saved) = self.library.iter().find(|s| s.video.id == id && s.kind == kind) else { return };
        let dir = std::path::Path::new(&saved.path).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        if dir.is_empty() {
            return;
        }
        if let Err(e) = platform::desktop::open_url(&dir) {
            self.notice = Some(format!("Couldn't open folder: {e}"));
            cx.notify();
        }
    }

    /// Whether this video's downloaded video file is present.
    pub(crate) fn is_downloaded(&self, id: &str) -> bool {
        self.is_downloaded_kind(id, DownloadKind::Video)
    }

    /// Whether this video's download of `kind` is present.
    pub(crate) fn is_downloaded_kind(&self, id: &str, kind: DownloadKind) -> bool {
        self.downloads_present.get(id).is_some_and(|bits| bits & kind.bit() != 0)
    }

    /// Debug/UI-test hook: play a local clip instead of fetching YouTube media.
    #[cfg(debug_assertions)]
    fn video_fixture() -> Option<String> {
        std::env::var("GPUTUBE_VIDEO_FIXTURE").ok().filter(|path| !path.is_empty())
    }

    /// What mpv plays for `video`: its downloaded video file when there is one, else its page.
    pub(crate) fn media_path(&self, video: &Video) -> String {
        #[cfg(debug_assertions)]
        if let Some(path) = Self::video_fixture() {
            return path;
        }
        self.library
            .iter()
            .find(|s| s.video.id == video.id && s.kind == DownloadKind::Video && self.is_downloaded(&video.id))
            .map_or_else(|| video.url(), |s| s.path.clone())
    }

    /// Check the local file once at playback time; a missing file is forgotten and streaming is used.
    pub(crate) fn playback_media_path(&mut self, video: &Video) -> String {
        #[cfg(debug_assertions)]
        if let Some(path) = Self::video_fixture() {
            return path;
        }
        let Some(saved) = self
            .library
            .iter()
            .find(|s| s.video.id == video.id && s.kind == DownloadKind::Video && self.is_downloaded(&video.id))
            .cloned()
        else {
            return video.url();
        };
        if saved.present() {
            return saved.path;
        }
        self.forget_downloads(&[saved.key()]);
        video.url()
    }
}

#[cfg(test)]
 mod tests {
    use super::{batch_dir_name, merge_loaded_library, stale_download_keys, DownloadKind, Saved, Video};
    use crate::app::present_saved;

    fn saved(path: String) -> Saved {
        Saved {
            video: Video {
                id: "vid".into(),
                title: "video".into(),
                channel: None,
                channel_url: None,
                duration: None,
                short: false,
                views: None,
                watched: None,
                live: false,
            },
            path,
            kind: DownloadKind::Video,
        }
    }

    fn saved_entry(id: &str, kind: DownloadKind) -> Saved {
        Saved {
            video: Video {
                id: id.into(),
                title: id.into(),
                channel: None,
                channel_url: None,
                duration: None,
                short: false,
                views: None,
                watched: None,
                live: false,
            },
            path: format!("/{id}"),
            kind,
        }
    }

    #[test]
    fn saved_downloads_require_a_regular_file() {
        let root = std::env::temp_dir().join(format!("gputube-saved-present-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("video.mp4");
        let dir = root.join("folder");
        std::fs::write(&file, b"x").unwrap();
        std::fs::create_dir(&dir).unwrap();
        let kept = present_saved(vec![
            saved(file.to_string_lossy().into_owned()),
            saved(dir.to_string_lossy().into_owned()),
            saved(root.join("missing").to_string_lossy().into_owned()),
        ]);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].path, file.to_string_lossy());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn stale_download_keys_checks_the_saved_file() {
        let root = std::env::temp_dir().join(format!("gputube-stale-downloads-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let kept = root.join("kept.mp4");
        std::fs::write(&kept, b"x").unwrap();
        let mut gone = saved(root.join("missing.mp4").to_string_lossy().into_owned());
        gone.video.id = "gone".into();
        let library = vec![saved(kept.to_string_lossy().into_owned()), gone];
        let videos = vec![
            Video { id: "vid".into(), title: "video".into(), channel: None, channel_url: None, duration: None, short: false, views: None, watched: None, live: false },
            Video { id: "gone".into(), title: "gone".into(), channel: None, channel_url: None, duration: None, short: false, views: None, watched: None, live: false },
        ];
        let mut present = std::collections::HashMap::new();
        present.insert("vid".to_string(), DownloadKind::Video.bit());
        present.insert("gone".to_string(), DownloadKind::Video.bit());
        let stale = stale_download_keys(&videos, &library, &present, DownloadKind::Video);
        assert_eq!(stale, vec![("gone".to_string(), DownloadKind::Video)]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn async_library_load_keeps_downloads_added_while_loading() {
        let mut current = vec![saved_entry("new", DownloadKind::Video)];
        merge_loaded_library(&mut current, vec![saved_entry("new", DownloadKind::Video), saved_entry("old", DownloadKind::Audio)], true);
        assert_eq!(current.iter().map(Saved::key).collect::<Vec<_>>(), vec![
            ("new".to_string(), DownloadKind::Video),
            ("old".to_string(), DownloadKind::Audio),
        ]);

        let mut untouched = Vec::new();
        merge_loaded_library(&mut untouched, vec![saved_entry("a", DownloadKind::Video), saved_entry("b", DownloadKind::Audio)], false);
        assert_eq!(untouched.len(), 2);
    }

    #[test]
    fn batch_dir_names_are_single_safe_path_components() {
        assert_eq!(batch_dir_name("100 Seconds of Code"), "100 Seconds of Code");
        assert_eq!(batch_dir_name("a/b:c\\d"), "a_b_c_d");
        assert_eq!(batch_dir_name("../a"), "_a");
        assert_eq!(batch_dir_name("../Downloads"), "_Downloads");
        assert_eq!(batch_dir_name("."), "Playlist");
        assert_eq!(batch_dir_name(".."), "Playlist");
        assert_eq!(batch_dir_name("..."), "Playlist");
        assert_eq!(batch_dir_name("   "), "Playlist");
        assert!(batch_dir_name(&"x".repeat(300)).chars().count() <= 120);
        for label in ["../Downloads", "../../etc/passwd", "..\\Windows", ".", ".."] {
            let name = batch_dir_name(label);
            assert_eq!(std::path::Path::new(&name).components().count(), 1, "{label} -> {name}");
            assert!(!name.contains(['/', '\\']));
            assert_eq!(std::path::Path::new("/downloads").join(&name).parent(), Some(std::path::Path::new("/downloads")));
        }
    }
}
