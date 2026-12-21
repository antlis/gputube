use super::*;

/// How long mpv may hold still (playing, or buffering before the first frame) before the
/// stream is dropped and looked up again: YouTube sometimes hands out a stream that delivers.
const STALL: Duration = Duration::from_secs(10);

/// A load that just began (and a fresh mpv, which starts idle) reports idle for a moment: only
/// after this does an idle state mean the load failed.
pub(super) const LOAD_GRACE: Duration = Duration::from_secs(3);

/// Bound startup IPC only. Slow connections fall back to the normal cadence.
pub(super) fn poll_delay(loading: bool, elapsed: Duration, until_tick: Duration) -> Duration {
    if !loading || elapsed >= Duration::from_secs(3) { return until_tick; }
    let ms = if elapsed < Duration::from_millis(800) { 40 } else { 100 };
    until_tick.min(Duration::from_millis(ms))
}

/// A state poll can confirm the requested path, but cannot measure frame presentation.
pub(super) fn load_result(state: Option<&player::State>, url: Option<&str>) -> &'static str {
    match state {
        Some(s) if s.playing && !s.idle && Some(s.path.as_str()) == url && s.error.is_none() => {
            if s.paused { "paused" } else if s.paused_for_cache { "incomplete" } else { "playing" }
        }
        _ => "incomplete",
    }
}

/// Whether the load of the video at `url` is over: it is playing (or paused after opening) with
/// a frame, or the player went idle after the load grace (the load failed). A transient idle
/// while the old file stops before the new one opens is not the end of the load.
pub(super) fn load_finished(s: &player::State, url: Option<&str>, waited: Duration) -> bool {
    let ours = Some(s.path.as_str()) == url;
    (s.playing && ours && (s.paused || !s.paused_for_cache)) || (s.idle && waited > LOAD_GRACE)
}

/// Loading the current video while mpv is still playing another one: the load never reached it.
fn on_another_video(s: &player::State, url: Option<&str>, loading: bool, waited: Duration) -> bool {
    loading && waited > STALL && !s.idle && !s.ended && url.is_some_and(|u| s.path != u)
}

/// Loading the current video and mpv is waiting for the network without having shown a frame:
/// the buffer may even climb, but nothing plays. No other branch in `watch_stall` matches this,
/// so without it a switched-to video would sit on its thumbnail forever.
fn buffering_at_start(s: &player::State, url: Option<&str>, loading: bool, waited: Duration) -> bool {
    loading
        && waited > STALL
        && Some(s.path.as_str()) == url
        && s.paused_for_cache
        && !s.playing
        && !s.paused
        && !s.seeking
        && !s.ended
        && !s.idle
        && s.error.is_none()
}

fn needs_chapters(state: Option<&player::State>, url: &str, attempt: u64, current: u64) -> bool {
    attempt == current && state.is_some_and(|s| {
        s.playing && !s.idle && !s.ended && s.error.is_none() && s.path == url && s.chapters.is_empty()
    })
}

impl GpuTube {
    /// Fetch only for the item that actually opened. The short-lived resolver
    /// can now exit immediately, even when the chapter service is slow.
    pub(super) fn fetch_missing_chapters(&mut self, cx: &mut Context<Self>) {
        let (Some(video), Some(state)) = (&self.current, &self.state) else { return };
        if self.player.kind() != BackendKind::Mpv || self.casting.is_some() || video.live {
            return;
        }
        let attempt = self.load_attempt;
        let url = video.url();
        if !needs_chapters(Some(state), &url, attempt, self.load_attempt) {
            return;
        }
        if let Some((_, list)) = self.last_chapters.as_ref().filter(|(id, _)| id == &video.id) {
            if !list.is_empty() {
                self.player.set_chapters(list);
            }
            return;
        }
        let duration = state.duration;
        let id = video.id.clone();
        cx.spawn(async move |this, cx| {
            let video_id = id.clone();
            let result = blocking::unblock(move || crate::backend::stream::fetch_chapters(&video_id, duration)).await;
            let Ok(list) = result else { return };
            this.update(cx, |this, _| {
                if this.casting.is_some() || this.player.kind() != BackendKind::Mpv
                    || !needs_chapters(this.state.as_ref(), &url, attempt, this.load_attempt) {
                    return;
                }
                if !list.is_empty() {
                    this.player.set_chapters(&list);
                }
                this.last_chapters = Some((id, list));
            }).ok();
        }).detach();
    }

    /// Move the video into / out of its own always-on-top window (restarts mpv in place).
    /// Right click → Play in separate window: the video in an mpv window of its own, from where
    /// you left it; the app's player keeps what it plays.
    pub(crate) fn play_separate(&mut self, video: &Video, cx: &mut Context<Self>) {
        let start = self.history.position(&video.id);
        let result = player::play_separate(&self.cfg, &self.settings, &self.media_path(video), start);
        if result.is_ok() {
            // Same record as playing in the app: local history and, when signed in, YouTube's.
            self.history.touch(video);
            self.history.save();
            self.mark_watched(&video.id, cx);
        }
        self.notice = Some(match result {
            Ok(()) => format!("Playing \"{}\" in a separate window", video.title),
            Err(e) => e,
        });
        cx.notify();
    }

    pub(crate) fn toggle_pip(&mut self, cx: &mut Context<Self>) {
        if !self.player.supports_pip() {
            self.notice = Some("Picture-in-picture needs the mpv player".into());
            cx.notify();
            return;
        }
        self.pip = !self.pip;
        if let (true, Some(video)) = (self.player.alive(), self.current.clone()) {
            let paused = self.state.as_ref().is_some_and(|s| s.paused);
            self.start(video, paused);
        }
        self.sync_embed();
        cx.notify();
    }

