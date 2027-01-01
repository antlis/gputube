use super::*;

enum Listing<T, R> {
    Row(T),
    Finished(Result<R, String>),
}

pub(crate) enum Refresh<T> {
    Replace,
    Append,
    Preview(fn(&mut Vec<T>, &[T])),
}

// Update cached rows in place so the user's selection stays stable during the scan.
// Only the confirmed results are kept and persisted when the scan finishes.
fn preview_live(rows: &mut Vec<Video>, batch: &[Video]) {
    for video in batch {
        if let Some(old) = rows.iter_mut().find(|old| old.id == video.id) {
            old.clone_from(video);
        } else {
            rows.push(video.clone());
        }
    }
}

fn is_channel_page(path: &str) -> bool {
    match path.strip_prefix("channel/") {
        Some(id) => id.starts_with("UC") && !id.contains('/'),
        None if path.starts_with('@') => !path[1..].is_empty() && !path[1..].contains('/'),
        None => ["c/", "user/"].iter().any(|prefix| path.strip_prefix(prefix).is_some_and(|name| !name.is_empty() && !name.contains('/'))),
    }
}

/// The channel page without its tab suffix; a channel named "streams" under `/c/` stays intact.
fn channel_base(url: &str) -> &str {
    let url = url.trim_end_matches('/');
    for suffix in ["/videos", "/shorts", "/streams", "/playlists", "/about"] {
        if let Some(base) = url.strip_suffix(suffix)
            && base.strip_prefix("https://www.youtube.com/").is_some_and(is_channel_page)
        {
            return base;
        }
    }
    url
}

/// A channel page's tab link, replacing any tab suffix already on `url`.
pub(crate) fn channel_url(url: &str, tab: &str) -> String {
    format!("{}/{}", channel_base(url), tab.trim_start_matches('/'))
}

/// A channel page's base link without its tab suffix.
pub(crate) fn channel_base_url(url: &str) -> String {
    channel_base(url).to_string()
}

const CHANNEL_INFO_KEYS: [&str; 2] = ["subs.channel_playlists", "subs.channel_about"];

fn invalidate_fetches(generations: &mut HashMap<&'static str, u64>, keys: &[&'static str]) {
    for key in keys {
        *generations.entry(key).or_insert(0) += 1;
    }
}

fn live_channels(subs: &[Group], feed: &[Video], previous: &[Video], group: Option<&ChannelGroup>, muted: &HashSet<String>) -> Vec<String> {
    let likely: HashSet<_> = feed.iter().chain(previous).filter(|v| v.live).filter_map(channel_of).collect();
    let members = group.map(|g| g.channels.iter().collect::<HashSet<_>>());
    let mut seen = HashSet::new();
    let mut channels: Vec<_> = subs.iter()
        .filter(|g| g.id != FEED_ID)
        .map(|g| if g.id.starts_with("UC") { &g.id } else { &g.url })
        .filter(|id| seen.insert(*id))
        .collect();
    // Hints only affect order. A channel omitted from the feed can still be live.
    channels.sort_by_key(|id| {
        let hidden = muted.contains(*id) || members.as_ref().is_some_and(|m| !m.contains(*id));
        (hidden, !likely.contains(id.as_str()))
    });
    channels.into_iter().cloned().collect()
}

