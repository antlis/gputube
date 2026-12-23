use super::*;

/// Most quick-jump results kept after filtering.
pub(crate) const QUICK_JUMP_LIMIT: usize = 60;

/// Commands offered by the quick-jump palette.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum JumpAction {
    Search,
    Filter,
    Cinematic,
    Shortcuts,
    Refresh,
    ToggleLeft,
    ToggleRight,
    CopyLink,
    CopyLinkTime,
    OpenInBrowser,
    WatchLater,
    SaveToPlaylist,
    ToggleQueue,
    Download,
    PlaySeparate,
    Like,
    Dislike,
}

/// What picking a quick-jump row does.
#[derive(Clone)]
pub(crate) enum JumpTarget {
    Tab(Tab),
    Channel(Group),
    Playlist(Group),
    Video { video: Video, queue: Option<Arc<[Video]>> },
    Lower(Lower),
    Settings(SettingsSection),
    Action(JumpAction),
}

/// One searchable quick-jump entry.
#[derive(Clone)]
pub(crate) struct JumpItem {
    pub(crate) key: String,
    pub(crate) icon: &'static str,
    pub(crate) title: String,
    pub(crate) detail: String,
    pub(crate) target: JumpTarget,
}

impl JumpItem {
    fn new(key: impl Into<String>, icon: &'static str, title: impl Into<String>, detail: impl Into<String>, target: JumpTarget) -> Self {
        Self { key: key.into(), icon, title: title.into(), detail: detail.into(), target }
    }
}

/// Match `query` against a title and detail line. Every whitespace-separated word must match,
/// and a title match ranks above a detail-only match.
pub(crate) fn quick_jump_score(query: &str, title: &str, detail: &str) -> Option<i32> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Some(0);
    }
    let title = title.to_lowercase();
    let detail = detail.to_lowercase();
    let mut total = 0;
    for word in query.split_whitespace() {
        let best = score_text(word, &title)
            .into_iter()
            .chain(score_text(word, &detail).map(|s| s - 1_500))
            .max()?;
        total += best;
    }
    Some(total)
}

/// Score one word against text: exact, prefix/word substring, then fuzzy subsequence.
fn score_text(query: &str, text: &str) -> Option<i32> {
    if query.is_empty() {
        return Some(0);
    }
    if text == query {
        return Some(10_000);
    }
    if let Some(pos) = text.find(query) {
        let boundary = pos == 0 || text[..pos].chars().next_back().is_some_and(|c| !c.is_alphanumeric());
        let bonus = if pos == 0 { 220 } else if boundary { 90 } else { 0 };
        return Some(6_000 + bonus - (pos.min(80) as i32) * 4);
    }
    let chars: Vec<char> = text.chars().collect();
    let wanted: Vec<char> = query.chars().collect();
    let mut qi = 0;
    let mut last: Option<usize> = None;
    let mut score = 0;
    for (i, c) in chars.iter().enumerate() {
        if qi < wanted.len() && *c == wanted[qi] {
            let boundary = i == 0 || !chars[i - 1].is_alphanumeric();
            score += 12 + if boundary { 45 } else { 0 };
            if let Some(previous) = last {
                if i == previous + 1 {
                    score += 28;
                } else {
                    score -= ((i - previous - 1).min(20) as i32) * 4;
                }
            } else if i > 0 {
                score -= (i.min(20) as i32) * 3;
            }
            last = Some(i);
            qi += 1;
            if qi == wanted.len() {
                break;
            }
        }
    }
    (qi == wanted.len()).then_some(score.clamp(1, 5_000))
}

fn push_jump(items: &mut Vec<JumpItem>, seen: &mut HashSet<String>, item: JumpItem) {
    if seen.insert(item.key.clone()) {
        items.push(item);
    }
}

fn lower_key(lower: Lower) -> (&'static str, &'static str, &'static str) {
    match lower {
        Lower::Recommended => ("recommended", "Recommended", "new"),
        Lower::Description => ("description", "Description", "chapters"),
        Lower::UpNext => ("up-next", "Up next", "queue"),
        Lower::Comments => ("comments", "Comments", "cc"),
        Lower::WatchLater => ("watch-later", "Watch later", "watch-later"),
    }
}

