use super::*;

/// Background job shared between yt-dlp and the UI poll task.
#[derive(Default)]
struct DownloadSink {
    progress: f32,
    detail: Option<String>,
    result: Option<Result<String, String>>,
}

/// Folder name for a playlist/channel batch; safe as one path component and never empty.
fn batch_dir_name(label: &str) -> String {
    let cleaned: String = label
        .chars()
        .map(|c| if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c })
        .take(120)
        .collect();
    let trimmed = cleaned.trim().trim_matches('.').trim();
    if trimmed.is_empty() { "Playlist".into() } else { trimmed.to_string() }
}

impl GpuTube {
    fn download_dir(&self) -> PathBuf {
        let home = dirs::home_dir().unwrap_or_default();
        match self.settings.download_dir.trim() {
            "" => dirs::download_dir().unwrap_or_else(|| home.join("Downloads")),
            d => d.strip_prefix("~/").map_or_else(|| PathBuf::from(d), |rest| home.join(rest)),
        }
    }

    /// Queue `video` with yt-dlp in the background, using the player's quality settings.
    pub(crate) fn download(&mut self, video: Video, cx: &mut Context<Self>) {
        let downloaded = self.library.iter().any(|s| s.video.id == video.id);
        if self.downloads.enqueue(video.clone(), None, downloaded) {
            self.notice = Some(format!("Queued download: {}", video.title));
            self.pump_downloads(cx);
        }
        cx.notify();
    }

