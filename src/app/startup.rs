use super::*;

pub(crate) const STARTUP_BROWSER: u32 = 1 << 6;

/// Stores read off the UI thread at startup. None of these are needed for the first paint or
/// for early input; applying them is guarded so a late read cannot overwrite an early action.
pub(crate) struct StartupLoaded {
    pub(crate) history: History,
    pub(crate) nav: Vec<Video>,
    pub(crate) restore: Option<Video>,
    pub(crate) local_playlists: store::LocalPlaylists,
    pub(crate) local_subs: Vec<Group>,
    pub(crate) deduped_local_subs: bool,
    pub(crate) posted: HashMap<String, String>,
    pub(crate) up_next: Vec<Video>,
    pub(crate) jump_recent: Vec<JumpUse>,
    pub(crate) recent_searches: Vec<String>,
    pub(crate) groups: Vec<ChannelGroup>,
    pub(crate) flags: ChannelFlags,
    pub(crate) seen: Seen,
    pub(crate) connect_browser: String,
    pub(crate) subs_cache: Option<Vec<Group>>,
    pub(crate) playlists_cache: Option<Vec<Group>>,
    pub(crate) yt_history_cache: Option<Vec<Video>>,
    pub(crate) anon_cache: Option<Vec<Video>>,
}

impl StartupLoaded {
    pub(crate) fn load(settings: &Settings, has_auth: bool) -> Self {
        let history = History::load();
        let nav: Vec<Video> = history.items.iter().take(50).rev().map(|w| w.video.clone()).collect();
        #[cfg(debug_assertions)]
        let fixture_restore = std::env::var_os("GPUTUBE_VIDEO_FIXTURE").is_some();
        #[cfg(not(debug_assertions))]
        let fixture_restore = false;
        let restore = (has_auth || fixture_restore)
            .then(|| history.last())
            .flatten()
            .map(|w| w.video.clone());
        let local_playlists = store::LocalPlaylists::load();
        let mut local_subs = store::local_subscriptions();
        let deduped_local_subs = dedupe_subscriptions(&mut local_subs);
        let connect_browser = Auth::default_browser()
            .filter(|s| Auth::installed(s))
            .or_else(|| BROWSERS.iter().map(|(_, spec, _)| *spec).find(|spec| Auth::installed(spec)))
            .unwrap_or(BROWSERS[0].1)
            .to_string();
        let subs_cache = has_auth.then(|| store::load_list::<Group>("subs")).flatten();
        let playlists_cache = has_auth.then(|| store::load_list::<Group>("playlists")).flatten();
        let yt_history_cache = (has_auth && settings.history).then(|| store::load_list::<Video>("history")).flatten();
        let anon_cache = (!has_auth && !settings.local_only).then(|| store::load_list::<Video>("anon")).flatten();
        Self {
            history,
            nav,
            restore,
            local_playlists,
            local_subs,
            deduped_local_subs,
            posted: store::load_data("posted").unwrap_or_default(),
            up_next: store::load_data("up_next").unwrap_or_default(),
            jump_recent: store::load_data("quick_jump_recent").unwrap_or_default(),
            recent_searches: store::load_data("searches").unwrap_or_default(),
            groups: store::load_data("groups").unwrap_or_default(),
            flags: store::load_data("channel_flags").unwrap_or_default(),
            seen: Seen::load(),
            connect_browser,
            subs_cache,
            playlists_cache,
            yt_history_cache,
            anon_cache,
        }
    }
}

impl GpuTube {
    pub(crate) fn spawn_startup_load(&mut self, cx: &mut Context<Self>) {
        let settings = self.settings.clone();
        let has_auth = self.cfg.has_auth();
        let generation = self.data_generation.load(std::sync::atomic::Ordering::Relaxed);
        let startup = blocking::unblock(move || StartupLoaded::load(&settings, has_auth));
        cx.spawn(async move |this, cx| {
            let data = startup.await;
            this.update(cx, |this, cx| this.finish_startup_load(data, generation, cx)).ok();
        })
        .detach();
    }

    /// Note an early action that a late startup read must not overwrite.
    pub(crate) fn note_startup_action(&mut self) {
        self.startup_epoch = self.startup_epoch.wrapping_add(1);
    }

    pub(crate) fn touch_startup_store(&mut self, store: u32) {
        self.startup_touched |= store;
    }

    fn startup_store_untouched(&self, store: u32) -> bool {
        self.startup_touched & store == 0
    }

