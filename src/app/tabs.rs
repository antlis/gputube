use super::*;

/// Keep workspace memory bounded when users keep opening tabs or closing many at once.
const MAX_OPEN_TABS: usize = 16;
const MAX_CLOSED_TABS: usize = 8;

/// A snapshot of the active tab's browsing state (and the video it shows). The embedded
/// player is shared: the video snapshot is reloaded in place when a different tab is selected.
#[derive(Clone)]
pub(crate) struct TabState {
    pub(crate) tab: Tab,
    pub(crate) searching: bool,
    pub(crate) prev_tab: Tab,
    pub(crate) query: String,
    pub(crate) search_filter: yt::SearchFilter,
    pub(crate) search: Load<Video>,
    pub(crate) list_filter: String,
    pub(crate) subs: Browser,
    pub(crate) playlists: Browser,
    pub(crate) active_group: Option<String>,
    pub(crate) playlist_owner: Option<Owner>,
    pub(crate) subs_live: bool,
    pub(crate) history_view: ChannelView,
    pub(crate) lower: Lower,
    pub(crate) cycle_lower: bool,
    pub(crate) current: Option<Video>,
    pub(crate) queue: Arc<[Video]>,
    pub(crate) queue_leads_next: bool,
    pub(crate) nav: Vec<Video>,
    pub(crate) nav_pos: Option<usize>,
    pub(crate) vim_cursor: usize,
    pub(crate) vim_list: String,
    pub(crate) vim_positions: HashMap<String, usize>,
    pub(crate) vim_scroll_offset: f32,
    pub(crate) history_top: (usize, f32),
    pub(crate) continue_scroll_offset: f32,
    pub(crate) settings_section: SettingsSection,
    pub(crate) settings_filter: String,
    pub(crate) settings_highlight: Option<String>,
    pub(crate) settings_jump: Option<String>,
    pub(crate) settings_scroll_offset: f32,
    pub(crate) kb_focus: Option<GBounds<GPixels>>,
    /// Video playback position and paused state when this tab was left.
    pub(crate) position: f64,
    pub(crate) paused: bool,
}

pub(crate) struct WorkspaceTab {
    pub(crate) id: u64,
    pub(crate) state: TabState,
}

pub(crate) struct ClosedTab {
    pub(crate) state: TabState,
    pub(crate) index: usize,
}

/// A snapshot cannot keep the original in-flight fetch alive: leaving a Loading slot as Ready
/// would freeze partial items (or a stale refresh) forever. Mark it Idle so restoring the tab
/// starts the load again.
fn settled<T: Clone>(load: &Load<T>) -> Load<T> {
    match load {
        Load::Loading(_) => Load::Idle,
        other => other.clone(),
    }
}

fn snapshot_browser(browser: &Browser) -> Browser {
    Browser {
        groups: settled(&browser.groups),
        open: browser.open.clone(),
        videos: settled(&browser.videos),
        view: browser.view,
    }
}

impl GpuTube {
    /// Capture the active fields as a tab snapshot. Playback position and pause state come from
    /// the live player when it is showing this tab's video.
    pub(crate) fn capture_tab_state(&self) -> TabState {
        let history_top = self.history_list.logical_scroll_top();
        let (position, paused) = match &self.current {
            Some(video) => match self.state.as_ref().filter(|s| s.path == self.media_path(video)) {
                Some(s) => {
                    let finished = s.ended || (s.duration > 0. && s.position > s.duration - 15.);
                    ((if finished { 0. } else { s.position.max(0.) }), s.paused)
                }
                None => (self.history.position(&video.id), false),
            },
            None => (0., false),
        };
        TabState {
            tab: self.tab,
            searching: self.searching,
            prev_tab: self.prev_tab,
            query: self.query.clone(),
            search_filter: self.search_filter,
            search: settled(&self.search),
            list_filter: self.list_filter.clone(),
            subs: snapshot_browser(&self.subs),
            playlists: snapshot_browser(&self.playlists),
            active_group: self.active_group.clone(),
            playlist_owner: self.playlist_owner,
            subs_live: self.subs_live,
            history_view: self.history_view,
            lower: self.lower,
            cycle_lower: self.cycle_lower,
            current: self.current.clone(),
            queue: self.queue.clone(),
            queue_leads_next: self.queue_leads_next,
            nav: self.nav.clone(),
            nav_pos: self.nav_pos,
            vim_cursor: self.vim_cursor,
            vim_list: self.vim_list.clone(),
            vim_positions: self.vim_positions.clone(),
            vim_scroll_offset: uniform_scroll_offset(&self.vim_scroll),
            history_top: (history_top.item_ix, f32::from(history_top.offset_in_item)),
            continue_scroll_offset: uniform_scroll_offset(&self.continue_scroll),
            settings_section: self.settings_section,
            settings_filter: self.settings_filter.clone(),
            settings_highlight: self.settings_highlight.clone(),
            settings_jump: self.settings_jump.clone(),
            settings_scroll_offset: (-f32::from(self.settings_scroll.offset().y)).max(0.),
            kb_focus: self.kb_focus,
            position,
            paused,
        }
    }