    /// Queue the active playlist/channel list. Server lists are resolved completely in the
    /// background first; a local playlist is already in memory.
    pub(crate) fn download_all(&mut self, tab: Tab, cx: &mut Context<Self>) {
        let Some(group) = self.browser_ref(tab).open.clone() else { return };
        let label = group.title.clone();
        if tab == Tab::Playlists && self.local_data() {
            if let Some(p) = self.local_playlists.get(&group.id) {
                let videos = p.videos.clone();
                self.enqueue_download_batch(videos, label, cx);
                return;
            }
        }
        let view = self.browser_ref(tab).view;
        let url = match tab {
            Tab::Subscriptions => group.url.replace(
                "/videos",
                match view {
                    ChannelView::Shorts => "/shorts",
                    ChannelView::Live => "/streams",
                    ChannelView::Videos => "/videos",
                },
            ),
            _ => group.url.clone(),
        };
        let cfg = self.cfg.clone();
        self.notice = Some(format!("Loading {label} for download…"));
        cx.notify();
        let task = blocking::unblock(move || {
            let mut out = Vec::new();
            let res = match tab {
                Tab::Subscriptions => yt::group_videos_all(&cfg, &url, &mut |v| out.push(v)),
                _ => yt::playlist_videos(&cfg, &url, &mut |v| out.push(v)),
            };
            res.map(|()| out)
        });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            this.update(cx, |this, cx| match res {
                Ok(videos) => this.enqueue_download_batch(videos, label, cx),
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
    pub(crate) fn enqueue_download_batch(&mut self, videos: Vec<Video>, label: String, cx: &mut Context<Self>) {
        if videos.is_empty() {
            self.notice = Some(format!("No videos to download in {label}"));
            cx.notify();
            return;
        }
        let mut eligible = Vec::new();
        let mut skipped = 0usize;
        for video in videos {
            let downloaded = self.library.iter().any(|s| s.video.id == video.id);
            if downloaded || self.downloads.is_busy_or_done(&video.id) {
                skipped += 1;
            } else {
                eligible.push(video);
            }
        }
        let total = eligible.len();
        let mut added = 0usize;
        for (i, video) in eligible.into_iter().enumerate() {
            let batch = Some(DownloadBatch { label: label.clone(), index: i + 1, total });
            if self.downloads.enqueue(video, batch, false) {
                added += 1;
            } else {
                skipped += 1;
            }
        }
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
            let Some((video, attempt, cancel)) = self.downloads.mark_downloading(index) else { break };
            self.start_download(video, batch, attempt, cancel, cx);
        }
    }

    fn start_download(&mut self, video: Video, batch: Option<String>, attempt: u64, cancel: Arc<std::sync::atomic::AtomicBool>, cx: &mut Context<Self>) {
        let base = self.download_dir();
        let dir = batch.map(|label| base.join(batch_dir_name(&label))).unwrap_or(base);
        let (cfg, format) = (self.cfg.clone(), player::format(&self.settings));
        let (url, id) = (video.url(), video.id.clone());
        let shared = Arc::new(Mutex::new(DownloadSink::default()));
        let sink = shared.clone();
        let cancel_worker = cancel.clone();
        blocking::unblock(move || {
            if let Err(e) = std::fs::create_dir_all(&dir) {
                sink.lock().unwrap().result = Some(Err(format!("cannot create {}: {e}", dir.display())));
                return;
            }
            let res = yt::download(&cfg, &url, &format, &dir, cancel_worker, |p| {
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
                            if let DownloadFinish::Completed(video, path) = this.downloads.finish(&id, attempt, result) {
                                this.add_to_library(video, path);
                            }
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

    pub(crate) fn cancel_download(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.downloads.cancel(id) {
            cx.notify();
        }
    }

    pub(crate) fn retry_download(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.downloads.retry(id) {
            self.pump_downloads(cx);
            cx.notify();
        }
    }

    pub(crate) fn remove_download_job(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.downloads.remove(id) {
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
        self.settings.downloads_tab && (self.downloads.has_visible_jobs() || !self.library.is_empty())
    }

    /// A finished download goes to the top of the library (replacing an older copy).
    pub(crate) fn add_to_library(&mut self, video: Video, path: String) {
        self.library.retain(|s| s.video.id != video.id);
        self.library.insert(0, Saved { video, path });
        let _ = store::save_data("downloads", &self.library);
    }

    /// Forget downloads whose file is gone (deleted or moved outside the app).
    pub(crate) fn prune_library(&mut self) {
        let before = self.library.len();
        self.library.retain(|s| std::path::Path::new(&s.path).exists());
        if self.library.len() != before {
            let ids: HashSet<String> = self.library.iter().map(|s| s.video.id.clone()).collect();
            self.downloads.jobs.retain(|j| j.state != DownloadState::Completed || ids.contains(&j.video.id));
            let _ = store::save_data("downloads", &self.library);
        }
    }

    /// Ask before removing a downloaded file from disk.
    pub(crate) fn request_delete_download(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.library.iter().any(|s| s.video.id == id) {
            self.confirm_delete_download = Some(id.to_string());
            cx.notify();
        }
    }

    pub(crate) fn approve_delete_download(&mut self, id: &str, cx: &mut Context<Self>) {
        self.confirm_delete_download = None;
        self.delete_download(id, cx);
    }

    pub(crate) fn cancel_delete_download(&mut self, cx: &mut Context<Self>) {
        if self.confirm_delete_download.take().is_some() {
            cx.notify();
        }
    }

    /// Delete a downloaded file and forget it; a file already gone is only forgotten.
    pub(crate) fn delete_download(&mut self, id: &str, cx: &mut Context<Self>) {
        self.confirm_delete_download = None;
        let Some(i) = self.library.iter().position(|s| s.video.id == id) else { return };
        let path = self.library[i].path.clone();
        match std::fs::remove_file(&path) {
            Ok(()) => self.notice = Some(format!("Deleted {path}")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => self.notice = Some("Removed from Downloads".into()),
            Err(e) => {
                self.notice = Some(format!("Couldn't delete {path}: {e}"));
                cx.notify();
                return;
            }
        }
        self.library.remove(i);
        self.downloads.jobs.retain(|j| j.video.id != id);
        let _ = store::save_data("downloads", &self.library);
        self.after_download_removed(cx);
    }

    /// Open the folder holding a completed download.
    pub(crate) fn open_download_folder(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(saved) = self.library.iter().find(|s| s.video.id == id) else { return };
        let dir = std::path::Path::new(&saved.path).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        if dir.is_empty() {
            return;
        }
        if let Err(e) = platform::desktop::open_url(&dir) {
            self.notice = Some(format!("Couldn't open folder: {e}"));
            cx.notify();
        }
    }

    /// Whether this video's downloaded file is present.
    pub(crate) fn is_downloaded(&self, id: &str) -> bool {
        self.library.iter().any(|s| s.video.id == id && std::path::Path::new(&s.path).is_file())
    }

    /// The Downloads tab's videos, as the list filter narrows them.
    pub(crate) fn library_videos(&self) -> Vec<Video> {
        self.library.iter().filter(|s| self.video_matches(&s.video)).map(|s| s.video.clone()).collect()
    }

    /// What mpv plays for `video`: its downloaded file when there is one, else its page.
    pub(crate) fn media_path(&self, video: &Video) -> String {
        self.library
            .iter()
            .find(|s| s.video.id == video.id && std::path::Path::new(&s.path).exists())
            .map_or_else(|| video.url(), |s| s.path.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::batch_dir_name;

    #[test]
    fn batch_dir_names_are_single_safe_path_components() {
        assert_eq!(batch_dir_name("100 Seconds of Code"), "100 Seconds of Code");
        assert_eq!(batch_dir_name("a/b:c\\d"), "a_b_c_d");
        assert_eq!(batch_dir_name("../a"), "_a");
        assert_eq!(batch_dir_name("..."), "Playlist");
        assert_eq!(batch_dir_name("   "), "Playlist");
        assert!(batch_dir_name(&"x".repeat(300)).chars().count() <= 120);
    }
}
