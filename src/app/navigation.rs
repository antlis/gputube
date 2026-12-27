use super::*;

impl GpuTube {
    /// What Next / autoplay plays: a kept playlist first, then Up next, then the list the video
    /// came from.
    pub fn next_video(&self) -> Option<Video> {
        if self.queue_leads_next {
            if let Some(v) = self.neighbor(1) {
                return Some(v);
            }
            return self.up_next.first().cloned();
        }
        self.up_next.first().cloned().or_else(|| self.neighbor(1))
    }

    /// Play the next video (from the kept playlist, Up next, or the list).
    pub fn play_next(&mut self, cx: &mut Context<Self>) {
        let playlist_next = self.queue_leads_next.then(|| self.neighbor(1)).flatten();
        let up_next = self.up_next.first().cloned();
        let from_playlist = playlist_next.is_some();
        if !from_playlist {
            self.queue_leads_next = false;
        }
        let next = playlist_next.or(up_next.clone()).or_else(|| self.neighbor(1));
        let Some(v) = next else { return };
        let title = v.title.clone();
        self.play(v, None, cx);
        // After `play`, which clears notices.
        if !from_playlist && up_next.is_some() {
            self.notice = Some(format!("Next from Up next: {title}"));
        }
    }

    /// Add the open playlist's videos to Up next (skipping ones already queued).
    pub fn enqueue_all(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if !self.startup_stores_loaded {
            self.notice = Some("Up next is still loading — try again.".into());
            cx.notify();
            return;
        }
        let videos = self.visible(&self.browser_videos(tab));
        self.up_next_version = self.up_next_version.wrapping_add(1);
        let before = self.up_next.len();
        for v in videos {
            if !self.up_next.iter().any(|q| q.id == v.id) {
                self.up_next.push(v);
            }
        }
        let _ = store::save_data("up_next", &self.up_next);
        let added = self.up_next.len() - before;
        self.lower = Lower::UpNext;
        if self.current.is_none() && !self.up_next.is_empty() {
            let v = self.up_next.remove(0);
            let _ = store::save_data("up_next", &self.up_next);
            self.start(v, false);
        }
        // After `start`, which clears notices.
        self.notice = Some(format!("Added {added} videos to Up next"));
        cx.notify();
    }

    pub fn enqueue(&mut self, video: Video, cx: &mut Context<Self>) {
        if !self.startup_stores_loaded {
            self.notice = Some("Up next is still loading — try again.".into());
            cx.notify();
            return;
        }
        if !self.up_next.iter().any(|v| v.id == video.id) {
            self.up_next_version = self.up_next_version.wrapping_add(1);
            self.notice = Some(format!("Added to Up next: {}", video.title));
            self.up_next.push(video);
            let _ = store::save_data("up_next", &self.up_next);
        }
        cx.notify();
    }

    pub fn dequeue(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.startup_stores_loaded {
            self.notice = Some("Up next is still loading — try again.".into());
            cx.notify();
            return;
        }
        self.up_next_version = self.up_next_version.wrapping_add(1);
        self.up_next.retain(|v| v.id != id);
        let _ = store::save_data("up_next", &self.up_next);
        cx.notify();
    }

    /// Play a list from the first. A non-empty Up next is protected by a Keep/Replace prompt;
    /// `K` lets the playlist lead while keeping Up next, `R` replaces it, Escape cancels.
    pub(crate) fn play_all(&mut self, videos: Vec<Video>, label: impl Into<String>, cx: &mut Context<Self>) {
        if videos.is_empty() {
            return;
        }
        if !self.up_next.is_empty() {
            if self.queue_prompt.is_none() && self.picker.is_none() && self.video_menu.is_none()
                && self.channel_menu.is_none() && self.playlist_menu.is_none() {
                self.focus_return = self.kb_focus;
            }
            self.queue_prompt_focused = false;
            self.queue_prompt = Some(QueuePrompt { videos, label: label.into() });
            self.notice = None;
            cx.notify();
            return;
        }
        self.start_queue(videos, cx);
    }

    fn start_queue(&mut self, videos: Vec<Video>, cx: &mut Context<Self>) {
        let Some(first) = videos.first().cloned() else { return };
        self.play_queue(first, Some(videos.into()), true, cx);
    }