impl GpuTube {
    /// Ctrl+K: open (or close) the quick-jump palette. Captured before focused fields can
    /// consume the key.
    pub(crate) fn capture_shortcut(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        if k.key == "k" && (k.modifiers.control || k.modifiers.platform) && !k.modifiers.alt {
            cx.stop_propagation();
            if self.quick_jump {
                self.close_quick_jump(window, cx);
            } else {
                self.open_quick_jump(window, cx);
            }
        }
    }

    pub(crate) fn open_quick_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.quick_jump || self.welcome_visible() || self.quit_prompt || self.queue_prompt.is_some() {
            return;
        }
        // The palette is modal: close anything it would float above.
        if self.tab_overflow {
            self.close_tab_overflow();
        }
        if self.video_menu.is_some() {
            self.close_video_menu(cx);
        }
        if self.channel_menu.is_some() {
            self.close_channel_menu();
        }
        if self.playlist_menu.is_some() {
            self.close_playlist_menu();
        }
        if self.picker.is_some() {
            self.close_picker(window, cx);
        }
        self.hints = None;
        self.show_keys = false;
        self.jump_return_focus = window.focused(cx);
        self.jump_candidates = self.build_jump_candidates();
        self.jump_query.clear();
        self.caret = Caret { id: "jump", pos: 0, anchor: 0 };
        self.quick_jump = true;
        self.refresh_jump_results();
        window.focus(&self.jump_focus);
        self.sync_embed();
        cx.notify();
    }

    pub(crate) fn close_quick_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.quick_jump {
            return;
        }
        self.quick_jump = false;
        self.jump_query.clear();
        self.jump_candidates.clear();
        self.jump_results = Arc::from(Vec::<JumpItem>::new());
        self.jump_pick = 0;
        if let Some(focus) = self.jump_return_focus.take() {
            window.focus(&focus);
        } else {
            window.focus(&self.root_focus);
        }
        self.sync_embed();
        cx.notify();
    }

    /// Keys while the quick-jump field has focus: edit the query, move the selection, activate.
    pub(crate) fn quick_jump_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        let plain = !k.modifiers.control && !k.modifiers.alt && !k.modifiers.platform;
        if plain && matches!(k.key.as_str(), "down" | "up" | "tab" | "pagedown" | "pageup") {
            let step = match k.key.as_str() {
                "down" => 1,
                "up" => -1,
                "tab" if k.modifiers.shift => -1,
                "tab" => 1,
                "pagedown" => 8,
                _ => -8,
            };
            self.jump_move(step);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if k.modifiers.control && !k.modifiers.alt && !k.modifiers.platform && matches!(k.key.as_str(), "n" | "p") {
            self.jump_move(if k.key == "n" { 1 } else { -1 });
            cx.stop_propagation();
            cx.notify();
            return;
        }
        match edit_text(&mut self.caret, "jump", &mut self.jump_query, ev, cx) {
            Edit::Submit => self.activate_quick_jump_pick(window, cx),
            Edit::Cancel => self.close_quick_jump(window, cx),
            Edit::Changed => self.refresh_jump_results(),
            Edit::Moved | Edit::Ignored => {}
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn jump_move(&mut self, delta: isize) {
        let n = self.jump_results.len();
        if n == 0 {
            return;
        }
        let next = (self.jump_pick as isize + delta).rem_euclid(n as isize) as usize;
        self.jump_pick = next;
        self.jump_scroll.scroll_to_item(next, ScrollStrategy::Center);
    }

    fn refresh_jump_results(&mut self) {
        let mut scored: Vec<(i32, usize, JumpItem)> = self
            .jump_candidates
            .iter()
            .enumerate()
            .filter_map(|(i, item)| quick_jump_score(&self.jump_query, &item.title, &item.detail).map(|score| (score, i, item.clone())))
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        scored.truncate(QUICK_JUMP_LIMIT);
        self.jump_results = scored.into_iter().map(|(_, _, item)| item).collect::<Vec<_>>().into();
        self.jump_pick = 0;
        if !self.jump_results.is_empty() {
            self.jump_scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
    }

    fn build_jump_candidates(&self) -> Vec<JumpItem> {
        let mut items = Vec::new();
        let mut seen = HashSet::new();
        let auth = self.cfg.has_auth();
        for tab in self.tab_list() {
            let (label, icon) = match tab {
                Tab::Subscriptions if !auth && !self.local_data() => ("Home", "globe"),
                Tab::Subscriptions => ("Subscriptions", "subscribe"),
                Tab::Playlists => ("Playlists", "save"),
                Tab::History => ("History", "recent"),
                Tab::Downloads => ("Downloads", "download"),
                Tab::Search => ("Search", "search"),
                Tab::Settings if !auth && !self.local_data() => ("Sign in", "settings"),
                Tab::Settings => ("Settings", "settings"),
            };
            push_jump(&mut items, &mut seen, JumpItem::new(format!("tab:{tab:?}"), icon, label, "Tab", JumpTarget::Tab(tab)));
        }

        let mut channels: Vec<Group> = if self.local_data() {
            self.local_subs.clone()
        } else {
            self.subs.groups.items().to_vec()
        };
        if let Some(open) = &self.subs.open {
            channels.push(open.clone());
        }
        if let Some(video) = &self.current && let Some(channel) = local_channel_group(video, self.current_status()) {
            channels.push(channel);
        }
        for channel in channels {
            let detail = match channel.subscribers.filter(|_| self.settings.show_subs) {
                Some(n) => format!("Channel · {} subscribers", fmt_count(n)),
                None => "Channel".to_string(),
            };
            push_jump(&mut items, &mut seen, JumpItem::new(format!("channel:{}", channel.id), "user", channel.title.clone(), detail, JumpTarget::Channel(channel)));
        }

        let playlist_source = if self.local_data() {
            self.local_playlists.groups()
        } else {
            self.playlists.groups.items().to_vec()
        };
        let mut playlists = playlist_source;
        if let Some(open) = &self.playlists.open {
            playlists.push(open.clone());
        }
        for playlist in playlists {
            push_jump(&mut items, &mut seen, JumpItem::new(format!("playlist:{}", playlist.id), "save", playlist.title.clone(), "Playlist", JumpTarget::Playlist(playlist)));
        }

        for lower in self.lower_tabs() {
            let (key, label, icon) = lower_key(lower);
            push_jump(&mut items, &mut seen, JumpItem::new(format!("panel:{key}"), icon, label, "Panel", JumpTarget::Lower(lower)));
        }

        if let Some(video) = &self.current {
            push_jump(&mut items, &mut seen, JumpItem::new(
                format!("video:{}", video.id),
                "play",
                video.title.clone(),
                video_jump_detail(video),
                JumpTarget::Video { video: video.clone(), queue: None },
            ));
            let current = "Current video";
            let action = |key: &str, icon: &'static str, title: &str, action: JumpAction| JumpItem::new(
                format!("action:current:{key}"),
                icon,
                title,
                current,
                JumpTarget::Action(action),
            );
            push_jump(&mut items, &mut seen, action("copy-link", "link", "Copy link", JumpAction::CopyLink));
            push_jump(&mut items, &mut seen, action("copy-link-time", "recent", "Copy link at current time", JumpAction::CopyLinkTime));
            push_jump(&mut items, &mut seen, action("open-browser", "browser", "Open in browser", JumpAction::OpenInBrowser));
            push_jump(&mut items, &mut seen, action("watch-later", "watch-later", "Save to Watch later", JumpAction::WatchLater));
            if self.cfg.has_auth() || self.local_data() {
                push_jump(&mut items, &mut seen, action("save-playlist", "save", "Save to playlist", JumpAction::SaveToPlaylist));
            }
            let queued = self.up_next.iter().any(|v| v.id == video.id);
            push_jump(&mut items, &mut seen, action(
                "up-next",
                "queue",
                if queued { "Remove from Up next" } else { "Add to Up next" },
                JumpAction::ToggleQueue,
            ));
            let downloaded = self.library.iter().any(|s| s.video.id == video.id);
            if self.settings.download_button && !downloaded && !self.downloads.contains_key(&video.id) {
                push_jump(&mut items, &mut seen, action("download", "download", "Download", JumpAction::Download));
            }
            push_jump(&mut items, &mut seen, action("separate", "pip", "Play in separate window", JumpAction::PlaySeparate));
            if !self.local_data() && let Some(st) = self.current_status() {
                push_jump(&mut items, &mut seen, action(
                    "like",
                    if st.liked { "liked" } else { "like" },
                    if st.liked { "Remove like" } else { "Like" },
                    JumpAction::Like,
                ));
                push_jump(&mut items, &mut seen, action(
                    "dislike",
                    if st.disliked { "disliked" } else { "dislike" },
                    if st.disliked { "Remove dislike" } else { "Dislike" },
                    JumpAction::Dislike,
                ));
            }
        }
        let up_queue: Arc<[Video]> = self.up_next.clone().into();
        for video in self.up_next.iter().take(100) {
            push_jump(&mut items, &mut seen, JumpItem::new(
                format!("video:{}", video.id),
                "play",
                video.title.clone(),
                video_jump_detail(video),
                JumpTarget::Video { video: video.clone(), queue: Some(up_queue.clone()) },
            ));
        }
        let mut history: Vec<Video> = Vec::new();
        let mut seen_history = HashSet::new();
        for watched in &self.history.items {
            if seen_history.insert(watched.video.id.clone()) {
                history.push(watched.video.clone());
            }
        }
        for video in self.yt_history.items() {
            if seen_history.insert(video.id.clone()) {
                history.push(video.clone());
            }
        }
        let history_queue: Arc<[Video]> = history.iter().take(300).cloned().collect::<Vec<_>>().into();
        for video in history.iter().take(200) {
            push_jump(&mut items, &mut seen, JumpItem::new(
                format!("video:{}", video.id),
                "play",
                video.title.clone(),
                video_jump_detail(video),
                JumpTarget::Video { video: video.clone(), queue: Some(history_queue.clone()) },
            ));
        }

        for section in SettingsSection::ALL {
            push_jump(&mut items, &mut seen, JumpItem::new(
                format!("settings:{section:?}"),
                "settings",
                format!("Settings: {}", section.label()),
                "Settings",
                JumpTarget::Settings(section),
            ));
        }

        push_jump(&mut items, &mut seen, JumpItem::new("action:search", "search", "Search YouTube", "Action", JumpTarget::Action(JumpAction::Search)));
        if matches!(self.tab, Tab::Subscriptions | Tab::Playlists | Tab::History | Tab::Downloads) {
            push_jump(&mut items, &mut seen, JumpItem::new("action:filter", "sliders", "Filter this list", "Action", JumpTarget::Action(JumpAction::Filter)));
        }
        push_jump(&mut items, &mut seen, JumpItem::new(
            "action:cinematic",
            "cinematic",
            if self.cinematic { "Restore layout" } else { "Cinematic viewing mode" },
            "Action",
            JumpTarget::Action(JumpAction::Cinematic),
        ));
        push_jump(&mut items, &mut seen, JumpItem::new("action:shortcuts", "help", "Show keyboard shortcuts", "Action", JumpTarget::Action(JumpAction::Shortcuts)));
        push_jump(&mut items, &mut seen, JumpItem::new("action:refresh", "refresh", "Refresh current list", "Action", JumpTarget::Action(JumpAction::Refresh)));
        push_jump(&mut items, &mut seen, JumpItem::new(
            "action:left",
            "arrow-left",
            if self.left_collapsed { "Show left column" } else { "Hide left column" },
            "Action",
            JumpTarget::Action(JumpAction::ToggleLeft),
        ));
        push_jump(&mut items, &mut seen, JumpItem::new(
            "action:right",
            "arrow-right",
            if self.right_collapsed { "Show right column" } else { "Hide right column" },
            "Action",
            JumpTarget::Action(JumpAction::ToggleRight),
        ));
        items
    }

    fn activate_quick_jump_pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.jump_results.get(self.jump_pick).cloned() else { return };
        self.finish_jump_item(item, window, cx);
    }

    pub(crate) fn finish_jump_item(&mut self, item: JumpItem, window: &mut Window, cx: &mut Context<Self>) {
        self.jump_return_focus = None;
        self.close_quick_jump(window, cx);
        self.activate_jump_target(item.target, window, cx);
        cx.notify();
    }

    fn leave_search_for_jump(&mut self) {
        if self.searching {
            self.clear_suggestions();
            self.search_filters_open = false;
            self.searching = false;
            self.tab = self.prev_tab;
        }
    }

    fn activate_jump_target(&mut self, target: JumpTarget, window: &mut Window, cx: &mut Context<Self>) {
        match target {
            JumpTarget::Tab(tab) => self.select_tab(tab, cx),
            JumpTarget::Channel(channel) => {
                self.leave_search_for_jump();
                self.show_channel(channel, cx);
            }
            JumpTarget::Playlist(playlist) => {
                self.leave_search_for_jump();
                self.select_tab(Tab::Playlists, cx);
                self.open_group(Tab::Playlists, playlist, cx);
            }
            JumpTarget::Video { video, queue } => {
                self.leave_search_for_jump();
                self.play(video, queue, cx);
            }
            JumpTarget::Lower(lower) => {
                self.leave_search_for_jump();
                self.show_lower(lower, cx);
            }
            JumpTarget::Settings(section) => self.open_settings(section, cx),
            JumpTarget::Action(action) => match action {
                JumpAction::Search => self.open_search(window, cx),
                JumpAction::Filter => {
                    self.leave_search_for_jump();
                    if !self.focus_filter(window) {
                        self.notice = Some("This list has no filter".into());
                        cx.notify();
                    }
                }
                JumpAction::Cinematic => {
                    self.leave_search_for_jump();
                    self.toggle_cinematic_mode(window, cx);
                }
                JumpAction::Shortcuts => {
                    self.show_keys = !self.show_keys;
                    self.sync_embed();
                    cx.notify();
                }
                JumpAction::Refresh => self.load_tab(cx),
                JumpAction::ToggleLeft => self.toggle_left_collapsed(cx),
                JumpAction::ToggleRight => self.toggle_right_collapsed(cx),
                JumpAction::CopyLink => self.copy_link(cx),
                JumpAction::CopyLinkTime => self.copy_link_at_time(cx),
                JumpAction::OpenInBrowser => self.open_in_browser(cx),
                JumpAction::WatchLater => self.watch_later(cx),
                JumpAction::SaveToPlaylist => self.open_save(window, cx),
                JumpAction::ToggleQueue => {
                    if let Some(video) = self.current.clone() {
                        if self.up_next.iter().any(|v| v.id == video.id) {
                            self.dequeue(&video.id, cx);
                        } else {
                            self.enqueue(video, cx);
                        }
                    }
                }
                JumpAction::Download => {
                    if let Some(video) = self.current.clone() {
                        self.download(video, cx);
                    }
                }
                JumpAction::PlaySeparate => {
                    if let Some(video) = self.current.clone() {
                        self.play_separate(&video, cx);
                    }
                }
                JumpAction::Like => self.toggle_like(cx),
                JumpAction::Dislike => self.toggle_dislike(cx),
            },
        }
    }
}

fn video_jump_detail(video: &Video) -> String {
    let kind = if video.short { "Short" } else { "Video" };
    match &video.channel {
        Some(channel) => format!("{kind} · {channel}"),
        None => kind.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_jump_query_matches_words_and_prefers_title() {
        assert_eq!(quick_jump_score("", "Settings", "Tab"), Some(0));
        let title = quick_jump_score("appear", "Settings: Appearance", "Settings page").unwrap();
        let detail = quick_jump_score("appear", "Watch later", "Appearance").unwrap();
        assert!(title > detail);
        assert!(quick_jump_score("settings app", "Settings: Appearance", "Settings page").is_some());
        assert_eq!(quick_jump_score("zzzz", "Settings", "Appearance"), None);
    }

    #[test]
    fn quick_jump_fuzzy_ranking_prefers_prefix_and_contiguous() {
        let exact = score_text("home", "home").unwrap();
        let prefix = score_text("hom", "home").unwrap();
        let inner = score_text("hom", "show home").unwrap();
        let fuzzy = score_text("hme", "home").unwrap();
        assert!(exact > prefix);
        assert!(prefix > inner);
        assert!(inner > fuzzy);
        assert_eq!(score_text("home", "hom"), None);
    }
}