    fn apply_tab_state(&mut self, state: TabState) {
        let TabState {
            tab, searching, prev_tab, query, search_filter, search, list_filter, subs, playlists,
            active_group, playlist_owner, subs_live, history_view, lower, cycle_lower, current,
            queue, queue_leads_next, nav, nav_pos, vim_cursor, vim_list, vim_positions,
            vim_scroll_offset, history_top, continue_scroll_offset, settings_section,
            settings_filter, settings_highlight, settings_jump, settings_scroll_offset, kb_focus,
            position: _, paused: _,
        } = state;
        self.tab = tab;
        self.searching = searching;
        self.prev_tab = prev_tab;
        self.query = query;
        self.search_filter = search_filter;
        self.search = search;
        self.list_filter = list_filter;
        self.subs = subs;
        self.playlists = playlists;
        self.active_group = active_group;
        self.playlist_owner = playlist_owner;
        self.subs_live = subs_live;
        self.history_view = history_view;
        self.lower = lower;
        self.cycle_lower = cycle_lower;
        self.current = current;
        self.queue = queue;
        self.queue_leads_next = queue_leads_next;
        self.nav = nav;
        self.nav_pos = nav_pos;
        self.vim_cursor = vim_cursor;
        self.vim_list = vim_list;
        self.vim_positions = vim_positions;
        self.settings_section = settings_section;
        self.settings_filter = settings_filter;
        self.settings_highlight = settings_highlight;
        self.settings_jump = settings_jump;
        self.kb_focus = kb_focus;
        self.kb_hold = false;
        self.search_filters_open = false;
        self.tab_overflow = false;
        self.tab_overflow_return = None;
        self.vim_g = false;
        self.vim_y = false;
        self.vim_w = false;
        set_uniform_scroll_offset(&self.vim_scroll, vim_scroll_offset);
        self.history_list.scroll_to(gpui::ListOffset {
            item_ix: history_top.0,
            offset_in_item: px(history_top.1),
        });
        set_uniform_scroll_offset(&self.continue_scroll, continue_scroll_offset);
        self.settings_scroll.set_offset(gpui::point(px(0.), px(-settings_scroll_offset.max(0.))));
    }

    /// Called once after construction so the active fields become the initial tab.
    pub(crate) fn init_workspace_tabs(&mut self) {
        let state = self.capture_tab_state();
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        self.tabs = vec![WorkspaceTab { id, state }];
        self.active_tab = 0;
        self.closed_tabs.clear();
    }

    /// Reset the tab workspace to one tab matching the current live fields. Used when the
    /// account/session changes, so private lists from one session cannot survive in another tab.
    pub(crate) fn reset_workspace_tabs(&mut self) {
        self.tabs.clear();
        self.closed_tabs.clear();
        let state = self.capture_tab_state();
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        self.tabs.push(WorkspaceTab { id, state });
        self.active_tab = 0;
    }

    pub(crate) fn active_workspace_tab_id(&self) -> u64 {
        self.tabs.get(self.active_tab).map_or(0, |tab| tab.id)
    }