    /// Whether the video has its hover bar (mpv's controls.lua, or the Shaka page's own bar);
    /// when off, the app's playback buttons under the video are used.
    pub(crate) fn hover_controls(&self) -> bool {
        self.settings.video_controls
    }

    /// Show mpv's window only when it has something current to show and nothing covers it.
    pub(crate) fn sync_embed(&mut self) {
        let menu_over_player = self.video_menu.as_ref().is_some_and(|m| m.2);
        let can_overlay = self.embed.as_ref().is_some_and(|e| e.borrow().can_overlay());
        let visible = self.player.alive()
            && !(self.loading && self.hide_while_loading)
            && !self.saving
            && !self.show_keys
            && !self.pip
            // On X11 the menu cuts its rectangle out of the video window instead, so the video
            // keeps playing and the menu is drawn over it.
            && !(menu_over_player && !can_overlay)
            && self.casting.is_none()
            && !self.lower_full
            && !self.right_collapsed
            // The connect screen is a GPUI overlay; a native child window would float above it.
            && !self.welcome_visible()
            // Audio only: keep showing the thumbnail.
            && !self.settings.audio_only
            && self.picked_quality() != Some(0);
        if let Some(e) = &self.embed {
            let mut e = e.borrow_mut();
            if !menu_over_player {
                e.set_hole(None);
            }
            // While a menu is over the video, the app gets the pointer so the backdrop closes it.
            e.set_input_transparent(self.player.kind() == BackendKind::Shaka || menu_over_player);
            e.set_visible(visible);
        }
    }

    /// Play `video`; `queue` is the list it was picked from (None keeps the current one).
    pub(crate) fn play(&mut self, video: Video, queue: Option<Arc<[Video]>>, cx: &mut Context<Self>) {
        // A deliberate replay gets a new retry budget, even for the same ID.
        self.stall_retried = None;
        self.end_retried = None;
        // The old video's text is gone; a selection over it means nothing now.
        self.text_sel = None;
        if let Some(queue) = queue {
            self.queue = queue;
        }
        if !self.nav_moving {
            // Playing something new drops what "forward" would have gone to, as in a browser.
            let keep = self.nav_here().map_or(self.nav.len(), |p| p + 1);
            self.nav.truncate(keep);
            if self.nav.last().is_none_or(|v| v.id != video.id) {
                self.nav.push(video.clone());
            }
            self.nav.drain(..self.nav.len().saturating_sub(100));
            self.nav_pos = self.nav.len().checked_sub(1);
        }
        if let Some(i) = self.up_next.iter().position(|v| v.id == video.id) {
            self.up_next.remove(i);
            let _ = store::save_data("up_next", &self.up_next);
        }
        self.history.touch(&video);
        self.history.save();
        let channel_changed = self.current.as_ref().map(|c| &c.channel_url) != Some(&video.channel_url);
        if let Some(c) = self.casting.as_mut() {
            // While casting, a picked video goes to the receiver (which resolves it with its own
            // login) and the cast view stays. After "Back to this screen" videos play here again.
            // The cast starts over now: until the receiver plays the new video, the old one (or
            // nothing, while it loads) must neither be shown nor end the cast.
            // No polls (`polling`) until the receiver has taken it; see cast_list.
            let name = c.name.clone();
            *c = Casting { name: name.clone(), remote: c.remote.clone(), status: None, seen: false, started: Instant::now(), polling: true, listed: false, items: vec![video.clone()], marked: Default::default(), sent: 1 };
            self.cast_list(Some(name), vec![video.clone()], cx);
            self.current = Some(video);
        } else {
            let id = video.id.clone();
            self.start(video, false);
            self.mark_watched(&id, cx);
        }
        if !self.cfg.has_auth() && channel_changed {
            self.load_recs(cx);
        }
        // What Next would play, so it starts at once.
        if let Some(next) = self.next_video() {
            self.prefetch_with(&next.id, 1, cx);
        }
        cx.notify();
    }

    /// Resolve a video in the background so playing it starts sooner (see backend/prefetch.rs).
    pub(crate) fn prefetch(&mut self, id: &str, cx: &mut Context<Self>) {
        self.prefetch_with(id, 2, cx);
    }

    pub(super) fn preload_next_media(&self, state: Option<&player::State>) {
        use crate::backend::media_preload;
        if !self.settings.prefetch || self.loading || self.cfg.has_auth() || self.casting.is_some()
            || self.player.kind() != BackendKind::Mpv || !proxy::is_direct()
            || self.current.as_ref().is_none_or(|v| v.live)
            || !state.is_some_and(|s| s.playing && !s.idle && !s.paused && !s.seeking && !s.paused_for_cache
                && s.position > 2. && s.duration > s.position && s.duration - s.position <= 30.) {
            return media_preload::cancel();
        }
        if self.ticks % 4 != 0 { return; }
        let Some(next) = self.next_video().filter(|v| !v.live && self.history.position(&v.id) == 0.
            && self.media_path(v) == v.url()) else { return media_preload::cancel() };
        let format = player::format_at(&self.settings, self.settings.quality_override.get(&next.id).copied());
        media_preload::schedule(next.id, format);
    }

