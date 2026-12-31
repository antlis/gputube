use super::*;

/// How long mpv may hold still (playing, or buffering before the first frame) before the
/// stream is dropped and looked up again: YouTube sometimes hands out a stream that delivers.
const STALL: Duration = Duration::from_secs(10);

/// A load that just began (and a fresh mpv, which starts idle) reports idle for a moment: only
/// after this does an idle state mean the load failed.
pub(super) const LOAD_GRACE: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FailureKind {
    Load,
    Stalled,
    Player,
}

fn clean_detail(raw: &str) -> Option<String> {
    let line = raw.lines().map(str::trim).find(|line| !line.is_empty())?;
    let mut out: String = line.chars().take(480).collect();
    if line.chars().count() > 480 {
        out.push('…');
    }
    Some(out)
}

/// Turn a failed lookup or player error into the user-facing explanation shown on the video.
fn playback_failure(raw: Option<&str>, connected: bool, kind: FailureKind) -> PlaybackError {
    let text = raw.unwrap_or("").trim();
    let lower = text.to_ascii_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|needle| lower.contains(needle));
    let detail = clean_detail(text);
    let (title, explanation) = if has(&[
        "not a bot",
        "sign in to confirm",
        "confirm your age",
        "login_required",
        "age_check_required",
        "age-restricted",
        "use --cookies",
        "members-only",
        "join this channel",
        "private video",
    ]) {
        if connected {
            (
                "YouTube requested verification",
                "YouTube refused to provide a video stream until this request was verified again. Your account is connected, but a browser sign-in can expire or be rotated by YouTube without you logging out, and its bot check can also reject a session or network.\n\nReconnect your YouTube account in Settings → Account, try another network, then select Retry.",
            )
        } else {
            (
                "YouTube blocked anonymous playback",
                "YouTube refused to give this app a playable stream because the playback request was anonymous. YouTube applies this bot check to some videos, networks and IP addresses, and it can start suddenly even though the same video still plays in your browser — the browser has a signed-in session.\n\nConnect your YouTube account in Settings → Account (choose the browser profile where you are signed in), or try another network, then select Retry.",
            )
        }
    } else if has(&["403", "forbidden"]) {
        (
            "YouTube refused the stream (HTTP 403)",
            "The video server rejected the stream URLs even after the app refreshed them and tried again. The links may have expired, or YouTube refused this network, IP address, age check or session.\n\nSelect Retry to fetch fresh links. If it repeats, reconnect your account in Settings → Account, try another network, or open the video in your browser.",
        )
    } else if has(&["429", "too many requests"]) {
        (
            "YouTube rate-limited this video (HTTP 429)",
            "YouTube asked the app to slow down and did not provide a playable stream. This usually clears shortly, or after switching networks.\n\nWait a little and select Retry, or open the video in your browser.",
        )
    } else if has(&["404", "unavailable", "not available", "has been removed", "deleted video", "no playable stream", "no video formats"]) {
        (
            "This video isn't available",
            "YouTube has no playable stream for this video from this app. It may be private, removed, region-restricted, age-restricted or awaiting release.\n\nOpen it in your browser to check whether it plays there. If it only fails here, reconnect your account in Settings → Account or try another network.",
        )
    } else if has(&["timed out", "timeout", "connection refused", "connection reset", "network is unreachable", "failed to resolve", "temporary failure", "resolve host", "broken pipe", "ssl"]) {
        (
            "Couldn't reach YouTube's video server",
            "The lookup or media request failed while connecting to YouTube. The connection may be offline, blocked by a proxy/VPN, or timing out.\n\nCheck the network (and any proxy in Settings → Advanced), then select Retry or open the video in your browser.",
        )
    } else if kind == FailureKind::Player {
        (
            "The player couldn't start this video",
            "mpv did not accept the video or the player stopped before opening it. The previous video may still be holding the player, or the playback engine could not start.\n\nSelect Retry to start a fresh player. If it keeps failing, open the video in your browser or check the mpv path in Settings.",
        )
    } else if kind == FailureKind::Stalled {
        (
            "YouTube stopped sending this video",
            "Playback made no progress after the app refreshed the stream links and tried again. YouTube's servers may have dropped the stream, or the chosen quality/format may not be delivered on this connection.\n\nSelect Retry; if it repeats, try another quality, reconnect your account in Settings → Account, or open the video in your browser.",
        )
    } else {
        (
            "YouTube didn't return a playable stream",
            "The app refreshed the video's stream links and retried once, but YouTube still gave nothing mpv could play. The video may be private, removed, region-restricted, age-restricted, or YouTube may be blocking anonymous or automated playback from this network.\n\nSelect Retry. If it fails again, open the video in your browser to check it, connect your account in Settings → Account, or try another network.",
        )
    };
    PlaybackError { title: title.to_string(), explanation: explanation.to_string(), detail }
}