    fn new_tab_state(&self) -> TabState {
        let tab = super::layout::startup_tab(&self.settings, self.local_data(), self.cfg.has_auth(), self.downloads_on());
        TabState {
            tab,
            searching: false,
            prev_tab: Tab::Subscriptions,
            query: String::new(),
            search_filter: yt::SearchFilter::default(),
            search: Load::Idle,
            list_filter: String::new(),
            subs: Browser::new(),
            playlists: Browser::new(),
            active_group: None,
            playlist_owner: None,
            subs_live: false,
            history_view: ChannelView::Videos,
            lower: Lower::Recommended,
            cycle_lower: false,
            current: None,
            queue: Arc::new([]),
            queue_leads_next: false,
            nav: Vec::new(),
            nav_pos: None,
            vim_cursor: 0,
            vim_list: String::new(),
            vim_positions: HashMap::new(),
            vim_scroll_offset: 0.,
            history_top: (0, 0.),
            continue_scroll_offset: 0.,
            settings_section: SettingsSection::General,
            settings_filter: String::new(),
            settings_highlight: None,
            settings_jump: None,
            settings_scroll_offset: 0.,
            kb_focus: None,
            position: 0.,
            paused: false,
        }
    }

    fn push_new_tab(&mut self, state: TabState, insert_at: Option<usize>) -> usize {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        let entry = WorkspaceTab { id, state };
        let at = insert_at.unwrap_or(self.tabs.len()).min(self.tabs.len());
        self.tabs.insert(at, entry);
        at
    }