impl GpuTube {
    /// Stream a yt-dlp listing into `slot` in the background. New entries appear as they arrive,
    /// unless the slot already shows a list (cached or a refresh), which stays until the new one
    /// is complete. With `cache` (a file name), the finished list is saved and shown instantly
    /// next time. `key` identifies the slot: a newer fetch for the same key supersedes this one.
    pub(crate) fn fetch<T: Clone + Send + Serialize + DeserializeOwned + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        key: &'static str,
        slot: fn(&mut Self) -> &mut Load<T>,
        cache: Option<String>,
        f: impl FnOnce(&Config, &mut dyn FnMut(T)) -> Result<(), String> + Send + 'static,
    ) {
        self.fetch_done_impl(cx, None, key, slot, cache, Refresh::Replace, f, |_, _| {});
    }

    /// Like `fetch`, but the result belongs to the browser page of the active workspace tab.
    /// Switching tabs discards the in-flight request instead of writing into another page.
    pub(crate) fn fetch_tab<T: Clone + Send + Serialize + DeserializeOwned + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        key: &'static str,
        slot: fn(&mut Self) -> &mut Load<T>,
        cache: Option<String>,
        f: impl FnOnce(&Config, &mut dyn FnMut(T)) -> Result<(), String> + Send + 'static,
    ) {
        let tab = self.active_workspace_tab_id();
        self.fetch_done_impl(cx, Some(tab), key, slot, cache, Refresh::Replace, f, |_, _| {});
    }

    /// `fetch`, for a fetch that also returns something: `append` adds its items to the list on
    /// screen instead of replacing it, and `done` gets what `f` returned (only when it succeeded).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn fetch_done<T, R>(
        &mut self,
        cx: &mut Context<Self>,
        key: &'static str,
        slot: fn(&mut Self) -> &mut Load<T>,
        cache: Option<String>,
        refresh: Refresh<T>,
        f: impl FnOnce(&Config, &mut dyn FnMut(T)) -> Result<R, String> + Send + 'static,
        done: impl FnMut(&mut Self, R) + 'static,
    ) where
        T: Clone + Send + Serialize + DeserializeOwned + 'static,
        R: Send + 'static,
    {
        self.fetch_done_impl(cx, None, key, slot, cache, refresh, f, done);
    }

    #[allow(clippy::too_many_arguments)]
    fn fetch_done_impl<T, R>(
        &mut self,
        cx: &mut Context<Self>,
        tab: Option<u64>,
        key: &'static str,
        slot: fn(&mut Self) -> &mut Load<T>,
        cache: Option<String>,
        refresh: Refresh<T>,
        f: impl FnOnce(&Config, &mut dyn FnMut(T)) -> Result<R, String> + Send + 'static,
        mut done: impl FnMut(&mut Self, R) + 'static,
    ) where
        T: Clone + Send + Serialize + DeserializeOwned + 'static,
        R: Send + 'static,
    {
        let append = matches!(refresh, Refresh::Append);
        let generation = self.generations.get(key).map_or(0, |g| g + 1);
        self.generations.insert(key, generation);
        if let (Some(name), Load::Idle) = (&cache, slot(self)) {
            // The list caches belong to the account; a logged-out session shows the
            // connect hint instead of last time's lists. The anonymous home ("anon")
            // has no account behind it and is kept across sessions.
            if self.cfg.has_auth() || name == "anon" {
                if let Some(items) = store::load_list(name) {
                    *slot(self) = Load::Ready(items);
                    self.after_load(key, cx);
                }
            }
        }
        let keep_old = !slot(self).items().is_empty();
        let old = match std::mem::replace(slot(self), Load::Idle) {
            Load::Ready(v) | Load::Loading(v) if keep_old => v,
            _ => Vec::new(),
        };
        *slot(self) = Load::Loading(old);

        let cfg = self.cfg.clone();
        let (tx, rx) = async_channel::unbounded();
        blocking::unblock(move || {
            let result = f(&cfg, &mut |item| { let _ = tx.try_send(Listing::Row(item)); });
            let _ = tx.try_send(Listing::Finished(result));
        }).detach();
        cx.spawn(async move |this, cx| {
            let mut fresh = Vec::new();
            // The first result wakes GPUI immediately. Coalesce bursts after that
            // without waking the UI at all while a network request is outstanding.
            let mut next_batch = Instant::now();
            while let Ok(first) = rx.recv().await {
                let delay = next_batch.saturating_duration_since(Instant::now());
                if !delay.is_zero() && matches!(first, Listing::Row(_)) {
                    cx.background_executor().timer(delay).await;
                }
                let mut new = Vec::new();
                let mut finished = None;
                for message in std::iter::once(first).chain(std::iter::from_fn(|| rx.try_recv().ok())) {
                    match message {
                        Listing::Row(item) => new.push(item),
                        Listing::Finished(result) => finished = Some(result),
                    }
                }
                next_batch = Instant::now() + Duration::from_millis(75);
                let is_finished = finished.is_some();
                let current = this.update(cx, |this, cx| {
                    if tab.is_some_and(|id| this.active_workspace_tab_id() != id) {
                        return false;
                    }
                    if this.generations.get(key) != Some(&generation) {
                        return false;
                    }
                    if keep_old {
                        if !new.is_empty() && !is_finished {
                            if let (Refresh::Preview(merge), Load::Loading(rows)) = (&refresh, slot(this)) {
                                merge(rows, &new);
                                cx.notify();
                            }
                        }
                        fresh.extend(new);
                    } else if let Load::Loading(v) = slot(this) {
                        if !new.is_empty() {
                            v.extend(new);
                            cx.notify();
                        }
                    }
                    if let Some(res) = finished {
                        let items = match std::mem::replace(slot(this), Load::Idle) {
                            // A refused later page keeps the list that was there.
                            Load::Loading(old) if append && res.is_err() => old,
                            Load::Loading(v) if !keep_old => v,
                            // A failed refresh keeps showing the previous list.
                            Load::Loading(old) if fresh.is_empty() && res.is_err() => old,
                            Load::Loading(mut old) if append => {
                                old.extend(std::mem::take(&mut fresh));
                                old
                            }
                            _ => std::mem::take(&mut fresh),
                        };
                        let ok = res.is_ok();
                        let failure = res.as_ref().err().filter(|_| items.is_empty()).cloned();
                        match res {
                            Err(e) if items.is_empty() => *slot(this) = Load::Failed(e),
                            Err(_) => *slot(this) = Load::Ready(items),
                            Ok(r) => {
                                *slot(this) = Load::Ready(items);
                                done(this, r);
                            }
                        }
                        if let Some(e) = failure {
                            this.note_login_failure(key, &e);
                        }
                        this.after_load(key, cx);
                        if let (Some(name), true) = (&cache, ok) {
                            store::save_list(name, slot(this).items());
                        }
                        cx.notify();
                    }
                    true
                });
                if is_finished || !current.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn after_load(&mut self, key: &str, cx: &mut Context<Self>) {
        match key {
            "subs" => {
                if let Load::Ready(g) = &mut self.subs.groups {
                    g.sort_by_key(|g| g.title.to_lowercase());
                }
                if self.subs_live {
                    self.load_live(cx);
                }
            }
            "history" if self.current.is_none() && !self.local_data() => self.current = self.yt_history.items().iter().find(|v| !v.short).cloned(),
            // Logged out: a random video waits in the player (not playing), like the last
            // watched one does with a login.
            "anon" if self.current.is_none() && !self.cfg.has_auth() => {
                let pool: Vec<&Video> = self.anon.items().iter().filter(|v| !v.short).collect();
                let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos() as usize);
                self.current = (!pool.is_empty()).then(|| pool[nanos % pool.len()].clone());
                // Only shown: loading it into mpv would be harmless logged out, but a login
                // later makes yt-dlp mark it watched on YouTube.
                self.preloaded = true;
                // Recommended then shows that video's channel instead of repeating the home list.
                if !self.settings.custom_recs {
                    self.load_recs(cx);
                }
            }
            "feed" => {
                if !self.seen.baseline && matches!(self.feed, Load::Ready(_)) {
                    // First run: what's in the feed now is old news; count only what comes after.
                    self.seen.ids.extend(self.feed.items().iter().map(|v| v.id.clone()));
                    self.seen.baseline = true;
                    self.seen.save();
                }
                self.notify_uploads();
            }
            "subs.videos" => self.canonicalize_open_channel(cx),
            // A failed or finished refresh must not leave the next-page request latched on.
            "recs" if !matches!(self.recs, Load::Loading(_)) => {
                self.recs_more_requested = false;
                if std::mem::take(&mut self.recs_continue) && self.tab == Tab::Recommended {
                    self.load_more_recs(cx);
                }
            }
            _ => {}
        }
    }

    /// Whether subscriptions, playlists and history come from this device's stores.
    pub(crate) fn local_data(&self) -> bool {
        self.settings.local_only
    }

    /// The History tab shows local history when logged out, or when Local only is on.
    pub(crate) fn history_local(&self) -> bool {
        !self.cfg.has_auth() || self.local_data()
    }

    /// Put the local subscriptions into the Subscriptions browser.
    pub(crate) fn load_local_subs(&mut self, cx: &mut Context<Self>) {
        if !self.startup_local_loaded {
            return;
        }
        let mut groups = self.local_subs.clone();
        groups.sort_by_key(|g| g.title.to_lowercase());
        self.subs.groups = Load::Ready(groups);
        self.feed = Load::Ready(Vec::new());
        if self.subs_live {
            self.load_live(cx);
        }
        cx.notify();
    }

    /// Reload local playlists into the Playlists browser; keep an open local playlist up to date.
    pub(crate) fn refresh_local_playlists(&mut self) {
        let lists = self.local_playlists.clone();
        self.playlists.groups = Load::Ready(lists.groups());
        if let Some(open) = self.playlists.open.clone() {
            if let Some(p) = lists.get(&open.id) {
                self.playlists.open = Some(Group {
                    title: p.title.clone(),
                    thumb: p.videos.first().map(|v| v.thumb_url()),
                    ..open
                });
                self.playlists.videos = Load::Ready(p.videos.clone());
            } else if open.url.starts_with(":local:") {
                self.playlists.open = None;
                self.playlists.videos = Load::Ready(Vec::new());
            }
        }
        if matches!(self.watch_later, Load::Ready(_) | Load::Loading(_)) {
            self.watch_later = Load::Ready(lists.watch_later());
        }
    }

    pub(crate) fn load_local_playlists(&mut self, cx: &mut Context<Self>) {
        if !self.startup_local_loaded {
            return;
        }
        self.refresh_local_playlists();
        cx.notify();
    }

    /// Retry the failed list shown in the current tab.
    pub(crate) fn retry_current(&mut self, cx: &mut Context<Self>) {
        match self.tab {
            Tab::Settings => {}
            Tab::Downloads => self.prune_library(cx),
            // Search re-runs the query with the current filters.
            Tab::Search => self.run_search(cx),
            _ => self.load_tab(cx),
        }
        cx.notify();
    }

    pub(crate) fn retry_anon(&mut self, cx: &mut Context<Self>) {
        self.load_anon(cx);
    }

    pub(crate) fn retry_live(&mut self, cx: &mut Context<Self>) {
        self.load_live(cx);
    }

    pub(crate) fn retry_recs(&mut self, cx: &mut Context<Self>) {
        self.refresh_recs(cx);
    }

    pub(crate) fn retry_yt_history(&mut self, cx: &mut Context<Self>) {
        self.load_yt_history(cx);
    }

    pub(crate) fn retry_watch_later(&mut self, cx: &mut Context<Self>) {
        self.watch_later = Load::Idle;
        cx.notify();
    }

    pub(crate) fn retry_description(&mut self, cx: &mut Context<Self>) {
        self.description_for = None;
        self.description = Load::Idle;
        cx.notify();
    }

    pub(crate) fn retry_transcript(&mut self, cx: &mut Context<Self>) {
        self.transcript_for = None;
        self.transcript = Load::Idle;
        cx.notify();
    }

    pub(crate) fn retry_comments(&mut self, cx: &mut Context<Self>) {
        self.comments_for = None;
        self.clear_comments_state();
        cx.notify();
    }

    pub(crate) fn load_tab(&mut self, cx: &mut Context<Self>) {
        if !self.startup_content_started {
            return;
        }
        match self.tab {
            Tab::Settings => {}
            Tab::Downloads => self.prune_library(cx),
            Tab::Search => self.run_search(cx),
            Tab::History if self.history_local() => {}
            Tab::History => self.load_yt_history(cx),
            Tab::Subscriptions => match self.subs.open.clone() {
                Some(_) => self.load_group_videos(Tab::Subscriptions, cx),
                None if self.local_data() => self.load_local_subs(cx),
                None if !self.cfg.has_auth() => self.load_anon(cx),
                None => {
                    self.fetch_tab(cx, "subs", |s| &mut s.subs.groups, Some("subs".into()), |cfg, on| yt::subscriptions(cfg, on));
                    if !matches!(self.feed, Load::Loading(_)) {
                        self.fetch(cx, "feed", |s| &mut s.feed, Some("feed".into()), |cfg, on| yt::feed(cfg, on));
                    }
                    if self.subs_live {
                        self.load_live(cx);
                    }
                }
            },
            Tab::Playlists => match self.playlists.open.clone() {
                Some(_) => self.load_group_videos(Tab::Playlists, cx),
                None if self.local_data() => self.load_local_playlists(cx),
                None => {
                    self.fetch_tab(cx, "playlists", |s| &mut s.playlists.groups, Some("playlists".into()), |cfg, on| yt::playlists(cfg, on));
                }
            },
            Tab::Recommended => {
                if !matches!(self.recs, Load::Loading(_)) {
                    self.refresh_recs(cx);
                }
            }
            Tab::WatchLater => self.load_watch_later(cx),
            Tab::UpNext => {}
        }
    }

    /// Watch later from the local store (Local only) or YouTube; a refresh keeps the old list
    /// on screen until the new one is complete.
    pub(crate) fn load_watch_later(&mut self, cx: &mut Context<Self>) {
        if self.local_data() {
            self.watch_later = Load::Ready(self.local_playlists.watch_later());
        } else if !matches!(self.watch_later, Load::Loading(_)) {
            self.fetch(cx, "watch-later", |s| &mut s.watch_later, Some("watch-later".into()), |cfg, on| yt::group_videos(cfg, ":ytwatchlater", on));
        }
    }

    /// YouTube's watch history (cached; the cache shows until the fresh one is complete).
    pub(crate) fn load_yt_history(&mut self, cx: &mut Context<Self>) {
        self.history_more_requested = false;
        self.yt_history_asked = Some(Instant::now());
        let account = self.account.clone();
        self.fetch_done(
            cx,
            "history",
            |s| &mut s.yt_history,
            Some("history".into()),
            Refresh::Replace,
            move |cfg, on| yt::history(cfg, account, HISTORY_PAGE, on),
            |this, next| {
                this.yt_history_next = next;
                this.history_more_requested = false;
            },
        );
    }

    /// GPUI's wheel handler doesn't fire for scrollbar drags, keyboard navigation
    /// or a first page short enough to fit. Request more when the last row is laid out.
    pub(crate) fn history_end_visible(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.history_local() || self.history_more_requested || self.yt_history_next.is_none()
            || !matches!(self.yt_history, Load::Ready(_)) || !self.list_filter.trim().is_empty() {
            return;
        }
        self.history_more_requested = true;
        cx.defer_in(window, |this, _, cx| {
            if this.tab == Tab::History && this.history_more_requested {
                this.load_more_history(cx);
            }
        });
    }

    /// The History list neared its bottom: append YouTube's next page, without fetching the
    /// pages already on screen again.
    pub(crate) fn history_scrolled(&mut self, end: usize, count: usize, cx: &mut Context<Self>) {
        if !self.history_local() && end + 6 >= count {
            self.load_more_history(cx);
        }
    }

    /// Where video `ix` sits in `history_rows`: its day's heading comes before it.
    pub(crate) fn history_row_index(&self, ix: usize) -> usize {
        let videos: Vec<_> = self.history_videos().cloned().collect();
        history_rows(&videos)
            .iter()
            .position(|row| matches!(row, HistoryRow::Video(i) if *i == ix))
            .unwrap_or(0)
    }

    fn load_more_history(&mut self, cx: &mut Context<Self>) {
        if self.history_local() || !self.cfg.has_auth() || self.yt_history_next.is_none() || matches!(self.yt_history, Load::Loading(_)) {
            return;
        }
        let Some(token) = self.yt_history_next.clone() else { return };
        self.history_more_requested = true;
        let account = self.account.clone();
        // The next page can repeat an entry that was already on screen; keep the list unique.
        let seen: HashSet<String> = self.yt_history.items().iter().map(|v| v.id.clone()).collect();
        self.fetch_done(
            cx,
            "history",
            |s| &mut s.yt_history,
            Some("history".into()),
            Refresh::Append,
            move |cfg, on| {
                yt::history_more(cfg, account, &token, HISTORY_PAGE, &mut |v| {
                    if !seen.contains(&v.id) {
                        on(v);
                    }
                })
            },
            |this, next| {
                this.yt_history_next = next.filter(|token| Some(token) != this.yt_history_next.as_ref());
                this.history_more_requested = false;
            },
        );
    }

    /// The logged-out home: a fresh random mix; the cached one shows until it arrives.
    pub(crate) fn load_anon(&mut self, cx: &mut Context<Self>) {
        self.fetch(cx, "anon", |s| &mut s.anon, Some("anon".into()), |cfg, on| yt::anonymous(cfg, on));
    }

    pub(crate) fn run_search(&mut self, cx: &mut Context<Self>) {
        self.clear_suggestions();
        let query = self.query.trim().to_string();
        if query.is_empty() {
            return;
        }
        self.tab = Tab::Search;
        self.recent_searches.retain(|q| *q != query);
        self.recent_searches.insert(0, query.clone());
        self.recent_searches.truncate(10);
        let _ = store::save_data("searches", &self.recent_searches);
        // A new query replaces the old results right away instead of after it finishes.
        self.search = Load::Idle;
        let filter = self.search_filter;
        self.fetch_tab(cx, "search", |s| &mut s.search, None, move |cfg, on| yt::search(cfg, &query, filter, on));
    }

    /// Search a suggestion. Guarded so a mouse-down and the following click don't both run it.
    pub(crate) fn select_suggestion(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.suggestions.is_empty() {
            return;
        }
        self.query = text;
        self.run_search(cx);
        window.blur();
        cx.notify();
    }

    pub(crate) fn search_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.suggestions.is_empty() {
            let n = self.suggestions.len();
            match ev.keystroke.key.as_str() {
                "down" => {
                    self.suggest_pick = Some(match self.suggest_pick {
                        Some(i) if i + 1 < n => i + 1,
                        _ => 0,
                    });
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "up" => {
                    self.suggest_pick = Some(match self.suggest_pick {
                        Some(i) if i > 0 => i - 1,
                        _ => n - 1,
                    });
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                _ => {}
            }
        }
        match edit_text(&mut self.caret, "search", &mut self.query, ev, cx) {
            Edit::Submit => {
                if let Some(query) = self.suggest_pick.and_then(|i| self.suggestions.get(i).cloned()) {
                    self.query = query;
                }
                match yt::parse_link(&self.query) {
                    // A pasted YouTube link plays instead of being searched for.
                    Some(link) => {
                        self.query.clear();
                        self.close_search(window, cx);
                        self.open_link(link, cx);
                    }
                    None => {
                        self.run_search(cx);
                        window.blur();
                    }
                }
            }
            Edit::Cancel if !self.suggestions.is_empty() => self.clear_suggestions(),
            Edit::Cancel if self.search_filters_open => self.search_filters_open = false,
            Edit::Cancel => self.close_search(window, cx),
            Edit::Changed => self.request_suggestions(cx),
            Edit::Moved => {}
            // Arrows etc. inside the field mustn't reach the shortcuts.
            Edit::Ignored => cx.stop_propagation(),
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Fetch YouTube's suggestions after a short pause, dropping responses for an older query.
    pub(crate) fn request_suggestions(&mut self, cx: &mut Context<Self>) {
        let query = self.query.trim().to_string();
        self.suggest_generation = self.suggest_generation.wrapping_add(1);
        let generation = self.suggest_generation;
        self.suggest_pick = None;
        if query.is_empty() || yt::parse_link(&query).is_some() {
            self.suggestions.clear();
            cx.notify();
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(160)).await;
            let live = this
                .update(cx, |this, _| this.suggest_generation == generation && this.query.trim() == query.as_str())
                .unwrap_or(false);
            if !live {
                return;
            }
            let q = query.clone();
            let res = blocking::unblock(move || yt::suggestions(&q)).await;
            this.update(cx, |this, cx| {
                if this.suggest_generation != generation || this.query.trim() != query {
                    return;
                }
                match res {
                    Ok(mut list) => {
                        list.truncate(8);
                        this.suggestions = list;
                    }
                    Err(_) => this.suggestions.clear(),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn clear_suggestions(&mut self) {
        self.suggestions.clear();
        self.suggest_pick = None;
        self.suggest_generation = self.suggest_generation.wrapping_add(1);
    }

    /// Open a YouTube link: a video plays, a channel or playlist opens in the left column.
    pub(crate) fn open_link(&mut self, link: yt::YtLink, cx: &mut Context<Self>) {
        self.note_startup_action();
        match link {
            yt::YtLink::Video(video) => self.open_video_link(video, cx),
            yt::YtLink::Channel { url } => {
                let id = url.trim_end_matches('/').rsplit('/').next().unwrap_or_default().to_string();
                let channel = Group { title: id.clone(), url: format!("{url}/videos"), id, thumb: None, subscribers: None, privacy: None };
                self.show_channel(channel, cx);
            }
            yt::YtLink::Playlist(id) => {
                let url = format!("https://www.youtube.com/playlist?list={id}");
                let playlist = Group { title: "Playlist".into(), id, url, thumb: None, subscribers: None, privacy: None };
                self.tab = Tab::Playlists;
                self.open_group(Tab::Playlists, playlist, cx);
            }
        }
        cx.notify();
    }

    /// Play a video link. A late metadata result must not replace a newer selection.
    pub(crate) fn open_video_link(&mut self, link: yt::VideoLink, cx: &mut Context<Self>) {
        self.note_startup_action();
        self.notice = Some("Opening the link…".into());
        let (cfg, id) = (self.cfg.clone(), link.id.clone());
        let attempt = self.load_attempt;
        let generation = self.generations.entry("open-link").or_default();
        *generation += 1;
        let generation = *generation;
        let format = player::format_at(&self.settings, self.settings.quality_override.get(&id).copied());
        let task = blocking::unblock(move || {
            if let Some(video) = prefetch::resolve_link(&id, &format) {
                return Ok(video);
            }
            yt::video(&cfg, &id)
        });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            this.update(cx, |this, cx| {
                if this.load_attempt != attempt || this.generations.get("open-link") != Some(&generation) {
                    return;
                }
                match res {
                    Ok(video) => {
                        this.notice = None;
                        this.link_start = link.start;
                        this.play(video, None, cx);
                    }
                    Err(e) => this.notice = Some(format!("Couldn't open the link: {e}")),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Enter search mode (/ or the search icon): full-width field, focused.
    pub(crate) fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu_collapsed = false;
        self.close_tab_overflow();
        self.search_filters_open = false;
        self.tab_panel_open = false;
        if !self.searching {
            self.prev_tab = if self.tab == Tab::Search { Tab::Subscriptions } else { self.tab };
            self.searching = true;
            self.tab = Tab::Search;
        }
        window.focus(&self.search_focus);
        cx.notify();
    }

    /// Leave search mode, back to the tab it was opened from.
    pub(crate) fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_suggestions();
        self.search_filters_open = false;
        self.tab_panel_open = false;
        self.searching = false;
        self.tab = self.prev_tab;
        window.blur();
        cx.notify();
    }

    pub(crate) fn browser(&mut self, tab: Tab) -> &mut Browser {
        if tab == Tab::Subscriptions { &mut self.subs } else { &mut self.playlists }
    }

    pub(crate) fn browser_ref(&self, tab: Tab) -> &Browser {
        if tab == Tab::Subscriptions { &self.subs } else { &self.playlists }
    }

    /// An open channel or playlist's videos; New uploads is limited to the active group.
    pub(crate) fn browser_videos(&self, tab: Tab) -> Vec<Video> {
        let b = self.browser_ref(tab);
        let feed = b.open.as_ref().is_some_and(|g| g.id == FEED_ID);
        b.videos
            .items()
            .iter()
            .filter(|v| !feed || (self.in_active_group(v) && !self.is_muted(v)))
            .filter(|v| self.video_matches(v))
            .cloned()
            .collect()
    }

    /// Whether `text` matches the left list's filter (case-insensitive; empty matches all).
    pub(crate) fn filter_match(&self, text: &str) -> bool {
        let q = self.list_filter.trim().to_lowercase();
        q.is_empty() || text.to_lowercase().contains(&q)
    }

    pub(crate) fn video_matches(&self, v: &Video) -> bool {
        self.list_filter.trim().is_empty() || self.filter_match(&format!("{} {}", v.title, v.channel.as_deref().unwrap_or_default()))
    }

    /// Ctrl+F: focus the filter, where the current list has one.
    pub(crate) fn focus_filter(&mut self, window: &mut Window) -> bool {
        let has = match self.tab {
            Tab::Subscriptions => {
                self.subs.open.as_ref().is_none_or(|g| g.id == FEED_ID) || self.subs.view != ChannelView::About
            }
            Tab::Recommended => true,
            Tab::Playlists | Tab::History | Tab::Downloads => true,
            _ => false,
        };
        if has {
            window.focus(&self.filter_focus);
        }
        has
    }

    /// Show a channel's videos in the left column (subscribed or not).
    pub(crate) fn show_channel(&mut self, channel: Group, cx: &mut Context<Self>) {
        self.tab = Tab::Subscriptions;
        self.open_group(Tab::Subscriptions, channel, cx);
    }

    pub(crate) fn open_group(&mut self, tab: Tab, group: Group, cx: &mut Context<Self>) {
        if tab == Tab::Subscriptions && group.id != FEED_ID {
            // Opening a channel shows its new videos, so they no longer count as new.
            let ids: Vec<String> = self.feed.items().iter().filter(|v| channel_of(v) == Some(&group.id)).map(|v| v.id.clone()).collect();
            if !ids.is_empty() {
                self.seen.ids.extend(ids);
                self.seen.save();
            }
        }
        self.confirm_unsub = None;
        self.editing_groups = false;
        if tab == Tab::Subscriptions {
            // The old channel's Playlists/About results must not land on this one.
            invalidate_fetches(&mut self.generations, &CHANNEL_INFO_KEYS);
        }
        let b = self.browser(tab);
        b.open = Some(group);
        b.view = ChannelView::Videos;
        b.channel_playlists = Load::Idle;
        b.channel_about = Load::Idle;
        self.load_group_videos(tab, cx);
    }

    /// Leave a channel or playlist in the left column of `tab`.
    pub(crate) fn close_open(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if tab == Tab::Subscriptions {
            invalidate_fetches(&mut self.generations, &CHANNEL_INFO_KEYS);
        }
        self.browser(tab).open = None;
        // A channel opened while signed out has no Subscriptions tab to return to.
        let tabs = self.tab_list();
        if self.tab == tab && !tabs.contains(&tab) {
            self.select_tab(tabs[0], cx);
        }
    }

    /// Open a playlist from anywhere (a channel's Playlists tab, quick jump) in Playlists.
    pub(crate) fn open_playlist(&mut self, playlist: Group, cx: &mut Context<Self>) {
        self.close_playlist_menu();
        self.tab = Tab::Playlists;
        self.open_group(Tab::Playlists, playlist, cx);
    }

    pub(crate) fn set_channel_view(&mut self, view: ChannelView, cx: &mut Context<Self>) {
        if self.subs.view != view {
            let leaving_info = matches!(self.subs.view, ChannelView::Playlists | ChannelView::About);
            self.subs.view = view;
            if leaving_info || matches!(view, ChannelView::Playlists | ChannelView::About) {
                self.list_filter.clear();
            }
            self.vim_cursor = 0;
            self.load_group_videos(Tab::Subscriptions, cx);
        }
    }

    /// (Re)load the open group's current tab: channel videos, Shorts, Live, Playlists, About,
    /// or a playlist's videos.
    pub(crate) fn load_group_videos(&mut self, tab: Tab, cx: &mut Context<Self>) {
        let Some(group) = self.browser_ref(tab).open.clone() else { return };
        if tab == Tab::Subscriptions && group.id != FEED_ID {
            match self.subs.view {
                ChannelView::Playlists => return self.load_channel_playlists(cx),
                ChannelView::About => return self.load_channel_about(cx),
                _ => {}
            }
        }
        // A local playlist is in memory: no lookup or cache file.
        if tab == Tab::Playlists && self.local_data() {
            if let Some(p) = self.local_playlists.get(&group.id) {
                self.playlists.videos = Load::Ready(p.videos.clone());
                cx.notify();
                return;
            }
        }
        let (page, suffix) = match self.browser_ref(tab).view {
            ChannelView::Shorts => ("shorts", "-shorts"),
            ChannelView::Live => ("streams", "-live"),
            ChannelView::Videos => ("videos", ""),
            ChannelView::Playlists | ChannelView::About => return,
        };
        let url = if tab == Tab::Subscriptions && group.id != FEED_ID {
            channel_url(&group.url, page)
        } else {
            group.url.clone()
        };
        // Revisiting a channel or playlist shows its last list instantly, then refreshes.
        let cache = Some(format!("group-{}{suffix}", group.id));
        self.browser(tab).videos = Load::Idle;
        if tab == Tab::Subscriptions {
            self.fetch_tab(cx, "subs.videos", |s| &mut s.subs.videos, cache, move |cfg, on| yt::group_videos(cfg, &url, on));
        } else {
            self.fetch_tab(cx, "playlists.videos", |s| &mut s.playlists.videos, cache, move |cfg, on| {
                yt::playlist_videos(cfg, &url, on)
            });
        }
    }

    fn load_channel_playlists(&mut self, cx: &mut Context<Self>) {
        let Some(group) = self.subs.open.clone() else { return };
        let url = channel_base_url(&group.url);
        self.subs.channel_playlists = Load::Idle;
        self.fetch_tab(cx, "subs.channel_playlists", |s| &mut s.subs.channel_playlists, None, move |cfg, on| {
            yt::channel_playlists(cfg, &url, on)
        });
    }

    fn load_channel_about(&mut self, cx: &mut Context<Self>) {
        let Some(group) = self.subs.open.clone() else { return };
        let url = channel_base_url(&group.url);
        self.subs.channel_about = Load::Idle;
        self.fetch_tab(cx, "subs.channel_about", |s| &mut s.subs.channel_about, None, move |cfg, on| {
            on(yt::channel_about(cfg, &url)?);
            Ok(())
        });
    }

    /// Open the header tab chooser, remembering the Tab ring it should return to.
    pub(crate) fn open_tab_overflow(&mut self) {
        if !self.tab_overflow {
            self.tab_overflow_return = self.kb_focus;
            self.tab_overflow = true;
        }
    }

    /// Close the header tab chooser and restore the Tab ring that opened it.
    pub(crate) fn close_tab_overflow(&mut self) {
        if self.tab_overflow || self.tab_overflow_return.is_some() {
            self.tab_overflow = false;
            self.kb_focus = self.tab_overflow_return.take();
        }
    }

    pub(crate) fn select_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.startup_tab_switched = true;
        self.tab = tab;
        self.cycle_lower = false;
        self.menu_collapsed = false;
        self.searching = false;
        self.close_tab_overflow();
        self.search_filters_open = false;
        self.tab_panel_open = false;
        if tab != Tab::Settings {
            self.settings_highlight = None;
            self.settings_jump = None;
        }
        if tab == Tab::Downloads {
            self.prune_library(cx);
        } else {
            self.downloads_selected.clear();
        }
        let idle = match tab {
            Tab::Search | Tab::Settings | Tab::Downloads | Tab::UpNext => false,
            Tab::Recommended => matches!(self.recs, Load::Idle),
            Tab::WatchLater => !matches!(self.watch_later, Load::Loading(_)),
            // Local history is already in memory.
            Tab::History if self.history_local() => false,
            // Logged out: only fetch the anonymous home the first time (or after a failure).
            _ if !self.cfg.has_auth() && !self.local_data() => matches!(self.anon, Load::Idle | Load::Failed(_)),
            // Local subscriptions and playlists are loaded from disk when their tab opens.
            Tab::Subscriptions | Tab::Playlists if self.local_data() => matches!(self.browser_ref(tab).groups, Load::Idle),
            // The list shown may be the one saved last time, or from a while ago: ask again
            // (it stays on screen until the new one is complete).
            Tab::History => {
                !matches!(self.yt_history, Load::Loading(_)) && self.yt_history_asked.is_none_or(|t| t.elapsed() > Duration::from_secs(60))
            }
            _ => matches!(self.browser(tab).groups, Load::Idle),
        };
        if idle {
            self.load_tab(cx);
        }
        if tab == Tab::Subscriptions && self.subs_live && self.browser_ref(Tab::Subscriptions).open.is_none() {
            self.load_live(cx);
        }
        cx.notify();
    }

    pub(crate) fn tab_loading(&self) -> bool {
        match self.tab {
            Tab::Settings | Tab::Downloads | Tab::UpNext => false,
            Tab::Search => matches!(self.search, Load::Loading(_)),
            Tab::Recommended => {
                if !self.settings.custom_recs && !self.cfg.has_auth() && self.recs.items().is_empty() {
                    matches!(self.anon, Load::Loading(_))
                } else {
                    matches!(self.recs, Load::Loading(_))
                }
            }
            Tab::WatchLater => matches!(self.watch_later, Load::Loading(_)),
            Tab::History if self.history_local() => false,
            Tab::History => matches!(self.yt_history, Load::Loading(_)),
            tab => {
                let b = self.browser_ref(tab);
                if b.open.is_some() {
                    b.open_view_loading()
                } else if !self.cfg.has_auth() && !self.local_data() {
                    matches!(self.anon, Load::Loading(_))
                } else if (tab == Tab::Subscriptions || tab == Tab::Playlists) && self.local_data() {
                    false
                } else if tab == Tab::Subscriptions && self.subs_live {
                    matches!(self.live, Load::Loading(_))
                } else {
                    matches!(b.groups, Load::Loading(_))
                }
            }
        }
    }

    /// Discard in-flight rows before switching between sources or editing topics.
    pub(crate) fn reset_recs(&mut self, cx: &mut Context<Self>) {
        self.topics_changed = false;
        *self.generations.entry("recs").or_insert(0) += 1;
        self.recs = Load::Idle;
        self.recs_next = None;
        self.recs_more.clear();
        self.recs_more_requested = false;
        self.rec_chips.clear();
        self.rec_chip = None;
        self.rec_feedback.clear();
        self.load_recs(cx);
        cx.notify();
    }

    /// Home feed when logged in; otherwise more uploads from the current video's channel.
    pub(crate) fn load_recs(&mut self, cx: &mut Context<Self>) {
        if !self.settings.recommendations {
            return;
        }
        self.recs_next = None;
        self.recs_more.clear();
        self.recs_more_requested = false;
        self.rec_chips.clear();
        self.rec_chip = None;
        self.rec_feedback.clear();
        if self.settings.custom_recs {
            let topics = yt::parse_topics(&self.settings.rec_topics);
            if topics.is_empty() {
                self.recs = Load::Ready(Vec::new());
                return;
            }
            // Share the request generation so a source change invalidates stale rows.
            // None disables both reads and writes to the YouTube home cache.
            let mix = self.settings.mix_topics;
            self.fetch_done(
                cx,
                "recs",
                |s| &mut s.recs,
                None,
                Refresh::Replace,
                move |cfg, on| yt::topic_recommendations(cfg, topics, mix, on).map(|_| yt::RecommendationPage::default()),
                |_, _| {},
            );
            return;
        }
        // Sponsored tiles used to be cached with their 16-character ad id instead of the video id.
        if store::load_list::<Video>("recs").is_some_and(|items| items.iter().any(|v| v.id.len() != 11)) {
            store::clear_list("recs");
        }
        let channel = self.current.as_ref().and_then(|v| v.channel_url.clone());
        let auth = self.cfg.has_auth();
        if !auth && channel.is_none() {
            // Logged out with nothing playing: `render_recs` falls back to the anonymous home.
            self.recs = Load::Idle;
            if matches!(self.anon, Load::Idle | Load::Failed(_)) {
                self.load_anon(cx);
            }
            return;
        }
        // Only the home feed is the same every time, so only it is cached.
        self.fetch_done(
            cx,
            "recs",
            |s| &mut s.recs,
            auth.then(|| "recs".into()),
            Refresh::Replace,
            move |cfg, on| {
                if auth {
                    match yt::recommendations_first(cfg, 60, on) {
                        Ok(page) => return Ok(page),
                        Err(e) if channel.is_none() => return Err(e),
                        Err(_) => {}
                    }
                }
                yt::channel_uploads(cfg, &channel.unwrap(), on).map(|_| yt::RecommendationPage::default())
            },
            |this, page| {
                this.recs_next = page.next;
                this.recs_more = page.more;
                this.rec_feedback = page.feedback;
                this.apply_rec_chips(page.chips, None);
            },
        );
    }

    /// The last Recommendations row was laid out: fetch the next continuation once.
    pub(crate) fn recs_end_visible(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.recs_more_requested || !self.recs_has_more() || self.settings.custom_recs
            || !self.cfg.has_auth() || !matches!(self.recs, Load::Ready(_)) {
            return;
        }
        self.recs_more_requested = true;
        cx.defer_in(window, |this, _, cx| {
            if !this.recs_more_requested {
                return;
            }
            if this.tab == Tab::Recommended {
                this.load_more_recs(cx);
            } else {
                this.recs_more_requested = false;
            }
        });
    }

    pub(crate) fn load_more_recs(&mut self, cx: &mut Context<Self>) {
        let queued = self.recs_next.is_none();
        let Some(token) = self.recs_next.clone().or_else(|| self.recs_more.first().cloned()) else {
            self.recs_more_requested = false;
            return;
        };
        if matches!(self.recs, Load::Loading(_)) {
            self.recs_more_requested = false;
            return;
        }
        let seen: HashSet<String> = self.recs.items().iter().map(|v| v.id.clone()).collect();
        let before = self.recs.items().len();
        self.recs_continue = false;
        // Only the unfiltered home feed is cached; a chip's pages must not overwrite it.
        let cache = self.recs_is_unfiltered().then(|| "recs".into());
        let hint = self.rec_chip;
        let done_token = token.clone();
        self.fetch_done(
            cx,
            "recs",
            |s| &mut s.recs,
            cache,
            Refresh::Append,
            move |cfg, on| {
                yt::recommendations_more(cfg, &token, RECS_PAGE, &mut |v| {
                    if !seen.contains(&v.id) {
                        on(v);
                    }
                })
            },
            move |this, page| {
                if queued && this.recs_more.first() == Some(&done_token) {
                    this.recs_more.remove(0);
                }
                this.recs_next = page.next.filter(|next| Some(next) != this.recs_next.as_ref());
                if this.recs_next.is_none() {
                    this.recs_next = this.recs_more.first().cloned();
                    if this.recs_next.is_some() {
                        this.recs_more.remove(0);
                    }
                }
                for next in page.more {
                    if Some(&next) != this.recs_next.as_ref() && !this.recs_more.contains(&next) {
                        this.recs_more.push(next);
                    }
                }
                if let Some(next) = &this.recs_next {
                    this.recs_more.retain(|queued| queued != next);
                }
                this.merge_recommendation_feedback(page.feedback);
                this.apply_rec_chips(page.chips, hint);
                this.recs_more_requested = false;
                // Every video on this page was already in the list (overlapping TV shelves):
                // keep fetching while tokens remain so one scroll still reaches new rows.
                this.recs_continue = this.recs.items().len() == before && this.recs_has_more();
            },
        );
    }

    /// The streams that are live now across all subscriptions (in the active group and not
    /// muted), narrowed by the text in the list filter.
    pub(crate) fn live_videos(&self) -> Vec<Video> {
        self.live_streams()
            .filter(|v| self.video_matches(v))
            .cloned()
            .collect()
    }

    pub(crate) fn live_streams(&self) -> impl Iterator<Item = &Video> {
        self.live.items().iter().filter(|v| v.live && self.in_active_group(v) && !self.is_muted(v))
    }

    /// Ask each subscribed channel's Live tab for its current streams.
    pub(crate) fn load_live(&mut self, cx: &mut Context<Self>) {
        if !self.cfg.has_auth() && !self.local_data() {
            self.live = Load::Ready(Vec::new());
            return;
        }
        if matches!(self.live, Load::Loading(_)) {
            return;
        }
        if self.live_at.is_some_and(|t| t.elapsed() < Duration::from_secs(60)) && !matches!(self.live, Load::Failed(_)) {
            return;
        }
        let subs = self.subs.groups.items();
        if !matches!(self.subs.groups, Load::Ready(_)) {
            // Subscriptions are still on their way; `after_load("subs")` calls back.
            return;
        }
        // Read the same cache used for display before scheduling the first wave of requests.
        if self.cfg.has_auth() && matches!(self.live, Load::Idle) {
            self.live = Load::Ready(store::load_list("subs.live").unwrap_or_default());
        }
        let channels = live_channels(subs, self.feed.items(), self.live.items(), self.active_group(), &self.flags.muted);
        self.live_at = Some(Instant::now());
        self.fetch_done(
            cx, "subs.live", |s| &mut s.live, Some("subs.live".into()), Refresh::Preview(preview_live),
            move |cfg, on| yt::live_subscriptions(cfg, &channels, on),
            |_, _| {},
        );
    }

    /// Share the visible row order with Vim and prefetch. A group list has no
    /// videos to prefetch. Building the playback queue can wait until activation.
    pub(crate) fn left_videos(&self) -> Option<Box<dyn Iterator<Item = &Video> + '_>> {
        let tab = self.tab;
        let rows: Box<dyn Iterator<Item = &Video> + '_> = match tab {
            Tab::Settings => return Some(Box::new(std::iter::empty())),
            Tab::Search => Box::new(self.search.items().iter()),
            Tab::Downloads => Box::new(self.library.iter().map(|s| &s.video).filter(|v| self.video_matches(v))),
            Tab::WatchLater => Box::new(self.watch_later.items().iter()),
            Tab::UpNext => Box::new(self.up_next.iter()),
            Tab::Recommended => {
                if !self.settings.custom_recs && !self.cfg.has_auth() && self.recs.items().is_empty() {
                    Box::new(self.anon.items().iter().filter(|v| !self.recommendation_hidden(v) && self.video_matches(v)))
                } else {
                    let current = self.current.as_ref().map(|c| c.id.clone());
                    let watched = (self.settings.custom_recs && self.settings.hide_watched_recs).then(|| self.watched_ids());
                    Box::new(
                        self.recs.items().iter()
                            .filter(move |r| Some(&r.id) != current.as_ref())
                            .filter(move |r| !watched.as_ref().is_some_and(|ids| ids.contains(r.id.as_str())))
                            .filter(|r| !self.recommendation_hidden(r))
                            .filter(|r| self.video_matches(r)),
                    )
                }
            }
            Tab::History => return Some(if self.settings.continue_collapsed {
                Box::new(self.history_videos())
            } else {
                Box::new(self.continuing().chain(self.history_videos()))
            }),
            _ => {
                let browser = self.browser_ref(tab);
                if browser.open.is_some() {
                    if tab == Tab::Subscriptions && !browser.view.is_video() {
                        return None;
                    }
                    let feed = browser.open.as_ref().is_some_and(|g| g.id == FEED_ID);
                    Box::new(browser.videos.items().iter()
                        .filter(move |v| !feed || (self.in_active_group(v) && !self.is_muted(v)))
                        .filter(|v| self.video_matches(v)))
                } else if !self.cfg.has_auth() && !self.local_data() {
                    Box::new(self.anon.items().iter())
                } else if tab == Tab::Subscriptions && self.subs_live {
                    Box::new(self.live_streams().filter(|v| self.video_matches(v)))
                } else {
                    return None;
                }
            }
        };
        let own = matches!(tab, Tab::Downloads | Tab::WatchLater | Tab::UpNext) || (tab == Tab::Playlists && self.playlists.open.is_some());
        let words = if own { Vec::new() } else { self.hide_words() };
        Some(Box::new(rows.filter(move |v| (self.settings.shorts || !v.short)
            && (words.is_empty() || !says_any(&v.title, &words)))))
    }

    /// The open channel's Playlists tab, narrowed by the list filter.
    pub(crate) fn channel_playlist_items(&self) -> Vec<Group> {
        if self.tab != Tab::Subscriptions || self.subs.view != ChannelView::Playlists
            || !self.subs.open.as_ref().is_some_and(|g| g.id != FEED_ID)
        {
            return Vec::new();
        }
        self.subs.channel_playlists.items().iter().filter(|g| self.filter_match(&g.title)).cloned().collect()
    }

    pub(crate) fn left_count(&self) -> usize {
        if self.tab == Tab::Subscriptions && self.subs.open.as_ref().is_some_and(|g| g.id != FEED_ID) {
            match self.subs.view {
                ChannelView::Playlists => return self.channel_playlist_items().len(),
                ChannelView::About => return 0,
                _ => {}
            }
        }
        match self.left_videos() {
            Some(rows) => rows.count(),
            None => self.group_items(self.tab, &self.unseen_counts()).len(),
        }
    }

    pub(crate) fn left_item(&self, mut index: usize) -> Option<Item> {
        if self.tab == Tab::Subscriptions && self.subs.open.as_ref().is_some_and(|g| g.id != FEED_ID) {
            match self.subs.view {
                ChannelView::Playlists => return self.channel_playlist_items().into_iter().nth(index).map(Item::Group),
                ChannelView::About => return None,
                _ => {}
            }
        }
        let queue: Arc<[Video]> = if self.tab == Tab::History {
            let count = self.continue_rows();
            if index < count {
                self.continuing().cloned().collect()
            } else {
                index -= count;
                self.history_videos().cloned().collect()
            }
        } else if let Some(rows) = self.left_videos() {
            rows.cloned().collect()
        } else {
            return self.group_items(self.tab, &self.unseen_counts()).into_iter().nth(index).map(Item::Group);
        };
        Some(Item::Video(queue.get(index)?.clone(), queue))
    }

    /// Settings → Hide videos with words, lower-cased.
    pub(crate) fn hide_words(&self) -> Vec<String> {
        self.settings.hide_words.split(',').map(|w| w.trim().to_lowercase()).filter(|w| !w.is_empty()).collect()
    }

    /// Videos as lists show them (Shorts hidden when turned off).
    pub(crate) fn visible(&self, videos: &[Video]) -> Vec<Video> {
        videos.iter().filter(|v| self.settings.shorts || !v.short).cloned().collect()
    }

    /// The History tab shows its Shorts list (only while Shorts are on in Settings).
    pub(crate) fn history_shorts(&self) -> bool {
        self.settings.shorts && self.history_view == ChannelView::Shorts
    }

    /// Number of Continue watching rows currently shown (zero while collapsed).
    pub(crate) fn continue_rows(&self) -> usize {
        if self.settings.continue_collapsed { 0 } else { self.continuing().count() }
    }

    pub(crate) fn continuing(&self) -> impl Iterator<Item = &Video> {
        let shorts = self.history_shorts();
        self.history.items.iter()
            .filter(move |w| w.position > 30. && !w.finished && w.video.short == shorts && self.video_matches(&w.video))
            .take(50)
            .map(|w| &w.video)
    }

    pub(crate) fn history_videos(&self) -> impl Iterator<Item = &Video> {
        let shorts = self.history_shorts();
        let local = self.history_local();
        let history = if local { &self.history.items[..] } else { &[] };
        let remote = if local { &[][..] } else { self.yt_history.items() };
        history.iter().map(|w| &w.video).chain(remote.iter())
            .filter(move |v| v.short == shorts && self.video_matches(v))
    }

    /// A browser tab's groups in display order. Subscriptions: New uploads first, then channels
    /// with new videos, then the rest (each part A–Z).
    pub(crate) fn group_items(&self, tab: Tab, counts: &HashMap<String, usize>) -> Vec<Group> {
        let query = self.list_filter.trim().to_lowercase();
        let filtering = !query.is_empty();
        let members = (tab == Tab::Subscriptions).then(|| self.active_group()).flatten()
            .map(|group| group.channels.iter().collect::<HashSet<_>>());
        let mut g: Vec<Group> = self.browser_ref(tab).groups.items().iter().filter(|c| {
            if let (false, Tab::Playlists, Some(owner)) = (self.local_data(), tab, self.playlist_owner) {
                if (c.privacy.is_some() || matches!(c.id.as_str(), "WL" | "LL")) != (owner == Owner::Mine) {
                    return false;
                }
            }
            members.as_ref().is_none_or(|ids| ids.contains(&c.id)) && (!filtering || c.title.to_lowercase().contains(&query))
        }).cloned().collect();
        if tab == Tab::Subscriptions {
            if !counts.is_empty() {
                g.sort_by_cached_key(|g| !counts.contains_key(&g.id));
            }
            if !filtering && !self.local_data() {
                g.insert(0, Group { id: FEED_ID.into(), title: "New uploads".into(), url: ":ytsubs".into(), thumb: None, subscribers: None, privacy: None });
            }
        }
        g
    }

    pub(crate) fn set_subs_live(&mut self, live: bool, cx: &mut Context<Self>) {
        if self.subs_live != live {
            self.subs_live = live;
            self.vim_cursor = 0;
            if live {
                self.load_live(cx);
            }
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn live(id: &str) -> Video {
        serde_json::from_value(serde_json::json!({
            "id": id, "title": id, "channel_url": format!("https://www.youtube.com/channel/{id}"), "live": true
        })).unwrap()
    }

    #[test]
    fn large_live_scan_checks_feed_and_previous_hits_in_first_wave() {
        let mut subs: Vec<Group> = (0..1000).map(|i| Group {
            id: format!("UC{i}"), title: String::new(), url: String::new(), thumb: None, subscribers: None, privacy: None,
        }).collect();
        subs.push(subs[999].clone());
        let feed = [live("UC999"), live("UC998"), live("UC997"), live("UCother")];
        let group = ChannelGroup { name: "Group".into(), channels: vec!["UC999".into(), "UC998".into(), "UC900".into(), "UC901".into()] };
        let queue = live_channels(&subs, &feed, &[live("UC901")], Some(&group), &HashSet::from(["UC998".into()]));
        assert_eq!(&queue[..3], ["UC901", "UC999", "UC900"]);
        assert_eq!(queue.len(), 1000);
        let all: HashSet<_> = queue.iter().collect();
        assert!(subs.iter().all(|g| all.contains(&g.id)));
    }

    #[test]
    fn live_refresh_previews_new_streams_and_updates_existing_rows_once() {
        let mut rows = vec![live("old"), live("ongoing")];
        let mut current = live("ongoing");
        current.views = Some(42);
        let batch = [current.clone(), live("new")];
        preview_live(&mut rows, &batch);
        preview_live(&mut rows, &batch);
        assert_eq!(rows, [live("old"), current, live("new")]);
    }

    #[test]
    fn channel_tab_urls_replace_the_current_suffix() {
        assert_eq!(
            channel_url("https://www.youtube.com/@Fireship/videos", "playlists"),
            "https://www.youtube.com/@Fireship/playlists"
        );
        assert_eq!(
            channel_url("https://www.youtube.com/channel/UCabc/shorts", "about"),
            "https://www.youtube.com/channel/UCabc/about"
        );
        assert_eq!(
            channel_base_url("https://www.youtube.com/@Fireship/playlists"),
            "https://www.youtube.com/@Fireship"
        );
        assert_eq!(
            channel_base_url("https://www.youtube.com/c/streams"),
            "https://www.youtube.com/c/streams"
        );
        assert_eq!(
            channel_url("https://www.youtube.com/c/streams/videos", "about"),
            "https://www.youtube.com/c/streams/about"
        );
    }

    #[test]
    fn switching_channels_invalidates_inflight_channel_info() {
        let mut generations: HashMap<&'static str, u64> = HashMap::from([("subs.channel_playlists", 4)]);
        invalidate_fetches(&mut generations, &CHANNEL_INFO_KEYS);
        assert_eq!(generations.get("subs.channel_playlists"), Some(&5));
        assert_eq!(generations.get("subs.channel_about"), Some(&1));
    }
}