/// Plain-text report copied from the playback error overlay.
pub(crate) fn playback_error_report(video: &Video, error: &PlaybackError) -> String {
    let mut out = format!("{}\n\n{}", error.title, error.explanation);
    if let Some(detail) = &error.detail {
        out.push_str("\n\nPlayer detail: ");
        out.push_str(detail);
    }
    out.push_str("\n\nVideo: ");
    out.push_str(&video.url());
    out
}

/// A wake can outlive its mpv instance. Accept only a live snapshot of the
/// displayed file. Leave position, actions and other state for the regular tick.
pub(super) fn confirm_pause(
    current: &mut player::State,
    sample: &player::State,
    native_source: Option<&str>,
) -> bool {
    // SABR replaces the transport path with the YouTube URL on regular ticks.
    let expected = native_source.unwrap_or(&current.path);
    if !sample.playing || sample.idle || sample.path.is_empty() || sample.path != expected {
        return false;
    }
    current.paused = sample.paused;
    true
}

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

// mpv reports the HTTP status only after end-file confirms failure.
// Allow a short window for a replacement command to clear the previous status.
fn rejected(s: &player::State) -> bool {
    s.error.as_deref().is_some_and(|e| e.starts_with("HTTP error 403"))
}

fn idle_failure(s: &player::State, waited: Duration) -> bool {
    s.idle && (waited > LOAD_GRACE || (rejected(s) && waited >= Duration::from_millis(500)))
}