    /// Publish the stores read off the UI thread. Fields already changed before the read
    /// arrived stay as the user left them; read-only lists only fill empty slots.
    pub(crate) fn finish_startup_load(&mut self, data: StartupLoaded, data_generation: u64, cx: &mut Context<Self>) {
        if self.data_generation.load(std::sync::atomic::Ordering::Relaxed) != data_generation {
            // The account or Local only mode changed while the stores were loading: discard the
            // snapshot and read the new mode's stores instead of publishing stale state.
            self.spawn_startup_load(cx);
            cx.notify();
            return;
        }
        if self.history.items.is_empty() {
            self.history = data.history;
        } else {
            let have: std::collections::HashSet<String> = self.history.items.iter().map(|w| w.video.id.clone()).collect();
            for item in data.history.items {
                if !have.contains(&item.video.id) {
                    self.history.items.push(item);
                }
            }
            self.history.items.truncate(1000);
        }
        self.startup_history_loaded = true;
        if self.startup_epoch == 0 && self.nav.is_empty() {
            self.nav_pos = data.nav.len().checked_sub(1);
            self.nav = data.nav;
        }
        if self.startup_epoch == 0
            && !self.startup_tab_switched
            && self.current.is_none()
            && self.data_generation.load(std::sync::atomic::Ordering::Relaxed) == data_generation
        {
            self.current = data.restore;
        }
        if self.local_playlists_version == 0 {
            self.local_playlists = data.local_playlists;
            self.local_playlists.ensure_watch_later();
        }
        if self.local_subs_version == 0 {
            self.local_subs = data.local_subs;
        }
        self.startup_local_loaded = true;
        self.startup_stores_loaded = true;
        if self.up_next_version == 0 {
            self.up_next = data.up_next;
        }
        if self.flags_version == 0 {
            self.flags = data.flags;
        }
        if self.local_data() {
            self.load_local_subs(cx);
            self.refresh_local_playlists();
        }
        for (id, date) in data.posted {
            self.posted.entry(id).or_insert(date);
        }
        // Early searches/quick-jump uses/groups stay first; saved entries fill in behind them.
        for entry in data.jump_recent {
            if !self.jump_recent.iter().any(|have| have.key == entry.key) {
                self.jump_recent.push(entry);
            }
        }
        self.jump_recent.truncate(60);
        for search in data.recent_searches {
            if !self.recent_searches.contains(&search) {
                self.recent_searches.push(search);
            }
        }
        self.recent_searches.truncate(10);
        for group in data.groups {
            if !self.groups.iter().any(|have| have.name == group.name) {
                self.groups.push(group);
            }
        }
        self.seen.ids.extend(data.seen.ids);
        self.seen.baseline |= data.seen.baseline;
        if self.startup_store_untouched(STARTUP_BROWSER) {
            self.connect_browser = data.connect_browser;
        }
        if let Some(items) = data.subs_cache.filter(|_| matches!(self.subs.groups, Load::Idle | Load::Failed(_))) {
            self.subs.groups = Load::Ready(items);
        }
        if let Some(items) = data.playlists_cache.filter(|_| matches!(self.playlists.groups, Load::Idle | Load::Failed(_))) {
            self.playlists.groups = Load::Ready(items);
        }
        if let Some(items) = data.yt_history_cache.filter(|_| self.yt_history.items().is_empty()) {
            self.yt_history = Load::Ready(items);
        }
        if let Some(items) = data.anon_cache.filter(|_| self.anon.items().is_empty()) {
            self.anon = Load::Ready(items);
        }
        if data.deduped_local_subs && self.local_subs_version == 0 {
            let rx = store::save_data_queued("local_subscriptions", self.local_subs.clone());
            blocking::unblock(move || {
                let _ = rx.recv();
            })
            .detach();
        }
        self.start_startup_content(cx);
        cx.notify();
    }

    fn start_startup_content(&mut self, cx: &mut Context<Self>) {
        if self.startup_content_started {
            return;
        }
        self.startup_content_started = true;
        blocking::unblock(crate::backend::stream::warm).detach();
        self.load_tab(cx);
        if self.settings.subscriptions && self.cfg.has_auth() && !self.local_data() && !matches!(self.feed, Load::Loading(_)) {
            self.fetch(cx, "feed", |s| &mut s.feed, Some("feed".into()), |cfg, on| yt::feed(cfg, on));
        }
        if self.settings.recommendations && self.tab != Tab::Recommended {
            self.load_recs(cx);
        }
        if self.current.is_none() && self.settings.history && self.cfg.has_auth() && !self.local_data() && self.yt_history_asked.is_none() {
            // No local history yet: fall back to YouTube's own history for "last watched".
            self.load_yt_history(cx);
        }
    }

    /// Whether the first list on screen is populated enough to be usable.
    pub(crate) fn startup_list_ready(&self) -> bool {
        match self.tab {
            Tab::Recommended => {
                if self.settings.recommendations && !self.settings.custom_recs && !self.cfg.has_auth() && self.recs.items().is_empty() {
                    matches!(self.anon, Load::Ready(_))
                } else {
                    matches!(self.recs, Load::Ready(_))
                }
            }
            Tab::WatchLater => matches!(self.watch_later, Load::Ready(_)),
            Tab::UpNext => self.startup_content_started,
            Tab::History if self.history_local() => self.startup_history_loaded,
            Tab::History => matches!(self.yt_history, Load::Ready(_)),
            Tab::Subscriptions => {
                let b = self.browser_ref(Tab::Subscriptions);
                if b.open.is_some() {
                    !b.open_view_loading()
                } else if !self.cfg.has_auth() && !self.local_data() {
                    matches!(self.anon, Load::Ready(_))
                } else if self.local_data() {
                    self.startup_local_loaded && matches!(b.groups, Load::Ready(_))
                } else {
                    matches!(b.groups, Load::Ready(_))
                        || (self.settings.subscriptions && matches!(self.feed, Load::Ready(_)))
                        || (self.settings.recommendations && matches!(self.recs, Load::Ready(_)))
                }
            }
            Tab::Playlists => {
                let b = self.browser_ref(Tab::Playlists);
                if b.open.is_some() {
                    !b.open_view_loading()
                } else if self.local_data() {
                    self.startup_local_loaded && matches!(b.groups, Load::Ready(_))
                } else {
                    matches!(b.groups, Load::Ready(_))
                }
            }
            Tab::Search => matches!(self.search, Load::Ready(_)),
            Tab::Downloads => self.startup_content_started && !self.library_loading,
            _ => false,
        }
    }
}
