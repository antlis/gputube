use super::*;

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
    pub(crate) vim_top: usize,
    pub(crate) history_top: (usize, f32),
    pub(crate) continue_top: usize,
    pub(crate) settings_section: SettingsSection,
    pub(crate) settings_filter: String,
    pub(crate) settings_highlight: Option<String>,
    pub(crate) settings_jump: Option<String>,
    pub(crate) settings_top: usize,
    pub(crate) kb_focus: Option<GBounds<GPixels>>,
    /// Whether this tab's video was paused when it was left.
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

fn settled<T: Clone>(load: &Load<T>) -> Load<T> {
    match load {
        Load::Loading(items) if !items.is_empty() => Load::Ready(items.clone()),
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
    /// Capture the active fields as a tab snapshot. `paused` is derived from the live player.
    pub(crate) fn capture_tab_state(&self) -> TabState {
        let row_h = video_row_h(self.settings.compact_rows);
        let vim_top = scroll_window(&self.vim_scroll, row_h, 600.).0;
        let history_top = self.history_list.logical_scroll_top();
        let continue_top = scroll_window(&self.continue_scroll, row_h, self.settings.continue_height).0;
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
            vim_top,
            history_top: (history_top.item_ix, f32::from(history_top.offset_in_item)),
            continue_top,
            settings_section: self.settings_section,
            settings_filter: self.settings_filter.clone(),
            settings_highlight: self.settings_highlight.clone(),
            settings_jump: self.settings_jump.clone(),
            settings_top: self.settings_scroll.top_item(),
            kb_focus: self.kb_focus,
            paused: self.current.is_some() && self.state.as_ref().is_some_and(|s| s.paused),
        }
    }

    fn apply_tab_state(&mut self, state: &TabState) {
        self.tab = state.tab;
        self.searching = state.searching;
        self.prev_tab = state.prev_tab;
        self.query = state.query.clone();
        self.search_filter = state.search_filter;
        self.search = state.search.clone();
        self.list_filter = state.list_filter.clone();
        self.subs = state.subs.clone();
        self.playlists = state.playlists.clone();
        self.active_group = state.active_group.clone();
        self.playlist_owner = state.playlist_owner;
        self.subs_live = state.subs_live;
        self.history_view = state.history_view;
        self.lower = state.lower;
        self.cycle_lower = state.cycle_lower;
        self.current = state.current.clone();
        self.queue = state.queue.clone();
        self.queue_leads_next = state.queue_leads_next;
        self.nav = state.nav.clone();
        self.nav_pos = state.nav_pos;
        self.vim_cursor = state.vim_cursor;
        self.vim_list = state.vim_list.clone();
        self.vim_positions = state.vim_positions.clone();
        self.settings_section = state.settings_section;
        self.settings_filter = state.settings_filter.clone();
        self.settings_highlight = state.settings_highlight.clone();
        self.settings_jump = state.settings_jump.clone();
        self.kb_focus = state.kb_focus;
        self.kb_hold = false;
        self.search_filters_open = false;
        self.tab_overflow = false;
        self.tab_overflow_return = None;
        self.vim_g = false;
        self.vim_y = false;
        self.vim_w = false;
        self.vim_scroll.scroll_to_item(state.vim_top, ScrollStrategy::Top);
        self.history_list.scroll_to(gpui::ListOffset {
            item_ix: state.history_top.0,
            offset_in_item: px(state.history_top.1),
        });
        self.continue_scroll.scroll_to_item(state.continue_top, ScrollStrategy::Top);
        self.settings_scroll.scroll_to_item(state.settings_top);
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
            vim_top: 0,
            history_top: (0, 0.),
            continue_top: 0,
            settings_section: SettingsSection::General,
            settings_filter: String::new(),
            settings_highlight: None,
            settings_jump: None,
            settings_top: 0,
            kb_focus: None,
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
            _ => matches!(self.browser_ref(self.tab).groups, Load::Idle | Load::Failed(_)),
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
    /// video leaves playback alone; a different video starts at its saved position.
    fn restore_tab_player(&mut self, old_id: Option<String>, old_channel: Option<String>, paused: bool, cx: &mut Context<Self>) {
        let new_id = self.current.as_ref().map(|v| v.id.clone());
        if old_id.is_some() && old_id == new_id {
            self.sync_embed();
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
        self.active_tab = index;
        let state = self.tabs[index].state.clone();
        let paused = state.paused;
        self.close_tab_switch_overlays();
        self.apply_tab_state(&state);
        self.restore_tab_player(old_id, old_channel, paused, cx);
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
        self.save_active_tab_state();
        let old_id = self.current.as_ref().map(|v| v.id.clone());
        let old_channel = self.current.as_ref().and_then(|v| v.channel_url.clone());
        let state = self.new_tab_state();
        let at = self.push_new_tab(state.clone(), Some(self.active_tab + 1));
        self.active_tab = at;
        self.current = None;
        self.close_tab_switch_overlays();
        self.apply_tab_state(&state);
        self.restore_tab_player(old_id, old_channel, false, cx);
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
        self.save_active_tab_state();
        let mut state = self.tabs[self.active_tab].state.clone();
        state.current = None;
        state.queue = queue.unwrap_or_else(|| Arc::new([]));
        state.queue_leads_next = false;
        state.nav.clear();
        state.nav_pos = None;
        state.paused = false;
        let at = self.push_new_tab(state.clone(), Some(self.active_tab + 1));
        self.active_tab = at;
        self.close_tab_switch_overlays();
        self.apply_tab_state(&state);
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
            self.tabs.push(WorkspaceTab { id: self.next_tab_id, state: state.clone() });
            self.next_tab_id += 1;
            self.active_tab = 0;
            let old_id = self.current.as_ref().map(|v| v.id.clone());
            let old_channel = self.current.as_ref().and_then(|v| v.channel_url.clone());
            self.close_tab_switch_overlays();
            self.current = None;
            self.apply_tab_state(&state);
            self.restore_tab_player(old_id, old_channel, false, cx);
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
            let state = self.tabs[self.active_tab].state.clone();
            let paused = state.paused;
            self.close_tab_switch_overlays();
            self.apply_tab_state(&state);
            self.restore_tab_player(old_id, old_channel, paused, cx);
            self.finish_tab_activation(window, cx);
        } else {
            let removed = self.tabs.remove(index);
            self.push_closed_tab(removed.state, index);
            if index < self.active_tab {
                self.active_tab -= 1;
            }
            cx.notify();
        }
    }

    pub(crate) fn close_active_workspace_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_workspace_tab(self.active_tab, window, cx);
    }

    fn push_closed_tab(&mut self, state: TabState, index: usize) {
        self.closed_tabs.push(ClosedTab { state, index });
        if self.closed_tabs.len() > 12 {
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
        self.save_active_tab_state();
        let old_id = self.current.as_ref().map(|v| v.id.clone());
        let old_channel = self.current.as_ref().and_then(|v| v.channel_url.clone());
        let paused = closed.state.paused;
        let at = self.push_new_tab(closed.state.clone(), Some(closed.index));
        self.active_tab = at;
        self.close_tab_switch_overlays();
        self.apply_tab_state(&closed.state);
        self.restore_tab_player(old_id, old_channel, paused, cx);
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
}