/// Whether the load of the video at `url` is over: it is playing (or paused after opening) with
/// a frame, or the player went idle after the load grace (the load failed). A transient idle
/// while the old file stops before the new one opens is not the end of the load.
pub(super) fn load_finished(s: &player::State, url: Option<&str>, waited: Duration) -> bool {
    let ours = Some(s.path.as_str()) == url;
    (s.playing && ours && (s.paused || !s.paused_for_cache)) || idle_failure(s, waited)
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
        if self.casting.is_some() || video.live {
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
                if this.casting.is_some()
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
        let path = self.playback_media_path(video);
        let result = player::play_separate(&self.cfg, &self.settings, &path, start);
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
        self.pip = !self.pip;
        if let (true, Some(video)) = (self.player.alive(), self.current.clone()) {
            let paused = self.state.as_ref().is_some_and(|s| s.paused);
            self.start(video, paused);
        }
        self.sync_embed();
        cx.notify();
    }

    /// Whether the video has its hover bar (mpv's controls.lua);
    /// when off, the app's playback buttons under the video are used.
    pub(crate) fn hover_controls(&self) -> bool {
        self.settings.video_controls
    }

    /// Show mpv's window only when it has something current to show and nothing covers it.
    pub(crate) fn sync_embed(&mut self) {
        let menu_over_player = self.video_menu.as_ref().is_some_and(|m| m.2);
        let cut_hole = menu_over_player;
        let in_scene = self.embed.as_ref().is_some_and(|e| e.borrow().draws_in_gpui());
        let can_overlay = self.embed.as_ref().is_some_and(|e| e.borrow().can_overlay());
        let base_visible = self.player.alive()
            && !(self.loading && self.hide_while_loading)
            && self.playback_error.is_none()
            && !self.pip
            && self.casting.is_none()
            // Audio only: keep showing the thumbnail.
            && !self.settings.audio_only
            && self.picked_quality() != Some(0);
        let visible = base_visible
            && (in_scene
                || ((self.picker.is_none() || self.picker_side)
                    && !self.quick_jump
                    && !self.show_keys
                    // On X11 the menu cuts its rectangle out of the video window instead, so the video
                    // keeps playing and the menu is drawn over it.
                    && !(menu_over_player && !can_overlay)
                    && !self.lower_full
                    && (!self.right_collapsed || self.picker_side)
                    // GPUI dialogs and the connect screen are overlays; a native child window would
                    // float above them.
                    && !self.download_confirm_open()
                    && !self.welcome_visible()));
        if let Some(e) = &self.embed {
            let mut e = e.borrow_mut();
            if !cut_hole {
                e.set_hole(None);
            }
            // While a menu is over the video, the app gets the pointer so the backdrop closes it.
            e.set_input_transparent(menu_over_player);
            e.set_visible(visible);
        }
    }

    /// Play `video`; `queue` is the list it was picked from (None keeps the current one).
    pub(crate) fn play(&mut self, video: Video, queue: Option<Arc<[Video]>>, cx: &mut Context<Self>) {
        self.play_queue(video, queue, false, cx);
    }

    /// `play`, choosing whether a kept playlist leads Next before Up next.
    pub(crate) fn play_queue(&mut self, video: Video, queue: Option<Arc<[Video]>>, leads_next: bool, cx: &mut Context<Self>) {
        // A deliberate replay gets a new retry budget, even for the same ID.
        self.stall_retried = None;
        self.end_retried = None;
        // The old video's text is gone; a selection over it means nothing now.
        self.text_sel = None;
        if let Some(queue) = queue {
            self.queue = queue;
            self.queue_leads_next = leads_next;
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
            self.up_next_version = self.up_next_version.wrapping_add(1);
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
        if !self.cfg.has_auth() && channel_changed && !self.settings.custom_recs {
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
            || !proxy::is_direct()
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
        if let Some(rows) = self.left_videos() {
            ids.extend(rows.take(2).map(|v| v.id.clone()));
        }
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
                    let id = this.left_videos().and_then(|mut rows| rows.nth(cursor).map(|v| v.id.clone()));
                    if let Some(id) = id {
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
        // An HDR restart stays native for this video. A different video gets
        // a fresh texture host, including when both hosts run in-process.
        if self
            .gpu_hdr_video
            .as_ref()
            .is_some_and(|id| id != &video.id)
        {
            self.player.stop();
            if let Some(old) = self.embed.take() {
                old.borrow_mut().set_visible(false);
            }
            self.gpu_hdr_video = None;
            self.gpu_fallback = None;
        }
        self.playback_error = None;
        // A restart of the same video is a new playback, not the end already handled.
        self.ended = None;
        prefetch::clear_failure(&video.id);
        self.segments_sent = None;
        self.load_attempt += 1;
        self.load_requested = Instant::now();
        crate::backend::media_preload::promote(&video.id);
        let _ = self.wake_poll.try_send(());
        // Another video: what failed for the last one says nothing about this one.
        if self.current.as_ref().is_none_or(|c| c.id != video.id) {
            self.stall_retried = None;
            self.end_retried = None;
        }
        // Fetch the captions ahead of the first view of the transcript or subtitles.
        self.subs_wanted = (self.settings.subtitles || self.settings.transcript).then(|| video.id.clone());
        // Hide the outgoing picture before even a deferred SABR handoff.
        if self.current.as_ref().is_some_and(|old| old.id != video.id)
            && let Some(embed) = &self.embed
        {
            embed.borrow_mut().set_visible(false);
        }
        self.player.native = None;
        if self.try_native(&video, paused) {
            self.current = Some(video);
            self.casting = None;
            self.state = None;
            self.loading = true;
            self.load_started = Instant::now();
            return;
        }
        self.dispatch(video, paused);
    }

    fn try_native(&mut self, video: &Video, paused: bool) -> bool {
        if !crate::backend::native_sabr::enabled(&self.settings)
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

    /// Restart once on native playback, keeping the current position.
    pub(crate) fn fallback_gpu(&mut self, reason: platform::GpuFallback, cx: &mut Context<Self>) {
        self.gpu_fallback = Some(match reason {
            platform::GpuFallback::Hdr(message) => {
                self.gpu_hdr_video = self.current.as_ref().map(|video| video.id.clone());
                eprintln!("gputube: {message}");
                message
            }
            platform::GpuFallback::Failure(error) => {
                self.gpu_opt_in = false;
                eprintln!("gputube: GPU video failed ({error}); switching to native playback");
                error
            }
        });
        // Reset the in-process player before cleanup marks its host dead.
        // Otherwise polling can keep checking that host instead of native mpv.
        self.player.stop();
        if let Some(old) = self.embed.take() {
            if let Some(cleanup) = old.borrow_mut().cleanup() {
                self.gpu_cleanups.push(cleanup);
            }
        }
        let (embed, reason) =
            Embed::new(false, self.gpu_wake.clone(), self.wake_poll.clone(), None);
        if let Some(reason) = reason {
            self.gpu_fallback = Some(reason);
        }
        self.embed = embed.map(|e| Rc::new(RefCell::new(e)));
        let paused = self.state.as_ref().is_some_and(|s| s.paused);
        let position = self.state.as_ref().map(|s| s.position).or_else(|| {
            self.current.as_ref().map(|v| self.history.position(&v.id))
        });
        if let Some(video) = self.current.clone() {
            self.link_start = position;
            self.start(video, paused);
        }
        self.sync_embed();
        cx.notify();
    }

    fn init_embed(&mut self) {
        if self.embed.is_none() {
            let (embed, fallback) = Embed::new(
                self.gpu_opt_in && self.gpu_hdr_video.is_none(),
                self.gpu_wake.clone(),
                self.wake_poll.clone(),
                self.gpu_uuid,
            );
            if let Some(reason) = fallback {
                self.gpu_opt_in = false;
                self.gpu_fallback = Some(reason);
            }
            self.embed = embed.map(|e| Rc::new(RefCell::new(e)));
            if self.embed.is_none() {
                eprintln!("gputube: can't create a video window, using mpv's own window");
            }
        }
    }

    fn dispatch(&mut self, video: Video, paused: bool) {
        self.init_embed();
        if let Some(e) = &self.embed {
            e.borrow_mut().set_input_transparent(false);
        }
        // Wayland: mpv runs in this process and draws into the app's own surface.
        let host = self.embed.as_ref().filter(|_| !self.pip).and_then(|e| e.borrow().host());
        let wid = self.embed.as_ref().filter(|_| !self.pip).and_then(|e| {
            // mpv keeps its window unmapped if ours is hidden when it starts.
            if !e.borrow().draws_in_gpui() {
                e.borrow_mut().set_visible(true);
            }
            e.borrow().id()
        });
        self.casting = None;
        self.seek_target = None;
        let start = self.link_start.take().unwrap_or_else(|| self.history.position(&video.id));
        self.subs_pending = None;
        self.subs_wanted = (self.settings.subtitles || self.settings.transcript).then(|| video.id.clone());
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
        if self.picker.take().is_some() && self.video_menu.is_none() && self.queue_prompt.is_none() {
            self.focus_return = None;
        }
        self.closing_picker = None;
        self.picker_side = false;
        self.notice = None;
        // Windows has no console: a player that did not take the video has to say so on screen.
        let url = self.playback_media_path(&video);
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
        self.segments_sent = None;
        let result = self.player.play(req);
        if yt::timing_on() {
            let accepted = result.is_ok();
            yt::timing(&format!("playback attempt={} backend=Mpv restart={restarts} accepted={accepted} dispatch", self.load_attempt), self.load_requested);
        }
        if let Err(e) = result {
            self.current = Some(video);
            self.loading = false;
            self.hide_while_loading = false;
            self.stall = None;
            self.state = None;
            self.playback_error = Some(playback_failure(Some(&e), self.cfg.has_auth(), FailureKind::Player));
            self.player.stop();
            self.sync_embed();
            return;
        }
        self.current = Some(video);
        self.loading = true;
        self.load_started = Instant::now();
    }

    fn fail_playback(&mut self, video: &Video, kind: FailureKind, player_error: Option<&str>, cx: &mut Context<Self>) {
        let note = prefetch::failure_note(&video.id);
        let raw = note.as_deref().or(player_error);
        self.playback_error = Some(playback_failure(raw, self.cfg.has_auth(), kind));
        self.loading = false;
        self.hide_while_loading = false;
        self.stall = None;
        self.state = None;
        self.player.stop();
        self.sync_embed();
        cx.notify();
    }

    /// Retry the failed video from where it was, with a fresh lookup and retry budget.
    pub(crate) fn retry_playback(&mut self, cx: &mut Context<Self>) {
        let Some(video) = self.current.clone() else { return };
        let start = self.history.position(&video.id);
        self.playback_error = None;
        self.stall = None;
        self.stall_retried = None;
        self.end_retried = None;
        self.ended = None;
        self.link_start = Some(start);
        self.start(video, false);
        self.sync_embed();
        cx.notify();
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
                        self.fail_playback(&video, FailureKind::Stalled, s.error.as_deref(), cx);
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
                                self.fail_playback(&video, FailureKind::Stalled, s.error.as_deref(), cx);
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
                state.filter(|s| !s.ended && idle_failure(s, self.load_started.elapsed())),
                self.current.clone(),
                &self.casting,
                self.loading,
            ) {
                if self.stall_retried.as_ref().is_none_or(|(id, _)| id != &video.id) {
                    self.stall_retried = Some((video.id.clone(), true));
                    prefetch::reject_track(
                        &video.id,
                        &player::format_at(&self.settings, self.picked_quality()),
                        s.error.as_deref(),
                    );
                    self.link_start = Some(s.position);
                    self.start(video, false);
                    cx.notify();
                    return;
                }
                // The retry did not load either: the video is gone (private, removed, or a live
                // stream that ended). Hide the black mpv window and keep the thumbnail on screen.
                // Wait for the retry itself: mpv still says idle until the new load starts.
                if rejected(s) || self.load_started.elapsed() > STALL {
                    prefetch::forget(&video.id);
                    self.fail_playback(&video, FailureKind::Load, s.error.as_deref(), cx);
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
                                self.fail_playback(&video, FailureKind::Player, s.error.as_deref(), cx);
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
                    prefetch::reject_track(
                        &video.id,
                        &player::format_at(&self.settings, self.picked_quality()),
                        s.error.as_deref(),
                    );
                    self.link_start = Some(s.position);
                    self.start(video, false);
                    cx.notify();
                    return;
                }
                if self.load_started.elapsed() > LOAD_GRACE {
                    self.fail_playback(&video, FailureKind::Load, s.error.as_deref(), cx);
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
                            self.fail_playback(&video, FailureKind::Stalled, s.error.as_deref(), cx);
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

    /// Pick an audio track from the player menu. mpv resolves one
    /// audio format, so the video is reloaded at the same place with the chosen track.
    pub(crate) fn pick_audio_track(&mut self, id: String, label: String, cx: &mut Context<Self>) {
        let Some(video) = self.current.clone() else { return };
        let Some((position, paused)) = self.state.as_ref().filter(|s| s.playing).map(|s| (s.position, s.paused)) else { return };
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

    /// Autoplay switch on the hover bar and under the video (Settings → Playback: Autoplay next).
    pub(crate) fn toggle_autoplay(&mut self, cx: &mut Context<Self>) {
        self.settings.autoplay = !self.settings.autoplay;
        self.settings.save();
        self.player.set_autoplay(self.settings.autoplay);
        self.notice = Some(format!("Autoplay: {}", if self.settings.autoplay { "on" } else { "off" }));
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
                if let Some(session) = self.player.native.as_mut() {
                    session.paused = st.paused;
                }
            }
        }
    }

    /// Put the local player in the requested pause state without toggling blindly.
    pub(crate) fn set_playback_paused(&mut self, paused: bool) {
        self.player.set_paused(paused);
        if let Some(st) = self.state.as_mut() {
            st.paused = paused;
        }
        if let Some(session) = self.player.native.as_mut() {
            session.paused = paused;
        }
    }

    /// Seek by `secs`: the receiver while casting, else the local player.
    pub(crate) fn seek_by(&mut self, secs: f64, cx: &mut Context<Self>) {
        match self.casting.as_ref().and_then(|c| c.status.as_ref()) {
            Some(st) => self.seek_to((st.position + secs).max(0.), cx),
            None if self.casting.is_none() => {
                // Show where it is going while mpv fetches the new range.
                self.seek_target = Some(((self.state.as_ref().map_or(0., |s| s.position) + secs).max(0.), Instant::now()));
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
        let Some(video) = self.current.clone() else { return };
        self.init_embed();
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
    fn pause_confirmation_only_updates_the_current_files_pause_flag() {
        let mut current = player::State {
            path: "current".into(),
            playing: true,
            position: 15.,
            ..Default::default()
        };
        let original = current.clone();
        let mut sample = player::State {
            paused: true,
            position: 18.,
            action: "next".into(),
            ..current.clone()
        };
        assert!(confirm_pause(&mut current, &sample, None));
        assert_eq!(
            current,
            player::State {
                paused: true,
                ..original.clone()
            }
        );
        sample.paused = false;
        assert!(confirm_pause(&mut current, &sample, None));
        assert_eq!(current, original);

        sample.paused = true;
        let stream = player::State {
            path: "edl://stream".into(),
            ..sample.clone()
        };
        assert!(!confirm_pause(&mut current, &stream, Some("edl://other")));
        assert!(!confirm_pause(&mut current, &sample, Some(&stream.path)));
        assert_eq!(current, original);
        let mut native = original.clone();
        assert!(confirm_pause(&mut native, &stream, Some(&stream.path)));
        assert!(native.paused);
        assert_eq!(native.path, original.path);

        for invalid in [
            player::State {
                path: "replaced".into(),
                ..sample.clone()
            },
            player::State {
                path: String::new(),
                ..sample.clone()
            },
            player::State {
                playing: false,
                ..sample.clone()
            },
            player::State {
                idle: true,
                ..sample
            },
        ] {
            assert!(!confirm_pause(&mut current, &invalid, None));
            assert_eq!(current, original);
        }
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
        let refused = player::State { error: Some("HTTP error 403 (itag 303)".into()), ..idle };
        assert!(!load_finished(&refused, Some("stream"), Duration::from_millis(100)));
        assert!(load_finished(&refused, Some("stream"), waited(1)));
    }

    #[test]
    fn playback_failure_explains_anonymous_bot_checks_and_connected_verification() {
        let raw = "ERROR: [youtube] dQw4w9WgXcQ: Sign in to confirm you’re not a bot. Use --cookies-from-browser or --cookies for the authentication.";
        let anon = playback_failure(Some(raw), false, FailureKind::Load);
        assert_eq!(anon.title, "YouTube blocked anonymous playback");
        assert!(anon.explanation.contains("request was anonymous"));
        assert!(anon.explanation.contains("Settings → Account"));
        assert!(anon.detail.unwrap().contains("not a bot"));
        let connected = playback_failure(Some(raw), true, FailureKind::Load);
        assert_eq!(connected.title, "YouTube requested verification");
        assert!(connected.explanation.contains("Your account is connected"));
    }

    #[test]
    fn playback_error_report_includes_detail_and_url() {
        let video = Video {
            id: "DF5NvZXFIQM".into(),
            title: "Live stream".into(),
            channel: None,
            channel_url: None,
            duration: None,
            short: false,
            views: None,
            watched: None,
            live: true,
        };
        let error = playback_failure(Some("No video formats found!"), true, FailureKind::Load);
        let report = playback_error_report(&video, &error);
        assert!(report.starts_with("This video isn't available\n\n"));
        assert!(report.contains("\n\nPlayer detail: No video formats found!"));
        assert!(report.ends_with("\n\nVideo: https://www.youtube.com/watch?v=DF5NvZXFIQM"));
        let no_detail = PlaybackError { title: "Failed".into(), explanation: "Try again".into(), detail: None };
        assert_eq!(playback_error_report(&video, &no_detail), "Failed\n\nTry again\n\nVideo: https://www.youtube.com/watch?v=DF5NvZXFIQM");
    }

    #[test]
    fn playback_failure_classifies_http_network_and_unavailable_errors() {
        let forbidden = playback_failure(Some("HTTP error 403"), true, FailureKind::Load);
        assert_eq!(forbidden.title, "YouTube refused the stream (HTTP 403)");
        assert!(forbidden.explanation.contains("refreshed"));
        let limited = playback_failure(Some("HTTP Error 429: Too Many Requests"), true, FailureKind::Load);
        assert_eq!(limited.title, "YouTube rate-limited this video (HTTP 429)");
        let gone = playback_failure(Some("Video unavailable"), true, FailureKind::Load);
        assert_eq!(gone.title, "This video isn't available");
        let offline = playback_failure(Some("Failed to resolve host: timed out"), true, FailureKind::Load);
        assert_eq!(offline.title, "Couldn't reach YouTube's video server");
        let generic = playback_failure(None, false, FailureKind::Load);
        assert_eq!(generic.title, "YouTube didn't return a playable stream");
        assert!(generic.explanation.contains("refreshed"));
        assert!(generic.explanation.contains("Open") || generic.explanation.contains("open"));
        let stalled = playback_failure(None, false, FailureKind::Stalled);
        assert_eq!(stalled.title, "YouTube stopped sending this video");
        let player = playback_failure(Some("cannot start mpv: not found"), true, FailureKind::Player);
        assert_eq!(player.title, "The player couldn't start this video");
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
