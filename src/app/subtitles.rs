use super::*;

impl GpuTube {
    /// The subtitle languages to look for: the setting, or the system language ("en" if unknown).
    pub(crate) fn sub_langs(&self) -> String {
        let setting = self.settings.sub_lang.trim();
        if !setting.is_empty() {
            return setting.to_string();
        }
        std::env::var("LANG")
            .ok()
            .and_then(|l| l.split(['_', '.']).next().map(str::to_string))
            .filter(|l| (2..=3).contains(&l.len()) && l.chars().all(|c| c.is_ascii_lowercase()))
            .unwrap_or_else(|| "en".into())
    }

    /// The caption languages and kind from Settings → Subtitles.
    pub(crate) fn video_sub_langs(&self) -> (String, bool) {
        (self.sub_langs(), self.settings.sub_auto)
    }

    /// Download the captions of video `id` (yt-dlp, cached); they are added to mpv by `poll_subtitles`.
    pub(crate) fn fetch_subtitles(&mut self, id: String, cx: &mut Context<Self>) {
        let (cfg, (langs, auto)) = (self.cfg.clone(), self.video_sub_langs());
        let dir = store::cache_dir().join("captions");
        self.subs_loading = Some(id.clone());
        self.subs_none = None;
        let task = {
            let id = id.clone();
            blocking::unblock(move || {
                // Remove the obsolete caption cache once, off the UI thread.
                static CLEANUP: std::sync::Once = std::sync::Once::new();
                CLEANUP.call_once(|| { let _ = std::fs::remove_dir_all(store::cache_dir().join("subs")); });
                yt::subtitles(&cfg, &id, &langs, auto, &dir)
            })
        };
        cx.spawn(async move |this, cx| {
            let res = task.await;
            this.update(cx, |this, cx| {
                if this.subs_loading.as_deref() != Some(id.as_str()) {
                    return;
                }
                this.subs_loading = None;
                let current = this.current.as_ref().is_some_and(|v| v.id == id);
                match res {
                    Ok(Some(file)) if current => this.subs_pending = Some((id, file)),
                    Ok(None) => this.subs_none = Some(id),
                    Err(e) if current => this.notice = Some(format!("Subtitles: {e}")),
                    _ => {}
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Start the caption download a new video asked for, and give downloaded captions to mpv
    /// once it has that video open.
    pub(crate) fn poll_subtitles(&mut self, state: Option<&player::State>, cx: &mut Context<Self>) {
        if let Some(id) = self.subs_wanted.take() {
            self.fetch_subtitles(id, cx);
        }
        let Some((id, file)) = self.subs_pending.clone() else { return };
        let Some(video) = self.current.as_ref().filter(|v| v.id == id) else {
            self.subs_pending = None;
            return;
        };
        if state.is_some_and(|s| s.playing && s.path == self.media_path(video)) {
            if self.settings.subtitles {
                self.player.add_subtitle(&file);
            }
            self.subs_pending = None;
        }
    }

    /// The CC button / V: subtitles on or off for this and later videos (the setting is saved).
    /// With none yet it turns the setting on and fetches them.
    pub(crate) fn toggle_subtitles(&mut self, cx: &mut Context<Self>) {
        let (tracks, on, track) = self.state.as_ref().map_or((0, false, None), |s| (s.sub_tracks, s.sub_on, s.sub_id));
        let Some(id) = self.current.as_ref().map(|v| v.id.clone()) else { return };
        if tracks > 0 {
            let next = !on;
            self.player.show_subtitles(next, track);
            self.settings.subtitles = next;
            self.settings.save();
            self.notice = Some(if next { "Subtitles on" } else { "Subtitles off" }.into());
        } else if self.settings.subtitles {
            self.settings.subtitles = false;
            self.settings.save();
            self.subs_wanted = None;
            self.player.show_subtitles(false, None);
            self.notice = Some("Subtitles off".into());
        } else {
            self.settings.subtitles = true;
            self.settings.save();
            self.subs_wanted = Some(id);
            self.notice = Some("Subtitles on".into());
        }
        cx.notify();
    }
}