    pub(crate) fn resolve_queue_prompt(&mut self, keep: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.queue_prompt.take() else { return };
        self.queue_prompt_focused = false;
        self.kb_focus = self.focus_return.take();
        window.focus(&self.root_focus);
        if !keep {
            self.up_next_version = self.up_next_version.wrapping_add(1);
            self.up_next.clear();
            let _ = store::save_data("up_next", &self.up_next);
        }
        let count = p.videos.len();
        self.start_queue(p.videos, cx);
        self.notice = Some(if keep {
            format!("Playing {} ({count}) — Up next kept ({} queued)", p.label, self.up_next.len())
        } else {
            format!("Playing {} ({count}) — Up next replaced", p.label)
        });
        cx.notify();
    }

    pub(crate) fn cancel_queue_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.queue_prompt.take().is_some() {
            self.queue_prompt_focused = false;
            self.kb_focus = self.focus_return.take();
            window.focus(&self.root_focus);
            cx.notify();
        }
    }

    /// Play a playlist here without opening it: all its videos are listed, then the first plays
    /// with the rest as the queue (Next and autoplay go through them).
    pub(crate) fn play_playlist(&mut self, group: Group, cx: &mut Context<Self>) {
        self.close_playlist_menu();
        if self.playlists.open.as_ref().is_some_and(|g| g.id == group.id) {
            if let Load::Ready(v) = &self.playlists.videos {
                let videos = self.visible(v);
                if !videos.is_empty() {
                    self.play_all(videos, group.title.clone(), cx);
                    return;
                }
            }
        }
        if self.local_data() {
            if let Some(p) = self.local_playlists.get(&group.id) {
                let videos = self.visible(&p.videos);
                if videos.is_empty() {
                    self.notice = Some(format!("{} has no videos", group.title));
                } else {
                    self.play_all(videos, group.title.clone(), cx);
                }
                cx.notify();
                return;
            }
        }
        self.notice = Some(format!("Loading {}…", group.title));
        let (cfg, url) = (self.cfg.clone(), group.url.clone());
        let task = blocking::unblock(move || {
            let mut out = Vec::new();
            yt::playlist_videos(&cfg, &url, &mut |v| out.push(v)).map(|_| out)
        });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            this.update(cx, |this, cx| match res {
                Ok(videos) => {
                    let videos = this.visible(&videos);
                    if videos.is_empty() {
                        this.notice = Some(format!("{} has no videos", group.title));
                        cx.notify();
                    } else {
                        this.play_all(videos, group.title.clone(), cx);
                    }
                }
                Err(e) => {
                    this.notice = Some(format!("Couldn't list {}: {e}", group.title));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Next or previous: the receiver's queue while casting a list, else the list here.
    pub(crate) fn next_prev(&mut self, forward: bool, cx: &mut Context<Self>) {
        if self.casting.as_ref().is_some_and(|c| c.listed) {
            self.cast_ctl(serde_json::json!({ "action": if forward { "next" } else { "prev" } }), cx);
        } else if forward {
            self.play_next(cx);
        } else if let Some(v) = self.neighbor(-1) {
            self.play(v, None, cx);
        }
    }

    /// The video `step` places away from the current one in the queue.
    /// Where the playing video is in `nav` (the entry we moved to, else its latest one).
    pub(crate) fn nav_here(&self) -> Option<usize> {
        let id = &self.current.as_ref()?.id;
        self.nav_pos.filter(|&p| self.nav.get(p).is_some_and(|v| &v.id == id)).or_else(|| self.nav.iter().rposition(|v| &v.id == id))
    }

    /// The `nav` entries back and forward from the playing video.
    pub(crate) fn nav_targets(&self) -> (Option<usize>, Option<usize>) {
        match self.nav_here() {
            Some(p) => (p.checked_sub(1), Some(p + 1).filter(|&n| n < self.nav.len())),
            // The playing video isn't in the list (a link, say): back goes to the last one played.
            None => (self.nav.len().checked_sub(1), None),
        }
    }

    /// Back (`forward` false) or forward through the videos played.
    pub(crate) fn nav_go(&mut self, forward: bool, cx: &mut Context<Self>) {
        let (back, next) = self.nav_targets();
        let Some(i) = (if forward { next } else { back }) else { return };
        let video = self.nav[i].clone();
        self.nav_moving = true;
        self.nav_pos = Some(i);
        self.play(video, None, cx);
        self.nav_moving = false;
    }

    pub(crate) fn neighbor(&self, step: isize) -> Option<Video> {
        let current = self.current.as_ref()?;
        let i = self.queue.iter().position(|v| v.id == current.id)?;
        self.queue.get(i.checked_add_signed(step)?).cloned()
    }
}
