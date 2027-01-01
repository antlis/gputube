use super::*;
use std::sync::atomic::Ordering;

/// Playlists that can receive the playing video, narrowed by the typed filter.
fn filter_save_targets(groups: &[Group], filter: &str, editable: &Option<Option<HashSet<String>>>) -> Vec<Group> {
    let filter = filter.to_lowercase();
    groups
        .iter()
        // "Liked videos" isn't a playlist you can add to, nor are ones you only saved from others
        // (Watch later is not in YouTube's list, and always works).
        .filter(|g| g.id != "LL" && g.title.to_lowercase().contains(&filter))
        .filter(|g| match editable {
            Some(Some(editable)) => g.id == "WL" || editable.contains(&g.id),
            Some(None) => true,
            None => false,
        })
        .cloned()
        .collect()
}

impl GpuTube {
    /// An account list failed like a login that stopped working (expired cookies, a browser
    /// profile that is gone): show it in Settings → Account, where Try again / Choose another
    /// browser are, instead of leaving only failed lists.
    pub(crate) fn note_login_failure(&mut self, key: &str, error: &str) {
        if ["subs", "feed", "history", "playlists", "recs"].contains(&key) {
            self.login_failed(error);
        }
    }

    pub(crate) fn login_failed(&mut self, error: &str) {
        if self.cfg.has_auth() && looks_like_login_error(error) && matches!(self.connect, Connect::Idle) {
            // The browser's cookies couldn't be read (step 1), or YouTube didn't accept them (2).
            let step = if error.to_lowercase().contains("cookie") { 1 } else { 2 };
            self.connect = Connect::Failed { step, error: session_hint(error.to_string()) };
        }
    }