    /// Queue a lookup; lower priorities run first (1: next/hovered, 2: other, 3: list warming).
    pub(crate) fn prefetch_with(&mut self, id: &str, priority: u8, cx: &mut Context<Self>) {
        if !self.settings.prefetch || self.current.as_ref().is_some_and(|c| c.id == id) {
            return;
        }
        if self.player.kind() == BackendKind::Shaka {
            self.player.prefetch(id);
            return;
        }
        let format = player::format_at(&self.settings, self.settings.quality_override.get(id).copied());
        let key = (id.to_string(), format.clone());
        if self.prefetched.get(&key).is_some_and(|state| state.skip(Instant::now())) {
            return;
        }
        if let Some(job) = self.prefetch_queue.iter_mut().find(|j| j.id == id && j.format == format) {
            job.priority = job.priority.min(priority);
        } else {
            self.prefetch_queue.push(PrefetchJob { priority, id: id.to_string(), format });
            self.prefetch_queue.sort_by_key(|j| j.priority);
            self.prefetch_queue.truncate(24);
        }
        self.pump_prefetch(cx);
    }

    fn pump_prefetch(&mut self, cx: &mut Context<Self>) {
        const SLOTS: usize = 4;
        if !self.settings.prefetch {
            self.prefetch_queue.clear();
            return;
        }
        while self.prefetching < SLOTS {
            let Some(index) = (0..self.prefetch_queue.len()).min_by_key(|&i| (self.prefetch_queue[i].priority, i)) else { break };
            let job = self.prefetch_queue.remove(index);
            let key = (job.id.clone(), job.format.clone());
            if self.prefetched.get(&key).is_some_and(|state| state.skip(Instant::now())) {
                continue;
            }
            self.prefetched.insert(key.clone(), PrefetchState::Pending);
            self.prefetching += 1;
            let (cfg, id, format) = (self.cfg.clone(), job.id, job.format);
            let generation = prefetch::generation();
            let task = blocking::unblock(move || prefetch::fetch(&cfg, &id, &format, generation));
            cx.spawn(async move |this, cx| {
                let remaining = task.await.ok();
                let now = Instant::now();
                this.update(cx, |this, cx| {
                    this.prefetched.retain(|_, state| state.skip(now));
                    if prefetch::generation() == generation {
                        this.prefetched.insert(key, PrefetchState::completed(now, remaining));
                    }
                    this.prefetching = this.prefetching.saturating_sub(1);
                    this.pump_prefetch(cx);
                })
                .ok();
            })
            .detach();
        }
    }