    /// Keep the active tab's snapshot in sync before its fields are replaced.
    fn save_active_tab_state(&mut self) {
        let state = self.capture_tab_state();
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            tab.state = state;
        }
    }

    /// Clear overlays that belong to the previous tab's browsing context.
    fn close_tab_switch_overlays(&mut self) {
        self.picker = None;
        self.picker_video = None;
        self.video_menu = None;
        self.channel_menu = None;
        self.playlist_menu = None;
        self.menu_queue = None;
        self.menu_history = false;
        self.menu_playlist = None;
        self.confirm_unsub = None;
        self.confirm_delete_playlist = None;
        self.confirm_clear_watched = false;
        self.focus_return = None;
        self.text_sel = None;
        self.text_press = false;
        self.hints = None;
        self.tab_overflow = false;
        self.tab_overflow_return = None;
        self.workspace_tabs_menu = false;
        self.tabs_menu_return = None;
        self.search_filters_open = false;
    }

    pub(crate) fn open_workspace_tabs_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.workspace_tabs_menu {
            self.tabs_menu_return = self.kb_focus;
            self.kb_focus = None;
            self.workspace_tabs_menu = true;
            window.focus(&self.root_focus);
            cx.notify();
        }
    }

    pub(crate) fn close_workspace_tabs_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspace_tabs_menu || self.tabs_menu_return.is_some() {
            self.workspace_tabs_menu = false;
            self.kb_focus = self.tabs_menu_return.take();
            window.focus(&self.root_focus);
            cx.notify();
        }
    }

    /// Whether the restored tab has no list yet and should start its usual load.
    fn tab_wants_load(&self) -> bool {
        match self.tab {
            Tab::Search => !self.query.trim().is_empty() && matches!(self.search, Load::Idle | Load::Failed(_)),
            Tab::Settings | Tab::Downloads => false,
            Tab::History if self.history_local() => false,
            _ if !self.cfg.has_auth() && !self.local_data() => matches!(self.anon, Load::Idle | Load::Failed(_)),
            Tab::Subscriptions | Tab::Playlists => {
                let browser = self.browser_ref(self.tab);
                if browser.open.is_some() {
                    matches!(browser.videos, Load::Idle | Load::Failed(_))
                } else if self.local_data() {
                    matches!(browser.groups, Load::Idle)
                } else {
                    matches!(browser.groups, Load::Idle | Load::Failed(_))
                }
            }
            Tab::History => {
                !matches!(self.yt_history, Load::Loading(_)) && self.yt_history_asked.is_none_or(|t| t.elapsed() > Duration::from_secs(60))
            }
        }
    }

    fn finish_tab_activation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab_wants_load() {
            self.load_tab(cx);
        }
        if self.tab == Tab::Subscriptions && self.subs_live && self.subs.open.is_none() {
            self.load_live(cx);
        }
        // Keep the keyboard target consistent with the restored page.
        if self.searching {
            window.focus(&self.search_focus);
        } else {
            window.focus(&self.root_focus);
        }
        self.sync_embed();
        cx.notify();
    }

    /// Bring the shared embedded player in line with a restored tab. Switching to the same
    /// video syncs pause/position without reloading; a different video starts at its saved
    /// position instead of the app-wide history position.
    fn restore_tab_player(
        &mut self,
        old_id: Option<String>,
        old_channel: Option<String>,
        paused: bool,
        position: f64,
        cx: &mut Context<Self>,
    ) {
        let new_id = self.current.as_ref().map(|v| v.id.clone());
        if old_id.is_some() && old_id == new_id {
            if let Some(video) = self.current.clone() {
                let current = self
                    .state
                    .as_ref()
                    .filter(|s| s.path == self.media_path(&video))
                    .map(|s| (s.position, s.paused));
                match current {
                    Some((current_pos, current_paused)) => {
                        if current_paused != paused {
                            self.set_playback_paused(paused);
                        }
                        if !video.live && (position - current_pos).abs() > 0.5 {
                            self.seek_to(position, cx);
                        }
                    }
                    // Still loading: apply the pause flag now; the load keeps going in place.
                    None => self.set_playback_paused(paused),
                }
            }
            self.sync_embed();
            cx.notify();
            return;
        }
        self.playback_error = None;
        self.stall = None;
        self.stall_retried = None;
        self.end_retried = None;
        self.ended = None;
        self.loading = false;
        self.hide_while_loading = false;
        self.state = None;
        self.seek_target = None;
        self.link_start = None;
        match self.current.clone() {
            Some(video) => {
                if !video.live {
                    self.link_start = Some(position.max(0.));
                }
                self.start(video.clone(), paused);
                if !self.cfg.has_auth()
                    && video.channel_url != old_channel
                    && !self.settings.custom_recs
                {
                    self.load_recs(cx);
                }
            }
            None => {
                self.player.stop();
            }
        }
        self.sync_embed();
    }

    /// Switch to another workspace tab, saving and restoring its browsing page and video.
    pub(crate) fn switch_workspace_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.tabs.len() || index == self.active_tab {
            return;
        }
        if self.casting.is_some() {
            self.notice = Some("Stop casting before switching tabs".into());
            cx.notify();
            return;
        }
        self.save_active_tab_state();
        let old_id = self.current.as_ref().map(|v| v.id.clone());
        let old_channel = self.current.as_ref().and_then(|v| v.channel_url.clone());
        let placeholder = self.new_tab_state();
        let state = std::mem::replace(&mut self.tabs[index].state, placeholder);
        let (paused, position) = (state.paused, state.position);
        self.active_tab = index;
        self.close_tab_switch_overlays();
        self.apply_tab_state(state);
        self.restore_tab_player(old_id, old_channel, paused, position, cx);
        self.finish_tab_activation(window, cx);
    }

    pub(crate) fn cycle_workspace_tab(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.len() < 2 {
            return;
        }
        let next = (self.active_tab as isize + step).rem_euclid(self.tabs.len() as isize) as usize;
        self.switch_workspace_tab(next, window, cx);
    }

    pub(crate) fn switch_workspace_tab_number(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        if n > 0 && n <= self.tabs.len() {
            self.switch_workspace_tab(n - 1, window, cx);
        }
    }

    /// Open a fresh home/subscriptions tab without touching the shared playlists or Up next.
    pub(crate) fn new_workspace_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.casting.is_some() {
            self.notice = Some("Stop casting before opening a new tab".into());
            cx.notify();
            return;
        }
        if self.tabs.len() >= MAX_OPEN_TABS {
            self.notice = Some(format!("Tab limit reached ({MAX_OPEN_TABS})"));
            cx.notify();
            return;
        }
        self.save_active_tab_state();
        let old_id = self.current.as_ref().map(|v| v.id.clone());
        let old_channel = self.current.as_ref().and_then(|v| v.channel_url.clone());
        let state = self.new_tab_state();
        let placeholder = self.new_tab_state();
        let at = self.push_new_tab(placeholder, Some(self.active_tab + 1));
        self.active_tab = at;
        self.current = None;
        self.close_tab_switch_overlays();
        self.apply_tab_state(state);
        self.restore_tab_player(old_id, old_channel, false, 0., cx);
        self.finish_tab_activation(window, cx);
    }

    /// Open a video in a new tab cloned from the current browsing page. The old tab keeps its
    /// page, scroll and video; the new tab gets the selected video and the played video's queue.
    pub(crate) fn open_video_in_new_tab(
        &mut self,
        video: Video,
        queue: Option<Arc<[Video]>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.casting.is_some() {
            self.notice = Some("Stop casting before opening a new tab".into());
            cx.notify();
            return;
        }
        if self.tabs.len() >= MAX_OPEN_TABS {
            self.notice = Some(format!("Tab limit reached ({MAX_OPEN_TABS})"));
            cx.notify();
            return;
        }
        self.save_active_tab_state();
        let mut state = self.tabs[self.active_tab].state.clone();
        state.current = None;
        state.queue = queue.unwrap_or_else(|| Arc::new([]));
        state.queue_leads_next = false;
        state.nav.clear();
        state.nav_pos = None;
        state.position = 0.;
        state.paused = false;
        let placeholder = self.new_tab_state();
        let at = self.push_new_tab(placeholder, Some(self.active_tab + 1));
        self.active_tab = at;
        self.close_tab_switch_overlays();
        self.apply_tab_state(state);
        // `play` records history, updates the shared Up next and starts the shared player.
        self.playback_error = None;
        self.stall = None;
        self.stall_retried = None;
        self.end_retried = None;
        self.ended = None;
        self.loading = false;
        self.hide_while_loading = false;
        self.state = None;
        self.play(video, Some(self.queue.clone()), cx);
        self.finish_tab_activation(window, cx);
    }

    /// Close one workspace tab, choosing its neighbor when it is active. Closing the last tab
    /// leaves a fresh home tab (never an empty app).
    pub(crate) fn close_workspace_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.tabs.len() {
            return;
        }
        if index == self.active_tab && self.casting.is_some() {
            self.notice = Some("Stop casting before closing the active tab".into());
            cx.notify();
            return;
        }
        if self.tabs.len() == 1 {
            self.save_active_tab_state();
            if let Some(tab) = self.tabs.pop() {
                self.push_closed_tab(tab.state, 0);
            }
            let state = self.new_tab_state();
            let placeholder = self.new_tab_state();
            self.tabs.push(WorkspaceTab { id: self.next_tab_id, state: placeholder });
            self.next_tab_id += 1;
            self.active_tab = 0;
            let old_id = self.current.as_ref().map(|v| v.id.clone());
            let old_channel = self.current.as_ref().and_then(|v| v.channel_url.clone());
            self.close_tab_switch_overlays();
            self.current = None;
            self.apply_tab_state(state);
            self.restore_tab_player(old_id, old_channel, false, 0., cx);
            self.finish_tab_activation(window, cx);
            return;
        }
        if index == self.active_tab {
            self.save_active_tab_state();
            let old_id = self.current.as_ref().map(|v| v.id.clone());
            let old_channel = self.current.as_ref().and_then(|v| v.channel_url.clone());
            let removed = self.tabs.remove(index);
            self.push_closed_tab(removed.state, index);
            self.active_tab = index.min(self.tabs.len() - 1);
            let placeholder = self.new_tab_state();
            let state = std::mem::replace(&mut self.tabs[self.active_tab].state, placeholder);
            let (paused, position) = (state.paused, state.position);
            self.close_tab_switch_overlays();
            self.apply_tab_state(state);
            self.restore_tab_player(old_id, old_channel, paused, position, cx);
            self.finish_tab_activation(window, cx);
        } else {
            let removed = self.tabs.remove(index);
            self.push_closed_tab(removed.state, index);
            if index < self.active_tab {
                self.active_tab -= 1;
            }
            self.sync_embed();
            cx.notify();
        }
    }

    pub(crate) fn close_active_workspace_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_workspace_tab(self.active_tab, window, cx);
    }

    fn push_closed_tab(&mut self, state: TabState, index: usize) {
        self.closed_tabs.push(ClosedTab { state, index });
        if self.closed_tabs.len() > MAX_CLOSED_TABS {
            self.closed_tabs.remove(0);
        }
    }

    pub(crate) fn reopen_closed_workspace_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(closed) = self.closed_tabs.pop() else {
            self.notice = Some("No closed tabs to reopen".into());
            cx.notify();
            return;
        };
        if self.casting.is_some() {
            self.closed_tabs.push(closed);
            self.notice = Some("Stop casting before reopening a tab".into());
            cx.notify();
            return;
        }
        if self.tabs.len() >= MAX_OPEN_TABS {
            self.closed_tabs.push(closed);
            self.notice = Some(format!("Tab limit reached ({MAX_OPEN_TABS})"));
            cx.notify();
            return;
        }
        self.save_active_tab_state();
        let old_id = self.current.as_ref().map(|v| v.id.clone());
        let old_channel = self.current.as_ref().and_then(|v| v.channel_url.clone());
        let ClosedTab { state, index } = closed;
        let (paused, position) = (state.paused, state.position);
        let placeholder = self.new_tab_state();
        let at = self.push_new_tab(placeholder, Some(index));
        self.active_tab = at;
        self.close_tab_switch_overlays();
        self.apply_tab_state(state);
        self.restore_tab_player(old_id, old_channel, paused, position, cx);
        self.finish_tab_activation(window, cx);
    }

    /// Title for an inactive tab's stored snapshot.
    pub(crate) fn state_tab_title(&self, state: &TabState) -> String {
        if let Some(video) = &state.current {
            return video.title.clone();
        }
        if state.searching || state.tab == Tab::Search {
            let q = state.query.trim();
            return if q.is_empty() { "Search".into() } else { format!("Search: {q}") };
        }
        match state.tab {
            Tab::Subscriptions => state.subs.open.as_ref().map(|g| g.title.clone()).unwrap_or_else(|| {
                if self.cfg.has_auth() || self.local_data() { "Subscriptions".into() } else { "Home".into() }
            }),
            Tab::Playlists => state.playlists.open.as_ref().map(|g| g.title.clone()).unwrap_or_else(|| "Playlists".into()),
            Tab::History => "History".into(),
            Tab::Downloads => "Downloads".into(),
            Tab::Search => "Search".into(),
            Tab::Settings => "Settings".into(),
        }
    }

    /// Title for the live active tab.
    pub(crate) fn active_tab_title(&self) -> String {
        if let Some(video) = &self.current {
            return video.title.clone();
        }
        if self.searching || self.tab == Tab::Search {
            let q = self.query.trim();
            return if q.is_empty() { "Search".into() } else { format!("Search: {q}") };
        }
        match self.tab {
            Tab::Subscriptions => self.subs.open.as_ref().map(|g| g.title.clone()).unwrap_or_else(|| {
                if self.cfg.has_auth() || self.local_data() { "Subscriptions".into() } else { "Home".into() }
            }),
            Tab::Playlists => self.playlists.open.as_ref().map(|g| g.title.clone()).unwrap_or_else(|| "Playlists".into()),
            Tab::History => "History".into(),
            Tab::Downloads => "Downloads".into(),
            Tab::Search => "Search".into(),
            Tab::Settings => "Settings".into(),
        }
    }

    pub(crate) fn workspace_tab_title(&self, index: usize) -> String {
        if index == self.active_tab {
            self.active_tab_title()
        } else {
            self.tabs.get(index).map_or_else(|| "Tab".into(), |tab| self.state_tab_title(&tab.state))
        }
    }

    /// Short single-letter badge used by the compact vertical rail.
    pub(crate) fn workspace_tab_initial(title: &str) -> String {
        title
            .chars()
            .find(|c| c.is_alphanumeric())
            .map(|c| c.to_uppercase().collect())
            .unwrap_or_else(|| "•".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_initial_uses_first_alphanumeric() {
        assert_eq!(GpuTube::workspace_tab_initial("  Rust 101"), "R");
        assert_eq!(GpuTube::workspace_tab_initial("— video"), "V");
        assert_eq!(GpuTube::workspace_tab_initial(""), "•");
    }

    #[test]
    fn loading_snapshot_reloads_instead_of_freezing_partial_items() {
        let partial: Load<u8> = Load::Loading(vec![1, 2]);
        assert!(matches!(settled(&partial), Load::Idle));
        let ready: Load<u8> = Load::Ready(vec![1, 2]);
        assert!(matches!(settled(&ready), Load::Ready(items) if items == vec![1, 2]));
    }
}