    pub(crate) fn open_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let video = self.current.clone();
        self.open_save_video(video, window, cx);
    }

    /// Open the playlist picker for a resolved pasted-link video instead of the playing one.
    pub(crate) fn open_save_for(&mut self, video: Video, window: &mut Window, cx: &mut Context<Self>) {
        self.open_save_video(Some(video), window, cx);
    }

    fn open_save_video(&mut self, video: Option<Video>, window: &mut Window, cx: &mut Context<Self>) {
        self.open_picker(Picker::Playlists, window, cx);
        self.picker_video = video.clone();
        self.save_editable = None;
        if self.local_data() {
            self.refresh_local_playlists();
            let editable = self.local_playlists.playlists.iter().map(|p| p.id.clone()).collect();
            self.save_editable = Some(Some(editable));
        } else {
            if let Some(video) = video {
                let target_id = video.id.clone();
                let id = video.id;
                self.with_account(cx, move |a| a.save_options(&id), move |this, res, cx| {
                    // Ignore an answer for a video the picker has moved on from.
                    if this.picker == Some(Picker::Playlists)
                        && this.picker_video.as_ref().is_some_and(|c| c.id == target_id)
                    {
                        this.save_editable = Some(res.ok().map(|o| o.into_iter().map(|o| o.id).collect()));
                        cx.notify();
                    }
                });
            } else {
                self.save_editable = Some(None);
            }
            if matches!(self.playlists.groups, Load::Idle) {
                self.fetch_tab(cx, "playlists", |s| &mut s.playlists.groups, Some("playlists".into()), |cfg, on| yt::playlists(cfg, on));
            }
        }
    }

    pub(crate) fn open_picker(&mut self, picker: Picker, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker.is_none() && self.video_menu.is_none() && self.queue_prompt.is_none() {
            self.focus_return = self.kb_focus;
        }
        self.kb_focus = None;
        self.picker = Some(picker);
        self.picker_video = None;
        if picker == Picker::Chapters {
            self.chapter_tab = if self.chapter_list().is_empty() { ChapterTab::Transcript } else { ChapterTab::Chapters };
        }
        self.clear_picker_filter();
        self.closing_picker = None;
        self.picker_side = Self::side_picker_fits(self.workspace_content_bounds(window).2);
        window.focus(&self.picker_focus);
        self.sync_embed();
        cx.notify();
    }

    /// The In this video button toggles its picker like the other player-panel buttons.
    pub(crate) fn toggle_chapters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker == Some(Picker::Chapters) {
            self.close_picker(window, cx);
        } else {
            self.open_picker(Picker::Chapters, window, cx);
        }
    }

    pub(crate) fn show_chapter_tab(&mut self, tab: ChapterTab, window: &mut Window, cx: &mut Context<Self>) {
        if self.chapter_tab == tab {
            return;
        }
        self.chapter_tab = tab;
        self.clear_picker_filter();
        window.focus(&self.picker_focus);
        cx.notify();
    }

    pub(crate) fn close_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let closed = self.picker.take();
        if closed == Some(Picker::Chapters) {
            self.chapter_shown = None;
        }
        self.closing_picker = if self.picker_side && self.settings.animations && !self.settings.reduce_motion {
            closed
        } else {
            None
        };
        self.picker_side = false;
        self.picker_video = None;
        self.kb_focus = self.focus_return.take();
        window.focus(&self.root_focus);
        self.sync_embed();
        cx.notify();
    }

    /// Playlists you can save to, narrowed by the typed filter.
    pub(crate) fn save_targets(&self) -> Vec<Group> {
        let local_groups;
        let groups: &[Group] = if self.local_data() {
            local_groups = self.local_playlists.groups();
            &local_groups
        } else {
            self.playlists.groups.items()
        };
        filter_save_targets(groups, &self.picker_filter, &self.save_editable)
    }

    /// Apply a local playlist change in memory and persist it on the background writer.
    /// Only the latest edit completes visibly; a failed write restores the previous list.
    pub(crate) fn update_local_playlists<R: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        mutate: impl FnOnce(&mut store::LocalPlaylists) -> R,
        done: impl FnOnce(&mut Self, R, &mut Context<Self>) + 'static,
    ) {
        if !self.startup_local_loaded {
            self.notice = Some("Local playlists are still loading — try again.".into());
            cx.notify();
            return;
        }
        let generation = self.data_generation.load(Ordering::Relaxed);
        let previous = self.local_playlists.clone();
        let version = self.local_playlists_version.wrapping_add(1);
        self.local_playlists_version = version;
        let result = mutate(&mut self.local_playlists);
        let snapshot = self.local_playlists.clone();
        let rx = store::save_data_queued("local_playlists", snapshot);
        self.refresh_local_playlists();
        cx.spawn(async move |this, cx| {
            let res = loop {
                match rx.try_recv() {
                    Ok(res) => break res,
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        cx.background_executor().timer(std::time::Duration::from_millis(20)).await;
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => break Err("store writer stopped".into()),
                }
            };
            this.update(cx, |this, cx| {
                if this.local_playlists_version != version {
                    return;
                }
                match res {
                    Ok(()) => {
                        if this.data_generation.load(Ordering::Relaxed) == generation {
                            done(this, result, cx);
                            cx.notify();
                        }
                    }
                    Err(e) => {
                        this.local_playlists = previous;
                        if this.local_data() {
                            this.refresh_local_playlists();
                        }
                        if this.data_generation.load(Ordering::Relaxed) == generation {
                            this.notice = Some(format!("Couldn't save local playlists: {e}"));
                            cx.notify();
                        }
                    }
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn pick_chapter(&mut self, start: f64, cx: &mut Context<Self>) {
        self.seek_to(start, cx);
    }

    pub(crate) fn clear_picker_filter(&mut self) {
        self.picker_filter.clear();
        self.caret = Caret::default();
        self.picker_filter_changed();
    }

    fn picker_filter_changed(&mut self) {
        if self.picker == Some(Picker::Chapters) {
            self.chapter_shown = None;
            self.chapters_scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
    }

    /// Type to filter, Enter selects the first match, Esc closes.
    pub(crate) fn picker_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match edit_text(&mut self.caret, "picker", &mut self.picker_filter, ev, cx) {
            Edit::Submit if self.picker == Some(Picker::Chapters) => match self.chapter_tab {
                ChapterTab::Chapters => {
                    let chapters = self.chapter_list();
                    if let Some(&i) = chapter_matches(&chapters, &self.picker_filter).first() {
                        let start = chapters[i].0;
                        self.pick_chapter(start, cx);
                    }
                }
                ChapterTab::Transcript => {
                    if let Some((start, _)) = self.transcript_lines().first() {
                        let start = *start;
                        self.seek_link(start, cx);
                    }
                }
            },
            Edit::Submit => {
                if let Some(g) = self.save_targets().into_iter().next() {
                    self.save_to(g, window, cx);
                }
            }
            Edit::Cancel => self.close_picker(window, cx),
            Edit::Changed => self.picker_filter_changed(),
            Edit::Moved => {}
            Edit::Ignored => {
                cx.stop_propagation();
                return;
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// The CC button under the player: only where the hover bar's can't be used (hover controls
    /// off, picture-in-picture, casting), since that one does the same.
    pub(crate) fn cc_under_player(&self) -> bool {
        self.settings.subtitles_button && (!self.hover_controls() || self.pip || self.casting.is_some())
    }

    pub(crate) fn account_buttons(&self) -> bool {
        self.cfg.has_auth() && self.account_buttons_shown()
    }

    /// Some account button is switched on: shown signed out too, greyed (there is no state).
    pub(crate) fn account_buttons_shown(&self) -> bool {
        let st = &self.settings;
        let local = self.local_data();
        st.subscribe_button || st.save_button || st.watch_later_button || (!local && (st.like_button || st.dislike_button))
    }

    /// Some of the playing video's info (views, date, subscribers) is switched on and available.
    pub(crate) fn info_wanted(&self) -> bool {
        let st = &self.settings;
        self.cfg.has_auth() && (st.show_views || st.show_date || st.show_subs)
    }

    /// Run `f` with the account on a background thread (loading it first if needed),
    /// then `done` on the UI thread.
    pub(crate) fn with_account<R: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl Fn(&Account) -> Result<R, String> + Send + 'static,
        done: impl FnOnce(&mut Self, Result<R, String>, &mut Context<Self>) + 'static,
    ) {
        let generation = self.data_generation.load(Ordering::Relaxed);
        let generation_shared = self.data_generation.clone();
        let (cfg, account) = (self.cfg.clone(), self.account.clone());
        let task = blocking::unblock(move || -> Result<Option<(Arc<Account>, Result<R, String>)>, String> {
            if generation_shared.load(Ordering::Relaxed) != generation {
                return Ok(None);
            }
            let cached = account.is_some();
            let mut account = match account {
                Some(a) => a,
                None => account::shared(&cfg)?,
            };
            // Cookies kept from an earlier start may have been rotated since, too.
            let cached = cached || account.from_kept;
            if generation_shared.load(Ordering::Relaxed) != generation {
                return Ok(None);
            }
            let mut res = f(&account);
            // A login kept for long enough stops being accepted (YouTube rotates its cookies):
            // try once more with the cookies as the browser has them now.
            if res.is_err() && cached && generation_shared.load(Ordering::Relaxed) == generation {
                // Shared with the lists, which would otherwise keep the cookies that were refused.
                if let Ok(fresh) = account::refresh(&cfg, &account) {
                    account = fresh;
                    if generation_shared.load(Ordering::Relaxed) != generation {
                        return Ok(None);
                    }
                    res = f(&account);
                }
            }
            Ok(Some((account, res)))
        });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            this.update(cx, |this, cx| {
                if this.data_generation.load(Ordering::Relaxed) != generation {
                    return;
                }
                let res = match res {
                    Ok(Some((account, res))) => {
                        account::remember(&account);
                        this.account = Some(account);
                        res
                    }
                    Ok(None) => return,
                    Err(e) => Err(e),
                };
                if let Err(e) = &res {
                    this.login_failed(e);
                }
                done(this, res, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The first-run screen is up: not dismissed yet, and no login configured.
    pub(crate) fn welcome_visible(&self) -> bool {
        !self.settings.welcome_seen && !self.cfg.has_auth()
    }

    /// Dismiss the first-run screen (Esc, or "Continue without account").
    pub(crate) fn finish_welcome(&mut self, cx: &mut Context<Self>) {
        self.settings.welcome_seen = true;
        self.settings.save();
        self.welcome_panel = WelcomePanel::Choices;
        self.data_import_attempt = self.data_import_attempt.wrapping_add(1);
        if !matches!(self.data_import, DataImportState::Idle) {
            self.data_import = DataImportState::Idle;
        }
        self.sync_embed();
        cx.notify();
    }

    /// The first-run screen's primary button: start Google's TV device sign-in in Settings.
    pub(crate) fn welcome_google(&mut self, cx: &mut Context<Self>) {
        self.finish_welcome(cx);
        self.select_tab(Tab::Settings, cx);
        self.start_device_login(cx);
    }

    pub(crate) fn device_login_active(&self) -> bool {
        self.device_login.starting || self.device_login.code.is_some() || self.device_login.error.is_some()
    }

    /// Start Google's TV device sign-in: ask for a code, open youtube.com/activate, poll until approved.
    pub(crate) fn start_device_login(&mut self, cx: &mut Context<Self>) {
        if self.cfg.cookies_file.is_some() || self.cfg.cookies_from_browser.is_some() {
            self.device_login = DeviceLogin {
                attempt: self.device_login.attempt + 1,
                error: Some("config.toml sets a login, which wins over this one: remove it there first.".into()),
                ..Default::default()
            };
            cx.notify();
            return;
        }
        self.device_login.attempt += 1;
        let attempt = self.device_login.attempt;
        self.device_login = DeviceLogin { attempt, starting: true, ..Default::default() };
        self.connect = Connect::Idle;
        cx.notify();
        cx.spawn(async move |this, cx| {
            use crate::backend::oauth;
            let dc = match blocking::unblock(oauth::start_login).await {
                Ok(dc) => dc,
                Err(e) => {
                    let _ = this.update(cx, |t, cx| {
                        if t.device_login.attempt == attempt {
                            t.device_login.starting = false;
                            t.device_login.error = Some(e);
                            cx.notify();
                        }
                    });
                    return;
                }
            };
            let started = this
                .update(cx, |t, cx| {
                    if t.device_login.attempt != attempt {
                        return false;
                    }
                    t.device_login.starting = false;
                    t.device_login.code = Some(dc.clone());
                    if let Err(e) = platform::desktop::open_url(&dc.sign_in_url()) {
                        t.device_login.error = Some(format!(
                            "Couldn't open the browser: {e}. Open {} and enter the code.",
                            oauth::DeviceCode::manual_url()
                        ));
                    }
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if !started {
                return;
            }
            use std::time::{Duration, Instant};
            let deadline = Instant::now() + Duration::from_secs(dc.expires_in);
            let mut interval = dc.interval.max(3);
            let mut errors = 0;
            loop {
                cx.background_executor().timer(Duration::from_secs(interval)).await;
                let waiting = this
                    .update(cx, |t, _| {
                        t.device_login.attempt == attempt
                            && t.device_login.code.as_ref().is_some_and(|c| c.device_code == dc.device_code)
                    })
                    .unwrap_or(false);
                if !waiting {
                    return;
                }
                if Instant::now() > deadline {
                    let _ = this.update(cx, |t, cx| {
                        if t.device_login.attempt == attempt {
                            t.device_login.code = None;
                            t.device_login.error = Some("The code expired. Try again.".into());
                            cx.notify();
                        }
                    });
                    return;
                }
                let d = dc.clone();
                match blocking::unblock(move || oauth::poll_login(&d)).await {
                    Ok(oauth::PollResult::Pending) => errors = 0,
                    Ok(oauth::PollResult::SlowDown) => interval += 2,
                    Ok(oauth::PollResult::Approved(grant)) => {
                        let _ = this.update(cx, |t, cx| {
                            if t.device_login.attempt != attempt {
                                return;
                            }
                            let _ = grant.activate();
                            Auth::Device.save();
                            t.device_login = DeviceLogin { attempt, ..Default::default() };
                            t.connect = Connect::Running(1);
                            t.reload_auth(cx);
                            t.run_probe(false, cx);
                            cx.notify();
                        });
                        return;
                    }
                    Err(e) => {
                        errors += 1;
                        if errors >= 3 || e.contains("expired") || e.contains("cancelled") || e.contains("failed") {
                            let _ = this.update(cx, |t, cx| {
                                if t.device_login.attempt == attempt {
                                    t.device_login.code = None;
                                    t.device_login.error = Some(e);
                                    cx.notify();
                                }
                            });
                            return;
                        }
                    }
                }
            }
        })
        .detach();
    }

    pub(crate) fn cancel_device_login(&mut self, cx: &mut Context<Self>) {
        self.device_login.attempt += 1;
        self.device_login = DeviceLogin { attempt: self.device_login.attempt, ..Default::default() };
        cx.notify();
    }

    /// Make another saved Google account the active one.
    pub(crate) fn switch_account(&mut self, index: usize, cx: &mut Context<Self>) {
        if crate::backend::oauth::switch_to(index).is_some() {
            Auth::Device.save();
            self.account = None;
            account::forget();
            self.forget_account_lists(cx);
            self.reload_auth(cx);
            // The switcher is in Settings, so `reload_auth`'s load_tab does nothing: load the
            // account's lists now instead of waiting for the next tab visit.
            if !self.local_data() {
                self.load_account_lists(cx);
            }
            if self.settings.recommendations {
                self.load_recs(cx);
            }
            self.connect = Connect::Running(1);
            self.run_probe(false, cx);
            cx.notify();
        } else {
            self.notice = Some("That account is no longer saved.".into());
            cx.notify();
        }
    }

    /// Start the subscriptions, feed, playlists and history loads for the active account.
    fn load_account_lists(&mut self, cx: &mut Context<Self>) {
        self.fetch_tab(cx, "subs", |s| &mut s.subs.groups, Some("subs".into()), |cfg, on| yt::subscriptions(cfg, on));
        if !matches!(self.feed, Load::Loading(_)) {
            self.fetch(cx, "feed", |s| &mut s.feed, Some("feed".into()), |cfg, on| yt::feed(cfg, on));
        }
        if self.subs_live {
            self.load_live(cx);
        }
        self.fetch_tab(cx, "playlists", |s| &mut s.playlists.groups, Some("playlists".into()), |cfg, on| yt::playlists(cfg, on));
        self.load_yt_history(cx);
    }

    /// Drop the previous account's cached subscriptions, playlists and history (memory,
    /// in-flight fetches and disk) so the new account loads its own lists.
    fn forget_account_lists(&mut self, cx: &mut Context<Self>) {
        for key in ["subs", "subs.videos", "subs.live", "subs.channel_playlists", "subs.channel_about", "feed", "history", "playlists", "playlists.videos", "recs", "watch-later"] {
            *self.generations.entry(key).or_insert(0) += 1;
        }
        for key in ["subs", "subs.live", "playlists", "history", "feed", "recs", "watch-later"] {
            store::clear_list(key);
        }
        self.feed = if self.local_data() { Load::Ready(Vec::new()) } else { Load::Idle };
        self.live = Load::Idle;
        self.live_at = None;
        self.yt_history = Load::Idle;
        self.yt_history_next = None;
        self.yt_history_asked = None;
        self.recs = Load::Idle;
        self.recs_next = None;
        self.recs_more.clear();
        self.recs_more_requested = false;
        self.rec_chips.clear();
        self.rec_chip = None;
        self.status = None;
        self.status_requested = None;
        self.status_failed = None;
        *self.generations.entry("status").or_default() += 1;
        self.comments_for = None;
        self.clear_comments_state();
        self.reset_workspace_tabs();
        if self.local_data() {
            self.load_local_subs(cx);
            self.refresh_local_playlists();
            return;
        }
        self.subs.groups = Load::Idle;
        self.subs.videos = Load::Idle;
        self.subs.open = None;
        self.playlists.groups = Load::Idle;
        self.playlists.videos = Load::Idle;
        self.playlists.open = None;
        self.watch_later = Load::Idle;
        self.playlist_owner = None;
        self.picker = None;
        self.closing_picker = None;
        self.picker_side = false;
        self.picker_video = None;
        self.focus_return = None;
        self.tab_overflow = false;
        self.tab_overflow_return = None;
        self.save_editable = None;
        self.menu_lists = None;
        self.video_menu = None;
        self.playlist_menu = None;
        self.channel_menu = None;
        self.confirm_unsub = None;
        self.confirm_delete_playlist = None;
        self.confirm_delete_download = None;
        self.confirm_clear_downloads = false;
        self.downloads_selected.clear();
        self.confirm_clear_watched = false;
    }

    /// Pick up the login from disk again (config.toml + auth.json) after it changed, and let
    /// lists that failed without one reload. mpv gets the new cookie options; a playing video
    /// restarts at its position, like after any player-setting change.
    pub(crate) fn reload_auth(&mut self, cx: &mut Context<Self>) {
        self.data_generation.fetch_add(1, Ordering::Relaxed);
        prefetch::login_changed();
        *self.generations.entry("open-link").or_default() += 1;
        self.last_chapters = None;
        self.cfg = Arc::new(Config::load());
        self.account = None;
        account::forget();
        clear_failed(&mut self.subs.groups);
        clear_failed(&mut self.feed);
        clear_failed(&mut self.live);
        self.live_at = None;
        clear_failed(&mut self.yt_history);
        clear_failed(&mut self.playlists.groups);
        clear_failed(&mut self.recs);
        clear_failed(&mut self.watch_later);
        self.rec_chips.clear();
        self.rec_chip = None;
        if !matches!(self.tab, Tab::Settings | Tab::Search) {
            self.load_tab(cx);
        }
        if self.welcome_visible() {
            // The login vanished from disk: the connect screen takes over. Stopped first
            // so apply_player_settings doesn't restart the video with the new options.
            self.player.stop();
            self.current = None;
            self.state = None;
        }
        self.apply_player_settings(cx);
        self.sync_embed();
    }

    /// Save the selected browser as the login and run the three-step check.
    pub(crate) fn start_connect(&mut self, cx: &mut Context<Self>) {
        if self.cfg.cookies_file.is_some() || self.cfg.cookies_from_browser.is_some() {
            self.import_msg = Some((false, "config.toml sets a login, which wins over this one: remove it there first.".into()));
            cx.notify();
            return;
        }
        // A device-code poll from before must not make that account active after this.
        let from_welcome = self.welcome_visible();
        self.device_login.attempt += 1;
        self.device_login = DeviceLogin { attempt: self.device_login.attempt, ..Default::default() };
        Auth::Browser(self.connect_browser.clone()).save();
        self.reload_auth(cx);
        if from_welcome {
            self.finish_welcome(cx);
            self.select_tab(Tab::Settings, cx);
        }
        self.connect = Connect::Running(1);
        self.run_probe(true, cx);
    }

    /// The check failed. A login that never worked (`rollback`: the first attempt) is dropped
    /// again, so the account tabs don't show up empty. Ignored after a log out meanwhile.
    pub(crate) fn fail_probe(&mut self, step: u8, error: String, rollback: bool, cx: &mut Context<Self>) {
        if !self.cfg.has_auth() {
            return;
        }
        self.connect = Connect::Failed { step, error: session_hint(error) };
        if rollback && self.cfg.cookies_file.is_none() && self.cfg.cookies_from_browser.is_none() {
            Auth::clear();
            self.reload_auth(cx);
        }
        cx.notify();
    }

    /// The check, step by step, off the UI thread: profile readable → session valid →
    /// feed reachable. Each step reports back with `cx.notify()`.
    pub(crate) fn run_probe(&mut self, rollback: bool, cx: &mut Context<Self>) {
        self.import_msg = None;
        let cfg = self.cfg.clone();
        cx.spawn(async move |this, cx| {
            let loaded = blocking::unblock({ let cfg = cfg.clone(); move || Account::load_fresh(&cfg) }).await;
            let account = match loaded {
                Ok(account) => account,
                Err(error) => {
                    this.update(cx, |this, cx| this.fail_probe(1, error, rollback, cx)).ok();
                    return;
                }
            };
            this.update(cx, |this, cx| {
                if !this.cfg.has_auth() {
                    return;
                }
                // The export may have persisted a keyring-qualified spec ("brave+gnomekeyring");
                // pick it up so lists and player restart with the credentials that work.
                if this.cfg.cookies_file.is_none() && this.cfg.cookies_from_browser.is_none()
                    && Auth::load() != this.cfg.auth
                {
                    this.reload_auth(cx);
                }
                this.connect = Connect::Running(2);
                cx.notify();
            })
            .ok();
            let loaded = { let account = account.clone(); blocking::unblock(move || { account.me() }).await };
            let me = match loaded {
                Ok(me) => me,
                Err(error) => {
                    this.update(cx, |this, cx| this.fail_probe(2, error, rollback, cx)).ok();
                    return;
                }
            };
            this.update(cx, |this, cx| {
                if !this.cfg.has_auth() {
                    return;
                }
                this.connect = Connect::Running(3);
                cx.notify();
            })
            .ok();
            // Read the config again — the export may have learned the keyring spec.
            let cfg = Arc::new(Config::load());
            let probe = { let cfg = cfg.clone(); blocking::unblock(move || { yt::auth_probe(&cfg) }).await };
            this.update(cx, |this, cx| {
                if !this.cfg.has_auth() {
                    return;
                }
                match probe {
                    Ok(()) => {
                        let account = Arc::new(account);
                        account::remember(&account);
                        this.account = Some(account);
                        this.connect = Connect::Done { me };
                        // Re-fetch the playing video's like/subscribe state under the new login.
                        this.status = None;
                        this.status_requested = None;
                        this.status_failed = None;
                        *this.generations.entry("status").or_default() += 1;
                        if rollback {
                            // First connect: like after a launch with a login, the latest
                            // YouTube history video waits in the player (not playing; set by
                            // after_load once the list is there), and the home feed loads.
                            // A video that isn't playing is only the logged-out placeholder: replace it.
                            // Neither is preloaded: mpv's `mark-watched` would add it to YouTube's
                            // history, though it was only shown.
                            if this.state.is_none() {
                                this.current = None;
                            }
                            this.preloaded = true;
                            if !this.local_data() {
                                this.load_yt_history(cx);
                            }
                            if this.settings.recommendations {
                                this.load_recs(cx);
                            }
                        }
                    }
                    Err(error) => {
                        this.fail_probe(3, error, rollback, cx);
                        return;
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Log out: forget the app-managed login; for a config.toml login, comment its two
    /// lines out instead (the rest of the file is untouched, uncomment to return).
    /// "Sign in again": drop the app's own copies of the login, so nothing stale is reused, and
    /// open YouTube's sign-in in the browser the login is read from. Signing in there and pressing
    /// "Try again" reads the new session. (The browser's own cookies are not the app's to clear.)
    pub(crate) fn sign_in_again(&mut self, cx: &mut Context<Self>) {
        account::forget();
        self.account = None;
        let url = "https://accounts.google.com/ServiceLogin?service=youtube&continue=https%3A%2F%2Fwww.youtube.com%2F";
        self.notice = Some(match platform::desktop::open_url_in(&self.cfg.auth.browser_executables(), url) {
            // Windows refuses to read a running browser's cookie database (yt-dlp can't copy it).
            Ok(()) if cfg!(windows) => "Sign in to YouTube in the browser that opened, then close the browser and press Try again.".to_string(),
            Ok(()) => "Sign in to YouTube in the browser that opened, then press Try again.".to_string(),
            Err(e) => format!("Couldn't open the browser: {e}"),
        });
        cx.notify();
    }

    pub(crate) fn logout(&mut self, cx: &mut Context<Self>) {
        let from_toml = self.cfg.cookies_file.is_some() || self.cfg.cookies_from_browser.is_some();
        let word = if from_toml {
            match store::disable_login_in_config() {
                Ok(true) => "Logged out — the login in config.toml was commented out, uncomment it to return.",
                Ok(false) => "Logged out.",
                Err(e) => {
                    self.import_msg = Some((false, e));
                    cx.notify();
                    return;
                }
            }
        } else {
            "Logged out."
        };
        // The session's video goes with the account: stop it and clear the pane before
        // reload_auth, so it can't restart the video with the new (empty) cookie options.
        // The local history on disk stays for the next login.
        self.player.stop();
        self.current = None;
        self.state = None;
        self.ended = None;
        self.lower = Lower::Description;
        self.comments_for = None;
        self.clear_comments_state();
        self.device_login.attempt += 1;
        self.device_login = DeviceLogin { attempt: self.device_login.attempt, ..Default::default() };
        Auth::clear();
        self.reload_auth(cx);
        // Account fetches still running must not land in the slots cleared below.
        for key in ["subs", "subs.live", "subs.channel_playlists", "subs.channel_about", "feed", "history", "playlists", "recs"] {
            *self.generations.entry(key).or_insert(0) += 1;
        }
        // Account lists are dropped from memory (the disk caches return with the next
        // login), and the connect screen comes back, now and on the next launch.
        self.subs.groups = Load::Idle;
        self.subs.videos = Load::Idle;
        self.playlists.groups = Load::Idle;
        self.playlists.videos = Load::Idle;
        self.yt_history = Load::Idle;
        self.recs = Load::Idle;
        self.recs_next = None;
        self.recs_more.clear();
        self.recs_more_requested = false;
        self.rec_chips.clear();
        self.rec_chip = None;
        self.feed = Load::Idle;
        self.live = Load::Idle;
        self.live_at = None;
        self.watch_later = Load::Idle;
        // No open channels behind the tabs that just disappeared.
        self.subs.open = None;
        self.playlists.open = None;
        self.reset_workspace_tabs();
        if self.local_data() {
            self.load_local_subs(cx);
            self.refresh_local_playlists();
        } else {
            // The logged-out home, so the left list is ready behind the connect screen.
            self.load_anon(cx);
        }
        let tabs = self.tab_list();
        if !tabs.contains(&self.tab) {
            self.tab = tabs[0];
        }
        self.settings.welcome_seen = false;
        self.settings.save();
        self.welcome_panel = WelcomePanel::Choices;
        self.data_import_attempt = self.data_import_attempt.wrapping_add(1);
        self.data_import = DataImportState::Idle;
        self.connect = Connect::Idle;
        self.import_msg = Some((true, word.to_string()));
        self.sync_embed();
        cx.notify();
    }

    /// Back to browser selection after a failed attempt (app-managed login only).
    pub(crate) fn choose_another_browser(&mut self, cx: &mut Context<Self>) {
        Auth::clear();
        self.reload_auth(cx);
        self.connect = Connect::Idle;
        cx.notify();
    }

    /// Validate a cookies.txt and keep a private 0600 copy of it as the login.
    pub(crate) fn import_cookies(&mut self, cx: &mut Context<Self>) {
        let from_welcome = self.welcome_visible();
        // Explorer's "Copy as path" includes quotes; a pasted path should just work.
        let given = self.import_path.trim().trim_matches('"');
        if given.is_empty() {
            return;
        }
        if self.cfg.cookies_file.is_some() || self.cfg.cookies_from_browser.is_some() {
            self.import_msg = Some((false, "config.toml sets a login, which wins over this one: remove it there first.".into()));
            cx.notify();
            return;
        }
        let path = match given.strip_prefix("~/") {
            Some(rest) => dirs::home_dir().unwrap_or_default().join(rest),
            None => PathBuf::from(given),
        };
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) => {
                self.import_msg = Some((false, format!("{}: {e}", path.display())));
                cx.notify();
                return;
            }
        };
        if let Err(e) = Account::from_cookies(&text) {
            self.import_msg = Some((false, format!("{e} — expected a Netscape cookies.txt from a browser logged in to YouTube")));
            cx.notify();
            return;
        }
        let dest = Auth::imported_cookies_path();
        let _ = std::fs::create_dir_all(store::config_dir());
        // Created 0600 from the start, so the session is never readable by others.
        let copy = platform::fs::private_file()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&dest)
            .and_then(|mut f| std::io::Write::write_all(&mut f, text.as_bytes()));
        if let Err(e) = copy {
            self.import_msg = Some((false, format!("{}: {e}", dest.display())));
            cx.notify();
            return;
        }
        Auth::CookiesFile(dest.clone()).save();
        self.reload_auth(cx);
        if from_welcome {
            self.finish_welcome(cx);
            self.select_tab(Tab::Settings, cx);
        }
        self.connect = Connect::Idle;
        self.import_path.clear();
        self.import_msg = Some((true, format!("YouTube cookies imported to {}", dest.display())));
        cx.notify();
    }

    /// Fetch a video's upload date once, when its row is first shown.
    pub(crate) fn ensure_posted(&mut self, id: String, cx: &mut Context<Self>) {
        if !self.cfg.has_auth() || self.posted.contains_key(&id) || !self.posted_asked.insert(id.clone()) {
            return;
        }
        let (cfg, account) = (self.cfg.clone(), self.account.clone());
        let vid = id.clone();
        let task = blocking::unblock(move || match account {
            Some(a) => a.published(&vid),
            None => account::with_shared(&cfg, |a| a.published(&vid)),
        });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            this.update(cx, |this, cx| {
                let Ok(date) = res else { return };
                this.posted.insert(id, date);
                let _ = store::save_data("posted", &this.posted);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Fetch whether the current video is liked and its channel subscribed.
    pub(crate) fn load_status(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.current.as_ref().map(|v| v.id.clone()) else { return };
        // Also for a video that came without its channel (a Short from YouTube's history): the
        // watch page names it.
        let no_channel = self.cfg.has_auth() && self.current.as_ref().is_some_and(|v| v.channel_url.is_none());
        if !(self.account_buttons() || self.info_wanted() || no_channel) || self.status_requested.as_ref() == Some(&id) {
            return;
        }
        let generation = {
            let entry = self.generations.entry("status").or_default();
            *entry += 1;
            *entry
        };
        self.status_requested = Some(id.clone());
        self.status_failed = None;
        let vid = id.clone();
        self.with_account(cx, move |a| a.status(&vid), move |this, res, _| {
            let active = this.current.as_ref().is_some_and(|v| v.id == id)
                && this.generations.get("status").copied() == Some(generation);
            if !active {
                return;
            }
            match res {
                Ok(st) => {
                    this.fill_channel(&id, &st);
                    this.status = Some((id, st));
                    this.status_failed = None;
                }
                Err(e) => {
                    this.status_failed = Some(id);
                    this.notice = Some(e);
                }
            }
        });
    }

    /// Fetch the playing video's like and dislike counts once (Return YouTube Dislike).
    pub(crate) fn load_votes(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.current.as_ref().map(|v| v.id.clone()) else { return };
        if !self.settings.show_votes || self.votes.as_ref().is_some_and(|(v, _)| *v == id) {
            return;
        }
        self.votes = Some((id.clone(), None));
        let task = {
            let id = id.clone();
            blocking::unblock(move || { yt::votes(&id) })
        };
        cx.spawn(async move |this, cx| {
            let res = task.await;
            this.update(cx, |this, cx| {
                // Quietly nothing on a failure: the counts are a nicety.
                if let (Ok(counts), Some((v, slot))) = (res, this.votes.as_mut()) {
                    if *v == id {
                        *slot = Some(counts);
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn current_status(&self) -> Option<&VideoStatus> {
        let (id, st) = self.status.as_ref()?;
        (self.current.as_ref()?.id == *id).then_some(st)
    }

    pub(crate) fn toggle_subscribe(&mut self, cx: &mut Context<Self>) {
        if self.local_data() {
            let st = self.current_status().cloned();
            let Some(mut group) = self.current_channel_group(st.as_ref()) else {
                self.notice = Some("Channel unknown".into());
                cx.notify();
                return;
            };
            if let Some(canonical) = self.canonical_channel_id(&group) {
                group.id = canonical;
            }
            let on = !self.local_subscribed(&group);
            let target = group.clone();
            self.update_local_subs(
                cx,
                move |groups| {
                    groups.retain(|g| !same_channel(g, &target));
                    if on {
                        groups.push(target);
                    }
                },
                move |this, (), cx| {
                    if let Some((_, s)) = &mut this.status {
                        s.subscribed = on;
                    }
                    this.notice = Some(if on { "Subscribed".into() } else { "Unsubscribed".into() });
                    cx.notify();
                },
            );
            return;
        }
        let Some(st) = self.current_status().cloned() else { return };
        let Some(channel) = st.channel_id.clone() else { return };
        let on = !st.subscribed;
        if let Some((_, s)) = &mut self.status {
            s.subscribed = on;
        }
        self.with_account(cx, move |a| a.subscribe(&channel, on), move |this, res, _| {
            this.notice = Some(match res {
                Ok(()) if on => "Subscribed".into(),
                Ok(()) => "Unsubscribed".into(),
                Err(e) => {
                    if let Some((_, s)) = &mut this.status {
                        s.subscribed = !on;
                    }
                    e
                }
            });
        });
    }

    pub(crate) fn toggle_like(&mut self, cx: &mut Context<Self>) {
        if self.local_data() {
            self.notice = Some("Likes are only on YouTube".into());
            cx.notify();
            return;
        }
        let Some(st) = self.current_status().cloned() else { return };
        let Some(id) = self.current.as_ref().map(|v| v.id.clone()) else { return };
        let on = !st.liked;
        if let Some((_, s)) = &mut self.status {
            s.liked = on;
            // YouTube keeps one rating: liking replaces a dislike.
            s.disliked &= !on;
        }
        self.with_account(cx, move |a| a.like(&id, on), move |this, res, _| match res {
            Ok(()) => this.notice = Some(if on { "Liked".into() } else { "Like removed".into() }),
            Err(e) => {
                if let Some((_, s)) = &mut this.status {
                    s.liked = !on;
                }
                this.notice = Some(e);
            }
        });
    }

    pub(crate) fn toggle_dislike(&mut self, cx: &mut Context<Self>) {
        if self.local_data() {
            self.notice = Some("Likes are only on YouTube".into());
            cx.notify();
            return;
        }
        let Some(st) = self.current_status().cloned() else { return };
        let Some(id) = self.current.as_ref().map(|v| v.id.clone()) else { return };
        let on = !st.disliked;
        if let Some((_, s)) = &mut self.status {
            s.disliked = on;
            s.liked &= !on;
        }
        self.with_account(cx, move |a| a.dislike(&id, on), move |this, res, _| match res {
            Ok(()) => this.notice = Some(if on { "Disliked".into() } else { "Dislike removed".into() }),
            Err(e) => {
                if let Some((_, s)) = &mut this.status {
                    s.disliked = !on;
                }
                this.notice = Some(e);
            }
        });
    }

    pub(crate) fn save_to(&mut self, playlist: Group, window: &mut Window, cx: &mut Context<Self>) {
        let Some(video) = self.picker_video.take().or_else(|| self.current.clone()) else { return };
        self.close_picker(window, cx);
        self.save_video_to(video, playlist, cx);
    }

    /// Add any video to a playlist (Watch later too, which also updates its tab's list).
    pub(crate) fn save_video_to(&mut self, video: Video, playlist: Group, cx: &mut Context<Self>) {
        if playlist.id == "WL" {
            self.add_to_watch_later(video, cx);
            return;
        }
        if self.local_data() {
            let id = playlist.id.clone();
            let title = playlist.title.clone();
            if self.local_playlists.get(&id).is_none() {
                self.notice = Some(format!("{title} is not a local playlist"));
                cx.notify();
                return;
            }
            if self.local_playlists.get(&id).is_some_and(|p| p.videos.iter().any(|v| v.id == video.id)) {
                self.notice = Some(format!("Already in {title}"));
                cx.notify();
                return;
            }
            self.update_local_playlists(
                cx,
                move |lists| {
                    lists.add(&id, &video);
                },
                move |this, (), cx| {
                    this.notice = Some(format!("Saved to {title}"));
                    cx.notify();
                },
            );
            return;
        }
        let id = video.id;
        self.notice = Some(format!("Saving to {}…", playlist.title));
        let pid = playlist.id.clone();
        self.with_account(cx, move |a| a.save_to_playlist(&pid, &id), move |this, res, _| {
            this.notice = Some(match res {
                Ok(()) => format!("Saved to {}", playlist.title),
                Err(e) => e,
            });
        });
    }

    /// Remove `video` from `playlist` on YouTube (Liked videos: unlike it), then from the open list.
    pub(crate) fn remove_from_playlist(&mut self, playlist: Group, video: Video, cx: &mut Context<Self>) {
        if self.local_data() {
            let id = playlist.id.clone();
            let title = playlist.title.clone();
            let vid = video.id.clone();
            if !self.local_playlists.get(&id).is_some_and(|p| p.videos.iter().any(|v| v.id == vid)) {
                self.notice = Some(format!("Not in {title}"));
                cx.notify();
                return;
            }
            self.update_local_playlists(
                cx,
                move |lists| {
                    lists.remove(&id, &vid);
                },
                move |this, (), cx| {
                    this.notice = Some(format!("Removed from {title}"));
                    cx.notify();
                },
            );
            return;
        }
        self.notice = Some(format!("Removing from {}…", playlist.title));
        let (pid, vid) = (playlist.id.clone(), video.id.clone());
        self.with_account(
            cx,
            move |a| if pid == "LL" { a.like(&vid, false) } else { a.remove_from_playlist(&pid, &vid) },
            move |this, res, _| {
                this.notice = Some(match res {
                    Ok(()) => {
                        if playlist.id == "WL" {
                            if let Load::Ready(v) | Load::Loading(v) = &mut this.watch_later {
                                v.retain(|x| x.id != video.id);
                                store::save_list("watch-later", v);
                            }
                        }
                        if let Load::Ready(v) | Load::Loading(v) = &mut this.playlists.videos {
                            v.retain(|x| x.id != video.id);
                            if this.playlists.open.as_ref().is_some_and(|g| g.id == playlist.id) {
                                store::save_list(&format!("group-{}", playlist.id), v);
                            }
                        }
                        format!("Removed from {}", playlist.title)
                    }
                    Err(e) => e,
                });
            },
        );
    }

    /// Copy the current video's link (Share button, C, or yy in Vim mode).
    pub(crate) fn copy_link(&mut self, cx: &mut Context<Self>) {
        let Some(video) = self.current.clone() else { return };
        self.copy_video_link(&video, cx);
    }

    pub(crate) fn copy_video_link(&mut self, video: &Video, cx: &mut Context<Self>) {
        let link = video_link_at(&video.id, 0);
        cx.write_to_clipboard(ClipboardItem::new_string(link.clone()));
        self.notice = Some(format!("Link copied: {link}"));
        cx.notify();
    }

    /// Drop `id` from the history list here, remembering the exact entries and positions so
    /// Undo can put them back. YouTube's own history can't be changed from the app, so an entry
    /// that came from it may return on refresh.
    pub(crate) fn forget_video(&mut self, id: &str, cx: &mut Context<Self>) {
        let local_pos = self.history.items.iter().position(|w| w.video.id == id);
        let local = local_pos.map(|pos| {
            let watched = self.history.items.remove(pos);
            (pos, watched)
        });
        if local.is_some() {
            self.history.save();
        }
        let mut remote = None;
        if !self.local_data() && self.cfg.has_auth() {
            let remote_pos = self.yt_history.items().iter().position(|v| v.id == id);
            if let Some(pos) = remote_pos {
                if let Load::Ready(v) | Load::Loading(v) = &mut self.yt_history {
                    let video = v.remove(pos);
                    store::save_list("history", self.yt_history.items());
                    remote = Some((pos, video));
                }
            }
        }
        if local.is_none() && remote.is_none() {
            self.notice = Some("Not in history".into());
            cx.notify();
            return;
        }
        let message = if remote.is_some() {
            "Removed here. Local progress stays only if undone; YouTube may bring it back on refresh."
        } else {
            "Removed from history. Local progress stays only if undone."
        };
        self.history_undo = Some(HistoryUndo {
            id: id.to_string(),
            message: message.into(),
            local,
            remote,
            at: Instant::now(),
        });
        self.notice = None;
        self.notice_seen = None;
        cx.notify();
    }

    /// Put the last removed History entry back at its exact position, including local progress.
    pub(crate) fn undo_history_removal(&mut self, cx: &mut Context<Self>) {
        let Some(u) = self.history_undo.take() else { return };
        if let Some((pos, watched)) = u.local {
            if !self.history.items.iter().any(|w| w.video.id == u.id) {
                let pos = pos.min(self.history.items.len());
                self.history.items.insert(pos, watched);
                self.history.save();
            }
        }
        if let Some((pos, video)) = u.remote {
            if let Load::Ready(v) | Load::Loading(v) = &mut self.yt_history {
                if !v.iter().any(|x| x.id == u.id) {
                    let pos = pos.min(v.len());
                    v.insert(pos, video);
                    store::save_list("history", self.yt_history.items());
                }
            }
        }
        self.notice = Some("Restored to history".into());
        self.notice_seen = None;
        cx.notify();
    }

    /// Add the playing video to Watch later (the button and the `w` key).
    pub(crate) fn watch_later(&mut self, cx: &mut Context<Self>) {
        if let Some(v) = self.current.clone() {
            self.add_to_watch_later(v, cx);
        }
    }

    /// Add any video to Watch later (the row buttons, the player button and the key), and to the
    /// Watch later tab's list if that is loaded.
    pub(crate) fn add_to_watch_later(&mut self, video: Video, cx: &mut Context<Self>) {
        if self.local_data() {
            if self.local_playlists.watch_later().iter().any(|v| v.id == video.id) {
                self.notice = Some("Already in Watch later".into());
                cx.notify();
                return;
            }
            self.update_local_playlists(
                cx,
                move |lists| {
                    lists.add("WL", &video);
                },
                |this, (), cx| {
                    this.notice = Some("Added to Watch later".into());
                    cx.notify();
                },
            );
            return;
        }
        self.notice = Some("Adding to Watch later…".into());
        let vid = video.id.clone();
        self.with_account(cx, move |a| a.save_to_playlist("WL", &vid), move |this, res, _| {
            this.notice = Some(match res {
                Ok(()) => {
                    if let Load::Ready(v) | Load::Loading(v) = &mut this.watch_later {
                        if !v.iter().any(|x| x.id == video.id) {
                            v.insert(0, video.clone());
                        }
                        store::save_list("watch-later", v);
                    }
                    "Added to Watch later".to_string()
                }
                Err(e) => e,
            });
        });
    }

    /// Watch later as a group, for the remove button on its rows.
    pub(crate) fn watch_later_group() -> Group {
        Group { id: "WL".into(), title: "Watch later".into(), url: ":ytwatchlater".into(), thumb: None, subscribers: None, privacy: None }
    }

    pub(crate) fn open_in_browser(&mut self, cx: &mut Context<Self>) {
        if let Some(video) = self.current.clone() {
            self.open_video_in_browser(&video, cx);
        }
    }

    /// Open `video`'s page in the default browser.
    pub(crate) fn open_video_in_browser(&mut self, video: &Video, cx: &mut Context<Self>) {
        self.open_url(&video.url(), cx);
    }

    /// Open a web link in the default browser. Channel links are untrusted, so only http(s)
    /// reaches the OS opener.
    pub(crate) fn open_url(&mut self, url: &str, cx: &mut Context<Self>) {
        let Some(url) = web_url(url) else {
            self.notice = Some("Can't open this link: only http and https links are allowed.".into());
            cx.notify();
            return;
        };
        if let Err(e) = platform::desktop::open_url(url.as_str()) {
            self.notice = Some(format!("Cannot open the browser: {e}"));
        }
        cx.notify();
    }

    /// Copy a link that opens at the current playback position (the resume position when not playing).
    pub(crate) fn copy_link_at_time(&mut self, cx: &mut Context<Self>) {
        if let Some(video) = self.current.clone() {
            self.copy_video_link_at_time(&video, cx);
        }
    }

    /// Copy a link to `video` at its live position when playing, otherwise its saved resume position.
    pub(crate) fn copy_video_link_at_time(&mut self, video: &Video, cx: &mut Context<Self>) {
        let id = video.id.as_str();
        let playing = self.current.as_ref().is_some_and(|c| c.id == id);
        let secs = if playing {
            self.state.as_ref().map_or_else(|| self.history.position(id), |s| s.position) as u64
        } else {
            self.history.position(id) as u64
        };
        let link = video_link_at(id, secs);
        cx.write_to_clipboard(ClipboardItem::new_string(link.clone()));
        self.notice = Some(format!("Link copied at {}: {link}", fmt_duration(secs as f64)));
        cx.notify();
    }
}

/// YouTube share URL for a video, starting at `secs` when non-zero.
pub(crate) fn video_link_at(id: &str, secs: u64) -> String {
    if secs > 0 { format!("https://youtu.be/{id}?t={secs}") } else { format!("https://youtu.be/{id}") }
}

fn web_url(url: &str) -> Option<url::Url> {
    let url = url::Url::parse(url).ok()?;
    matches!(url.scheme(), "http" | "https").then_some(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(id: &str, title: &str) -> Group {
        Group { id: id.into(), title: title.into(), url: String::new(), thumb: None, subscribers: None, privacy: None }
    }

    #[test]
    fn video_links_include_time_only_when_needed() {
        assert_eq!(video_link_at("abc", 0), "https://youtu.be/abc");
        assert_eq!(video_link_at("abc", 65), "https://youtu.be/abc?t=65");
    }

    #[test]
    fn browser_links_require_http_or_https() {
        assert!(web_url("https://example.com/path").is_some());
        assert!(web_url("http://example.com/").is_some());
        assert!(web_url("file:///etc/passwd").is_none());
        assert!(web_url("javascript:alert(1)").is_none());
        assert!(web_url("custom-app://open").is_none());
    }

    #[test]
    fn save_targets_include_local_playlists() {
        let groups = vec![group("WL", "Watch later"), group("local-1", "Music"), group("LL", "Liked videos")];
        let editable = Some(Some(groups.iter().filter(|g| g.id != "LL").map(|g| g.id.clone()).collect()));
        let ids: Vec<String> = filter_save_targets(&groups, "", &editable).into_iter().map(|g| g.id).collect();
        assert_eq!(ids, ["WL", "local-1"]);
    }
}