    /// The pointer entered or left a video row: resolve it once it has rested there a moment.
    pub(crate) fn prefetch_hover(&mut self, id: &str, hovered: bool, cx: &mut Context<Self>) {
        if !hovered {
            if self.hover_video.as_deref() == Some(id) {
                self.hover_video = None;
            }
            return;
        }
        self.hover_video = Some(id.to_string());
        let id = id.to_string();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(150)).await;
            this.update(cx, |this, cx| {
                if this.hover_video.as_deref() == Some(id.as_str()) {
                    this.prefetch_with(&id, 1, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// The first rows of the list on screen, and the head of Up next: what is most likely played.
    pub(crate) fn prefetch_top(&mut self, cx: &mut Context<Self>) {
        if !self.settings.prefetch {
            return;
        }
        let mut ids: Vec<String> = self.up_next.first().map(|v| v.id.clone()).into_iter().collect();
        // Leave a worker slot free for a hovered/next row to start at once.
        ids.extend(self.left_items().into_iter().filter_map(|i| if let Item::Video(v, _) = i { Some(v.id) } else { None }).take(2));
        for id in ids {
            self.prefetch_with(&id, 3, cx);
        }
    }

    /// Vim mode: the same for the video the cursor rests on.
    pub(crate) fn prefetch_cursor(&mut self, cx: &mut Context<Self>) {
        let cursor = self.vim_cursor;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(150)).await;
            this.update(cx, |this, cx| {
                if this.vim_cursor == cursor && this.settings.vim {
                    if let Some(Item::Video(v, _)) = this.left_items().get(cursor) {
                        let id = v.id.clone();
                        this.prefetch_with(&id, 1, cx);
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// Load `video` into the selected playback backend at its resume position.
    pub(crate) fn start(&mut self, video: Video, paused: bool) {
        if self.loading && yt::timing_on() {
            yt::timing(&format!("playback attempt={} result=replaced", self.load_attempt), self.load_requested);
        }
        self.load_attempt += 1;
        self.load_requested = Instant::now();
        crate::backend::media_preload::promote(&video.id);
        let _ = self.wake_poll.try_send(());
        // Another video: what failed for the last one says nothing about this one.
        if self.current.as_ref().is_none_or(|c| c.id != video.id) {
            self.stall_retried = None;
            self.end_retried = None;
        }
        #[cfg(feature = "native-sabr")]
        {
            self.player.native = None;
            if self.try_native(&video, paused) {
                self.current = Some(video);
                self.casting = None;
                self.state = None;
                self.loading = true;
                self.load_started = Instant::now();
                return;
            }
        }
        self.dispatch(video, paused);
    }

    #[cfg(feature = "native-sabr")]
    fn try_native(&mut self, video: &Video, paused: bool) -> bool {
        if !crate::backend::native_sabr::enabled(&self.settings) || self.player.kind() != BackendKind::Mpv
            || video.live || self.cfg.has_auth() || !proxy::is_direct() || self.media_path(video) != video.url()
            || self.stall_retried.is_some() || self.end_retried.is_some()
            || crate::backend::stream::audio_track_choice(&video.id).is_some() {
            return false;
        }
        let pick = self.quality.as_ref().filter(|(id,_)| id == &video.id).map(|(_,h)| *h)
            .or_else(|| self.settings.quality_override.get(&video.id).copied());
        let (audio, height) = player::quality_plan(pick, &self.settings);
        if audio { return false; }
        let start = self.link_start.unwrap_or_else(|| self.history.position(&video.id));
        let Some(session) = crate::backend::native_sabr::Session::spawn(&video.id, height, start, paused, self.wake_poll.clone()) else { return false };
        self.player.stop();
        self.player.native = Some(session);
        true
    }

    #[cfg(feature = "native-sabr")]
    pub(super) fn poll_native(&mut self, state: Option<&mut player::State>) -> bool {
        use crate::backend::native_sabr::Action;
        let Some(session) = self.player.native.as_mut() else { return false };
        let Some(video) = self.current.as_ref().filter(|v| v.id == session.id && self.casting.is_none()) else {
            self.player.native = None;
            return false;
        };
        let action = if self.cfg.has_auth() || !proxy::is_direct() {
            Action::Fallback
        } else {
            session.poll(state, &video.url(), self.settings.speed)
        };
        match action {
            Action::Waiting => true,
            Action::Playing => false,
            Action::Load | Action::Fallback => {
                let (position, paused) = (session.position, session.paused);
                if matches!(action, Action::Fallback) {
                    self.player.native = None;
                    if yt::timing_on() { yt::timing("native SABR fallback", self.load_requested); }
                }
                self.link_start = Some(position);
                self.dispatch(video.clone(), paused);
                if matches!(action, Action::Fallback) && self.notice.is_none() {
                    self.notice = Some("Native SABR unavailable. Trying Direct playback.".into());
                }
                true
            }
        }
    }

    fn dispatch(&mut self, video: Video, paused: bool) {
        if self.embed.is_none() {
            self.embed = Embed::new().map(|e| Rc::new(RefCell::new(e)));
            if self.embed.is_none() {
                eprintln!("gputube: can't create a video window, using mpv's own window");
            }
        }
        if let Some(e) = &self.embed {
            // The Shaka page's controls are driven by the app's pointer layer (keyboard focus stays in GPUI).
            e.borrow_mut().set_input_transparent(self.player.kind() == BackendKind::Shaka);
        }
        // Wayland: mpv runs in this process and draws into the app's own surface.
        let host = self.embed.as_ref().filter(|_| !self.pip).and_then(|e| e.borrow().host());
        let wid = self.embed.as_ref().filter(|_| !self.pip).and_then(|e| {
            // mpv keeps its window unmapped if ours is hidden when it starts.
            e.borrow_mut().set_visible(true);
            e.borrow().id()
        });
        self.casting = None;
        self.seek_target = None;
        let start = self.link_start.take().unwrap_or_else(|| self.history.position(&video.id));
        self.subs_pending = None;
        self.subs_wanted = self.settings.subtitles.then(|| video.id.clone());
        // Hide the old video's last frame only when the backend keeps running: a freshly started
        // one never shows its picture if our window is hidden then.
        let restarts = self.player.will_restart(&self.cfg, &self.settings, self.pip, video.live);
        // A backend whose hidden window stays mapped can keep the old frame hidden even when it
        // restarts: the new player still sees a mapped window and draws its first frame into it.
        self.hide_while_loading = !restarts || self.embed.as_ref().is_some_and(|e| e.borrow().hides_mapped());
        if let (true, Some(e)) = (self.hide_while_loading, &self.embed) {
            // Show the new thumbnail right away instead of the old video's last frame.
            e.borrow_mut().set_visible(false);
        }
        // A quality picked for another video is over; the running player gets this one's format
        // (a restarted mpv starts with the settings' one from `options`).
        if self.quality.as_ref().is_some_and(|(id, _)| *id != video.id) {
            self.quality = None;
        }
        // Load persisted per-video quality if no manual override is active.
        if self.quality.is_none() {
            if let Some(h) = self.settings.quality_override.get(&video.id) {
                if *h > 0 || self.settings.quality_override.contains_key(&video.id) {
                    self.quality = Some((video.id.clone(), *h));
                }
            }
        }
        let quality = self.picked_quality();
        self.saving = false;
        self.notice = None;
        // Windows has no console: a player that did not take the video has to say so on screen.
        let url = self.media_path(&video);
        #[cfg(feature = "native-sabr")]
        let url = self.player.native.as_ref().and_then(|session| session.source.clone()).unwrap_or(url);
        let req = player::PlayRequest {
            url: &url,
            start,
            paused,
            speed: self.settings.speed,
            quality,
            live: video.live,
            cfg: &self.cfg,
            settings: &self.settings,
            wid,
            host,
            pip: self.pip,
        };
        let result = self.player.play(req);
        if yt::timing_on() {
            let backend = self.player.kind();
            let accepted = result.is_ok();
            yt::timing(&format!("playback attempt={} backend={backend:?} restart={restarts} accepted={accepted} dispatch", self.load_attempt), self.load_requested);
        }
        if let Err(e) = result {
            self.notice = Some(format!("Couldn't start the player: {e}"));
        }
        self.current = Some(video);
        self.loading = true;
        self.load_started = Instant::now();
    }

    /// A video that plays without moving: mpv shows a black picture at 0:00 when YouTube's video
    /// server drops the connection (or stops mid-video when it stops sending). After STALL, its
    /// kept lookup is dropped and it is loaded once more at the same place, which usually gets
    /// another server; if that one doesn't move either, the notice says so.
    pub(crate) fn watch_stall(&mut self, state: Option<&player::State>, url: Option<&str>, cx: &mut Context<Self>) {
        // Ended before the video did: the stream link went stale (a seek hours in opens a new
        // connection, which YouTube refuses with 403) or the server dropped it. Load it again,
        // which looks the links up fresh, from where it stopped.
        if let (Some(s), Some(video), None, false) = (
            state.filter(|s| s.ended && !s.idle && s.duration > 0. && s.position < s.duration - 5.),
            self.current.clone(),
            &self.casting,
            self.loading,
        ) {
            if video.live {
                return;
            }
            match &mut self.end_retried {
                Some((id, told)) if *id == video.id => {
                    if !*told {
                        *told = true;
                        self.notice = Some("Playback stopped: the video server dropped the stream.".into());
                        cx.notify();
                    }
                }
                _ => {
                    self.end_retried = Some((video.id.clone(), false));
                    prefetch::reject_media(&video.id, &player::format_at(&self.settings, self.picked_quality()));
                    self.link_start = Some(s.position);
                    self.start(video, false);
                    cx.notify();
                }
            }
            return;
        }
        // mpv fetching a seek's new range, or waiting for the network, is not a stall.
        let moving = state.filter(|s| s.playing && !s.paused && !s.ended && !s.idle && !s.seeking && !s.paused_for_cache && Some(s.path.as_str()) == url);
        let (Some(s), Some(video), None, false) = (moving, self.current.clone(), &self.casting, self.loading) else {
            self.stall = None;
            // Buffering that never reaches the first frame (a switched-to video stuck on its
            // thumbnail): drop the streams and load it once more, at the same place.
            if self.casting.is_none() {
                if let (Some(s), Some(video)) = (
                    state.filter(|s| buffering_at_start(s, url, self.loading, self.load_started.elapsed())),
                    self.current.clone(),
                ) {
                    match &mut self.stall_retried {
                        Some((id, told)) if *id == video.id => {
                            if !*told {
                                *told = true;
                                self.notice = Some("Can't play this video — the video server isn't sending it; try again in a moment.".into());
                                self.player.stop();
                                cx.notify();
                            }
                        }
                        _ => {
                            self.stall_retried = Some((video.id.clone(), false));
                            prefetch::reject_media(&video.id, &player::format_at(&self.settings, self.picked_quality()));
                            self.link_start = Some(s.position);
                            self.start(video, false);
                            cx.notify();
                        }
                    }
                    return;
                }
            }
            // If mpv went idle while we were loading (or just after), the streams likely failed
            // (e.g. 403 on cached URLs). Drop the prefetch cache and retry once.
            if let (Some(s), Some(video), None, false) = (
                state.filter(|s| s.idle && !s.ended && self.load_started.elapsed() > LOAD_GRACE),
                self.current.clone(),
                &self.casting,
                self.loading,
            ) {
                if self.stall_retried.as_ref().is_none_or(|(id, _)| id != &video.id) {
                    self.stall_retried = Some((video.id.clone(), true));
                    prefetch::reject_media(&video.id, &player::format_at(&self.settings, self.picked_quality()));
                    self.link_start = Some(s.position);
                    self.start(video, false);
                    cx.notify();
                    return;
                }
                // The retry did not load either: the video is gone (private, removed, or a live
                // stream that ended). Hide the black mpv window and keep the thumbnail on screen.
                // Wait for the retry itself: mpv still says idle until the new load starts.
                if self.load_started.elapsed() > STALL {
                    prefetch::forget(&video.id);
                    self.notice = Some("Playback failed after refreshing the stream links. Select the video to retry.".into());
                    self.player.stop();
                    cx.notify();
                    return;
                }
            }
            // mpv still playing another video while this one loads: the load never reached it (on
            // Windows mpv looks its links up itself and can sit on the old file for good). Start
            // it over — a fresh mpv, since the running one may not be taking commands — once.
            if let (Some(s), Some(video), None, true) = (state, self.current.clone(), &self.casting, self.loading) {
                if on_another_video(s, url, self.loading, self.load_started.elapsed()) {
                    match &mut self.stall_retried {
                        Some((id, told)) if *id == video.id => {
                            if !*told {
                                *told = true;
                                self.notice = Some("Can't play this video — the player is stuck on the last one; try again.".into());
                                self.player.stop();
                                cx.notify();
                            }
                        }
                        _ => {
                            self.stall_retried = Some((video.id.clone(), false));
                            self.player.stop();
                            self.start(video, false);
                            cx.notify();
                        }
                    }
                    return;
                }
            }
            // Also retry on mpv error (e.g. HTTP 403 on stale cached URLs).
            if let (Some(s), Some(video), None, false) = (
                state.filter(|s| s.error.as_ref().is_some_and(|e| e.contains("403"))),
                self.current.clone(),
                &self.casting,
                self.loading,
            ) {
                if self.stall_retried.as_ref().is_none_or(|(id, _)| id != &video.id) {
                    self.stall_retried = Some((video.id.clone(), true));
                    prefetch::reject_media(&video.id, &player::format_at(&self.settings, self.picked_quality()));
                    self.link_start = Some(s.position);
                    self.start(video, false);
                    cx.notify();
                    return;
                }
            }
            return;
        };
        match self.stall {
            Some((since, at)) if (s.position - at).abs() < 0.25 => {
                if since.elapsed() < STALL {
                    return;
                }
                self.stall = None;
                match &mut self.stall_retried {
                    Some((id, told)) if *id == video.id => {
                        if !*told {
                            *told = true;
                            self.notice = Some("YouTube's video server isn't sending this video; try again in a moment".into());
                            cx.notify();
                        }
                    }
                    _ => {
                        self.stall_retried = Some((video.id.clone(), false));
                        prefetch::reject_media(&video.id, &player::format_at(&self.settings, self.picked_quality()));
                        self.link_start = Some(s.position);
                        self.start(video, false);
                        cx.notify();
                    }
                }
            }
            _ => self.stall = Some((Instant::now(), s.position)),
        }
    }

    /// What the sleep timer waits for, for the notice corner and the menu.
    pub(crate) fn sleep_status(&self) -> Option<String> {
        Some(match self.sleep? {
            Sleep::EndOfVideo => "Sleep after this video".to_string(),
            Sleep::At(t) => {
                let left = t.saturating_duration_since(Instant::now()).as_secs();
                if left < 60 { format!("Sleep in {left} s") } else { format!("Sleep in {} min", left.div_ceil(60)) }
            }
        })
    }

    /// Set the sleep timer (None: off).
    pub(crate) fn set_sleep(&mut self, sleep: Option<Sleep>, cx: &mut Context<Self>) {
        self.sleep = sleep;
        self.notice = Some(self.sleep_status().map_or("Sleep timer off".to_string(), |s| format!("Sleep timer: {}", s.trim_start_matches("Sleep "))));
        cx.notify();
    }

    /// The quality picked for the current video (a height, or 0 for audio only), if any.
    pub(crate) fn picked_quality(&self) -> Option<u32> {
        let id = &self.current.as_ref()?.id;
        self.quality
            .as_ref()
            .filter(|(q, _)| q == id)
            .map(|(_, h)| *h)
            .or_else(|| self.settings.quality_override.get(id).copied())
    }

    /// Play the current video again at another quality (None: the settings' maximum again), from
    /// where it is and paused or not as it was. Only for a video streaming here.
    pub(crate) fn pick_quality(&mut self, pick: Option<u32>, cx: &mut Context<Self>) {
        let Some(video) = self.current.clone() else { return };
        let Some((position, paused)) = self.state.as_ref().filter(|s| s.playing).map(|s| (s.position, s.paused)) else { return };
        // Persist the per-video quality choice.
        if let Some(h) = pick {
            self.settings.quality_override.insert(video.id.clone(), h);
        } else {
            self.settings.quality_override.remove(&video.id);
        }
        self.settings.save();
        self.quality = pick.map(|h| (video.id.clone(), h));
        let notice = match pick {
            None => format!("Quality: up to {}p (Settings)", self.settings.max_quality),
            Some(0) => "Quality: audio only".into(),
            Some(h) => format!("Quality: up to {h}p"),
        };
        if self.player.set_quality(pick, &self.settings) {
            self.notice = Some(notice);
            cx.notify();
            return;
        }
        self.link_start = Some(position);
        self.start(video, paused);
        // After `start`, which clears notices.
        self.notice = Some(notice);
        self.sync_embed();
        cx.notify();
    }

    /// Toggle Audio only from the player menu for this and later videos, reloading at the same
    /// place and paused state.
    pub(crate) fn toggle_audio_only(&mut self, cx: &mut Context<Self>) {
        let Some(video) = self.current.clone() else {
            self.settings.audio_only = !self.settings.audio_only;
            self.settings.save();
            self.notice = Some(format!("Audio only: {}", if self.settings.audio_only { "on" } else { "off" }));
            cx.notify();
            return;
        };
        let on = self.picked_quality().map_or(self.settings.audio_only, |h| h == 0);
        let audio_only = !on;
        self.settings.audio_only = audio_only;
        // Drop a per-video quality pick so the toggle applies to this video too.
        self.settings.quality_override.remove(&video.id);
        self.quality = None;
        self.settings.save();
        let notice = format!("Audio only: {}", if audio_only { "on" } else { "off" });
        let Some((position, paused)) = self.state.as_ref().filter(|s| s.playing).map(|s| (s.position, s.paused)) else {
            self.notice = Some(notice);
            self.sync_embed();
            cx.notify();
            return;
        };
        self.link_start = Some(position);
        self.start(video, paused);
        self.notice = Some(notice);
        self.sync_embed();
        cx.notify();
    }

    /// Pick an audio track from the player menu. Shaka switches tracks live; mpv resolves one
    /// audio format, so the video is reloaded at the same place with the chosen track.
    pub(crate) fn pick_audio_track(&mut self, id: String, label: String, cx: &mut Context<Self>) {
        let Some(video) = self.current.clone() else { return };
        let Some((position, paused)) = self.state.as_ref().filter(|s| s.playing).map(|s| (s.position, s.paused)) else { return };
        if self.player.select_audio_track(&id) {
            self.menu_audio_current = Some(id);
            self.notice = Some(format!("Audio track: {label}"));
            cx.notify();
            return;
        }
        if let Err(e) = crate::backend::stream::set_audio_track_choice(&video.id, Some(&id)) {
            self.notice = Some(format!("Audio track: {e}"));
            cx.notify();
            return;
        }
        crate::backend::prefetch::forget(&video.id);
        self.link_start = Some(position);
        self.start(video, paused);
        self.menu_audio_current = Some(id);
        self.notice = Some(format!("Audio track: {label}"));
        self.sync_embed();
        cx.notify();
    }

    /// The player's refresh button: restart the video at the same spot. mpv can keep running
    /// with only audio or a stuck picture; a fresh load gets it back without a restart.
    pub(crate) fn refresh_video(&mut self, cx: &mut Context<Self>) {
        if self.casting.is_some() {
            return;
        }
        let Some(video) = self.current.clone() else { return };
        let (position, paused) = self.state.as_ref().map(|s| (s.position, s.paused)).unwrap_or((0., false));
        prefetch::forget(&video.id);
        self.stall = None;
        self.stall_retried = None;
        self.link_start = Some(position);
        self.start(video, paused);
        self.sync_embed();
        cx.notify();
    }

    /// Next playback speed in SPEEDS, wrapping around.
    pub(crate) fn cycle_speed(&mut self, cx: &mut Context<Self>) {
        let i = SPEEDS.iter().position(|s| *s == self.settings.speed).map_or(1, |i| (i + 1) % SPEEDS.len());
        self.set_speed(SPEEDS[i], cx);
    }

    /// Pick a playback speed from the player menu.
    pub(crate) fn set_speed(&mut self, speed: f32, cx: &mut Context<Self>) {
        self.settings.speed = speed;
        self.settings.save();
        self.player.set_speed(speed);
        cx.notify();
    }

    /// Play or pause: the receiver while casting, else the local player.
    pub(crate) fn pause_toggle(&mut self, cx: &mut Context<Self>) {
        if let Some(st) = self.casting.as_mut().and_then(|c| c.status.as_mut()) {
            st.paused = !st.paused;
            self.cast_ctl(serde_json::json!({ "action": "toggle" }), cx);
            cx.notify();
        } else if self.casting.is_none() {
            self.player.toggle_pause();
            if let Some(st) = self.state.as_mut() {
                st.paused = !st.paused;
                // The helper may exit before the next mpv poll confirms this command.
                #[cfg(feature = "native-sabr")]
                if let Some(session) = self.player.native.as_mut() {
                    session.paused = st.paused;
                }
            }
        }
    }

    /// Seek by `secs`: the receiver while casting, else the local player.
    pub(crate) fn seek_by(&mut self, secs: f64, cx: &mut Context<Self>) {
        match self.casting.as_ref().and_then(|c| c.status.as_ref()) {
            Some(st) => self.seek_to((st.position + secs).max(0.), cx),
            None if self.casting.is_none() => {
                // Show where it is going while mpv fetches the new range.
                self.seek_target = Some(((self.state.as_ref().map_or(0., |s| s.position) + secs).max(0.), Instant::now()));
                #[cfg(feature = "native-sabr")]
                if let (Some(session), Some((target, _))) = (&self.player.native, self.seek_target) {
                    session.update(target, self.settings.speed);
                }
                self.player.seek_relative(secs);
                cx.notify();
            }
            None => {}
        }
    }

    /// Seek to `secs`: the receiver while casting, else the local player.
    pub(crate) fn seek_to(&mut self, secs: f64, cx: &mut Context<Self>) {
        if let Some(st) = self.casting.as_mut().and_then(|c| c.status.as_mut()) {
            let secs = if st.duration > 0. { secs.min(st.duration) } else { secs };
            st.position = secs;
            self.cast_ctl(serde_json::json!({ "action": "seek", "position": secs }), cx);
            cx.notify();
        } else if self.casting.is_none() {
            self.seek_target = Some((secs.max(0.), Instant::now()));
            #[cfg(feature = "native-sabr")]
            if let Some(session) = &self.player.native {
                session.update(secs.max(0.), self.settings.speed);
            }
            self.player.seek_absolute(secs);
            cx.notify();
        }
    }

    /// Change the volume by `delta` percent (unmuting when raising it).
    pub(crate) fn change_volume(&mut self, delta: f32, cx: &mut Context<Self>) {
        if delta > 0. && self.state.as_ref().is_some_and(|s| s.muted) {
            self.player.toggle_mute();
        }
        self.set_volume(self.settings.volume + delta, cx);
    }

    pub(crate) fn set_volume(&mut self, volume: f32, cx: &mut Context<Self>) {
        let volume = volume.clamp(0., 100.).round();
        self.settings.volume = volume;
        self.settings.save();
        self.volume_set = Instant::now();
        self.player.set_volume(volume);
        if !self.settings.volume_control {
            self.notice = Some(format!("Volume {volume}%"));
        }
        cx.notify();
    }

    pub(crate) fn toggle_play(&mut self, cx: &mut Context<Self>) {
        if self.casting.is_some() {
            self.pause_toggle(cx);
        } else if self.state.is_some() {
            self.player.toggle_pause();
        } else if let Some(v) = self.current.clone() {
            self.play(v, None, cx);
        }
    }

    /// Load the last-watched video paused, so Resume starts instantly. Only when it can play
    /// inside gputube; our X11 window may need a few ticks to show up in the WM's client list.
    pub(crate) fn preload(&mut self, cx: &mut Context<Self>) {
        if self.preloaded || self.player.alive() {
            self.preloaded = true;
            return;
        }
        if self.player.kind() == BackendKind::Shaka {
            if self.embed.is_none() {
                self.embed = Embed::new().map(|e| Rc::new(RefCell::new(e)));
            }
            let Some(video) = self.current.clone() else {
                // Nothing to resume: still start the Shaka webview and warm its page so the
                // first video starts without paying for WebKit and JavaScript setup.
                let wid = self.embed.as_ref().and_then(|e| {
                    let mut e = e.borrow_mut();
                    e.set_input_transparent(true);
                    e.id()
                });
                if let Some(wid) = wid {
                    self.player.prepare(Some(wid));
                    self.preloaded = true;
                    cx.notify();
                } else if self.ticks > 20 {
                    self.preloaded = true;
                }
                return;
            };
            if let Some(e) = &self.embed {
                e.borrow_mut().set_input_transparent(true);
                self.start(video, true);
                self.preloaded = true;
                cx.notify();
            } else if self.ticks > 20 {
                self.preloaded = true;
            }
            return;
        }
        let Some(video) = self.current.clone() else { return };
        if self.embed.is_none() {
            self.embed = Embed::new().map(|e| Rc::new(RefCell::new(e)));
        }
        if self.embed.is_some() {
            self.start(video, true);
            self.preloaded = true;
            cx.notify();
        } else if self.ticks > 20 {
            self.preloaded = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buffering() -> player::State {
        player::State { path: "stream".into(), paused_for_cache: true, duration: 60., ..Default::default() }
    }

    #[test]
    fn fast_polling_expires_and_never_delays_a_regular_tick() {
        let ms = Duration::from_millis;
        assert_eq!(poll_delay(true, ms(10), ms(250)), ms(40));
        assert_eq!(poll_delay(true, ms(900), ms(250)), ms(100));
        assert_eq!(poll_delay(true, ms(3000), ms(250)), ms(250));
        assert_eq!(poll_delay(true, ms(20), ms(9)), ms(9));
        assert_eq!(poll_delay(false, ms(10), ms(250)), ms(250));
    }

    #[test]
    fn prefetch_backoff_is_independent_of_pending_and_cache_lifetime() {
        let now = Instant::now();
        let later = |seconds| now + Duration::from_secs(seconds);
        assert!(PrefetchState::Pending.skip(later(600)));
        let failed = PrefetchState::completed(now, None);
        assert!(failed.skip(later(29)));
        assert!(!failed.skip(later(30)));
        let cached = PrefetchState::completed(now, Some(prefetch::TTL));
        assert!(cached.skip(later(599)));
        assert!(!cached.skip(later(600)));
        let expiring = PrefetchState::completed(now, Some(Duration::from_secs(3)));
        assert!(!expiring.skip(later(3)));
    }

    #[test]
    fn late_chapters_require_the_same_load_and_an_empty_list() {
        let mut state = player::State { playing: true, path: "video".into(), ..Default::default() };
        assert!(needs_chapters(Some(&state), "video", 1, 1));
        assert!(!needs_chapters(Some(&state), "video", 1, 3));
        assert!(!needs_chapters(Some(&state), "other", 1, 1));
        assert!(!needs_chapters(None, "video", 1, 1));
        state.chapters.push((0., "Existing".into()));
        assert!(!needs_chapters(Some(&state), "video", 1, 1));
    }

    #[test]
    fn timing_excludes_stale_failed_and_buffering_polls() {
        let result = |s: player::State| load_result(Some(&s), Some("stream"));
        let playing = player::State { playing: true, paused_for_cache: false, ..buffering() };
        assert_eq!(result(playing.clone()), "playing");
        assert_eq!(result(player::State { paused: true, ..playing.clone() }), "paused");
        assert_eq!(result(player::State { idle: true, ..playing.clone() }), "incomplete");
        assert_eq!(result(player::State { error: Some("failed".into()), ..playing.clone() }), "incomplete");
        assert_eq!(result(player::State { path: "old".into(), ..playing }), "incomplete");
        assert_eq!(result(buffering()), "incomplete");
        assert_eq!(load_result(None, None), "incomplete");
    }

    #[test]
    fn a_stream_that_buffers_before_the_first_frame_is_a_stall() {
        let waited = |s| Duration::from_secs(s);
        assert!(buffering_at_start(&buffering(), Some("stream"), true, waited(11)));
        // Too early, another video's state, not loading, paused, seeking, or failed: not this case.
        assert!(!buffering_at_start(&buffering(), Some("stream"), true, waited(5)));
        assert!(!buffering_at_start(&buffering(), Some("other"), true, waited(11)));
        assert!(!buffering_at_start(&buffering(), Some("stream"), false, waited(11)));
        let paused = player::State { paused: true, ..buffering() };
        assert!(!buffering_at_start(&paused, Some("stream"), true, waited(11)));
        let seeking = player::State { seeking: true, ..buffering() };
        assert!(!buffering_at_start(&seeking, Some("stream"), true, waited(11)));
        let failed = player::State { error: Some("403".into()), ..buffering() };
        assert!(!buffering_at_start(&failed, Some("stream"), true, waited(11)));
    }

    #[test]
    fn loading_ends_when_the_video_plays_or_fails_not_on_transient_idle() {
        let waited = |s| Duration::from_secs(s);
        let ready = player::State { path: "stream".into(), playing: true, ..Default::default() };
        assert!(load_finished(&ready, Some("stream"), waited(1)));
        // Waiting for the first frame is not playing yet.
        let buffering = player::State { paused_for_cache: true, ..ready.clone() };
        assert!(!load_finished(&buffering, Some("stream"), waited(1)));
        // Paused after opening is ready even with paused-for-cache left set.
        let paused = player::State { paused: true, ..buffering };
        assert!(load_finished(&paused, Some("stream"), waited(1)));
        // Another video's state never ends this load.
        assert!(!load_finished(&ready, Some("other"), waited(1)));
        // Transient idle while the old file stops is not a failure; later idle is.
        let idle = player::State { idle: true, ..Default::default() };
        assert!(!load_finished(&idle, Some("stream"), waited(1)));
        assert!(load_finished(&idle, Some("stream"), waited(4)));
    }

    #[test]
    fn a_load_that_stays_on_the_old_video_is_a_stall() {
        let waited = |s| Duration::from_secs(s);
        let old = player::State { path: "old".into(), playing: true, duration: 60., ..Default::default() };
        assert!(on_another_video(&old, Some("new"), true, waited(11)));
        // Too early, the right video, not loading, nothing loaded, or ended: not this case.
        assert!(!on_another_video(&old, Some("new"), true, waited(5)));
        assert!(!on_another_video(&old, Some("old"), true, waited(11)));
        assert!(!on_another_video(&old, Some("new"), false, waited(11)));
        assert!(!on_another_video(&player::State { idle: true, ..Default::default() }, Some("new"), true, waited(11)));
        assert!(!on_another_video(&player::State { ended: true, ..Default::default() }, Some("new"), true, waited(11)));
    }
}
