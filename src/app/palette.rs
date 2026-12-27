use super::*;
use crate::app::session::video_link_at;

/// Most quick-jump results kept after filtering.
pub(crate) const QUICK_JUMP_LIMIT: usize = 60;

/// Live quick-search results fetched per destination type.
pub(crate) const JUMP_LIVE_LIMIT: usize = 8;
/// How long a live search answer is reused without asking YouTube again.
const JUMP_LIVE_TTL: Duration = Duration::from_secs(5 * 60);
/// Local matches below this count also trigger a live search.
const JUMP_LIVE_THRESHOLD: usize = 5;

/// Commands offered by the quick-jump palette.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum JumpAction {
    Search,
    Filter,
    Cinematic,
    Autoplay,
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
    DownloadAudio,
    PlaySeparate,
    Like,
    Dislike,
    NewTab,
    CloseTab,
    ReopenTab,
    NextTab,
    PrevTab,
}

/// Quick-jump query scope, from a leading prefix: `>`, `@`, `#`, `:` or `/`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum JumpScope {
    All,
    Commands,
    Channels,
    Playlists,
    Settings,
    Search,
}

/// How often and when a quick-jump entry was used, so an empty palette can show recent
/// and frequent destinations first.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct JumpUse {
    pub key: String,
    #[serde(default)]
    pub uses: u32,
    #[serde(default)]
    pub last: u64,
}

/// What a pasted-link quick-jump row does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LinkAction {
    Open,
    Queue,
    WatchLater,
    Playlist,
    OpenBrowser,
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
    Setting { section: SettingsSection, key: String },
    Action(JumpAction),
    Search(String),
    Link { link: yt::YtLink, action: LinkAction },
    WorkspaceTab(usize),
    Header,
}

/// One searchable quick-jump entry.
#[derive(Clone)]
pub(crate) struct JumpItem {
    pub(crate) key: String,
    pub(crate) icon: &'static str,
    pub(crate) title: String,
    pub(crate) detail: String,
    pub(crate) keywords: String,
    pub(crate) aliases: &'static str,
    pub(crate) target: JumpTarget,
}

impl JumpItem {
    fn new(key: impl Into<String>, icon: &'static str, title: impl Into<String>, detail: impl Into<String>, target: JumpTarget) -> Self {
        Self { key: key.into(), icon, title: title.into(), detail: detail.into(), keywords: String::new(), aliases: "", target }
    }

    fn with_keywords(mut self, keywords: impl Into<String>) -> Self {
        self.keywords = keywords.into();
        self
    }

    fn with_aliases(mut self, aliases: &'static str) -> Self {
        self.aliases = aliases;
        self
    }

    fn header(key: &str, title: impl Into<String>) -> Self {
        Self {
            key: format!("header:{key}"),
            icon: "",
            title: title.into(),
            detail: String::new(),
            keywords: String::new(),
            aliases: "",
            target: JumpTarget::Header,
        }
    }

    pub(crate) fn is_header(&self) -> bool {
        matches!(self.target, JumpTarget::Header)
    }
}

fn jump_live_query(scope: JumpScope, text: &str, local_count: usize, is_link: bool) -> Option<String> {
    let query = text.trim();
    if query.chars().count() < 2 {
        return None;
    }
    let eligible = match scope {
        JumpScope::Search => true,
        JumpScope::All | JumpScope::Channels | JumpScope::Playlists => {
            !is_link && local_count < JUMP_LIVE_THRESHOLD
        }
        JumpScope::Commands | JumpScope::Settings => false,
    };
    eligible.then(|| query.to_lowercase())
}

fn live_jump_sections(
    scope: JumpScope,
    bundle: &yt::SearchBundle,
    seen: &mut HashSet<String>,
    show_subs: bool,
) -> Vec<JumpItem> {
    let mut out = Vec::new();
    let group = |key: &str, title: &str, items: Vec<JumpItem>, out: &mut Vec<JumpItem>| {
        if items.is_empty() {
            return;
        }
        out.push(JumpItem::header(key, title));
        out.extend(items);
    };
    let channels = if matches!(scope, JumpScope::All | JumpScope::Channels | JumpScope::Search) {
        bundle
            .channels
            .iter()
            .filter_map(|channel| {
                let key = format!("channel:{}", channel.id);
                if !seen.insert(key.clone()) {
                    return None;
                }
                let detail = match channel.subscribers.filter(|_| show_subs) {
                    Some(n) => format!("Channel · {} subscribers", fmt_count(n)),
                    None => "Channel".to_string(),
                };
                Some(JumpItem::new(key, "user", channel.title.clone(), detail, JumpTarget::Channel(channel.clone())))
            })
            .collect()
    } else {
        Vec::new()
    };
    group("live-channels", "Channels", channels, &mut out);

    let videos = if matches!(scope, JumpScope::All | JumpScope::Search) {
        let queue: Arc<[Video]> = bundle.videos.clone().into();
        bundle
            .videos
            .iter()
            .filter_map(|video| {
                let key = format!("video:{}", video.id);
                if !seen.insert(key.clone()) {
                    return None;
                }
                Some(JumpItem::new(
                    key,
                    "play",
                    video.title.clone(),
                    video_jump_detail(video),
                    JumpTarget::Video { video: video.clone(), queue: Some(queue.clone()) },
                ))
            })
            .collect()
    } else {
        Vec::new()
    };
    group("live-videos", "Videos", videos, &mut out);

    let playlists = if matches!(scope, JumpScope::All | JumpScope::Playlists | JumpScope::Search) {
        bundle
            .playlists
            .iter()
            .filter_map(|playlist| {
                let key = format!("playlist:{}", playlist.id);
                if !seen.insert(key.clone()) {
                    return None;
                }
                Some(JumpItem::new(key, "save", playlist.title.clone(), "Playlist", JumpTarget::Playlist(playlist.clone())))
            })
            .collect()
    } else {
        Vec::new()
    };
    group("live-playlists", "Playlists", playlists, &mut out);
    out
}

/// Split a leading scope prefix from the rest of a quick-jump query.
pub(crate) fn quick_jump_scope(query: &str) -> (JumpScope, &str) {
    let q = query.trim_start();
    let Some(prefix) = q.chars().next() else {
        return (JumpScope::All, q);
    };
    let scope = match prefix {
        '>' => JumpScope::Commands,
        '@' => JumpScope::Channels,
        '#' => JumpScope::Playlists,
        ':' => JumpScope::Settings,
        '/' => JumpScope::Search,
        _ => return (JumpScope::All, q),
    };
    (scope, q[prefix.len_utf8()..].trim_start())
}

fn jump_item_in_scope(item: &JumpItem, scope: JumpScope) -> bool {
    match scope {
        JumpScope::All => true,
        JumpScope::Commands => matches!(item.target, JumpTarget::Action(_)),
        JumpScope::Channels => matches!(item.target, JumpTarget::Channel(_)),
        JumpScope::Playlists => matches!(item.target, JumpTarget::Playlist(_)),
        JumpScope::Settings => matches!(item.target, JumpTarget::Settings(_) | JumpTarget::Setting { .. }),
        JumpScope::Search => false,
    }
}

fn jump_search_items(query: &str) -> Vec<JumpItem> {
    let q = query.trim();
    let title = if q.is_empty() {
        "Search YouTube".to_string()
    } else {
        format!("Search YouTube for “{q}”")
    };
    let detail = if q.is_empty() { "Open search" } else { "Press Enter to search" };
    vec![JumpItem::new("action:search", "search", title, detail, JumpTarget::Search(q.to_string()))]
}

/// Alias matches rank above title matches; otherwise use the usual fuzzy score.
pub(crate) fn quick_jump_score_item(query: &str, item: &JumpItem) -> Option<i32> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Some(0);
    }
    if item.aliases.split_whitespace().any(|alias| alias == q) {
        return Some(10_500);
    }
    quick_jump_score_query(&q, &item.title, &item.detail, &item.keywords)
}

fn jump_recency_bucket(entry: &JumpUse, now: u64) -> u64 {
    const DAY: u64 = 24 * 60 * 60;
    let age = now.saturating_sub(entry.last);
    if age < 3 * DAY {
        4
    } else if age < 7 * DAY {
        3
    } else if age < 30 * DAY {
        2
    } else {
        1
    }
}

fn jump_frecency(entry: &JumpUse, now: u64) -> u64 {
    jump_recency_bucket(entry, now) * 25 + u64::from(entry.uses.min(50))
}

/// Recent/frequent entries in display order (most useful first).
pub(crate) fn jump_recent_order(entries: &[JumpUse], now: u64) -> Vec<String> {
    let mut ordered: Vec<&JumpUse> = entries.iter().collect();
    ordered.sort_by(|a, b| {
        jump_frecency(b, now)
            .cmp(&jump_frecency(a, now))
            .then_with(|| b.last.cmp(&a.last))
            .then_with(|| a.key.cmp(&b.key))
    });
    ordered.into_iter().map(|entry| entry.key.clone()).collect()
}

fn unix_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Match `query` against a title and detail line. Every whitespace-separated word must match,
/// and a title match ranks above a detail-only match.
pub(crate) fn quick_jump_score_query(query: &str, title: &str, detail: &str, keywords: &str) -> Option<i32> {
    if keywords.is_empty() {
        return quick_jump_score(query, title, detail);
    }
    quick_jump_score(query, title, &format!("{detail} {keywords}"))
}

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

/// A YouTube link pasted into the quick-jump field: full URLs and `yt:<id>` / `id:<id>`.
/// Bare 11-character ids are accepted when they contain a digit, uppercase or `_`/`-`, so
/// ordinary words are not mistaken for ids.
pub(crate) fn quick_jump_link(query: &str) -> Option<yt::YtLink> {
    let query = query.trim();
    if query.is_empty() {
        return None;
    }
    if let Some(link) = yt::parse_link(query) {
        return Some(link);
    }
    let (id, explicit) = if let Some(rest) = query.strip_prefix("yt:").or_else(|| query.strip_prefix("id:")) {
        (rest.trim(), true)
    } else {
        (query, false)
    };
    if id.len() != 11 || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
        return None;
    }
    if !explicit && !id.bytes().any(|b| b.is_ascii_digit() || b.is_ascii_uppercase() || b == b'_' || b == b'-') {
        return None;
    }
    Some(yt::YtLink::Video(yt::VideoLink { id: id.to_string(), start: None }))
}

pub(crate) fn link_jump_items(link: &yt::YtLink) -> Vec<JumpItem> {
    let item = |key: &str, icon: &'static str, title: &str, detail: &str, action: LinkAction| {
        JumpItem::new(
            format!("link:{key}"),
            icon,
            title,
            detail,
            JumpTarget::Link { link: link.clone(), action },
        )
    };
    match link {
        yt::YtLink::Video(video) => {
            let detail = match video.start {
                Some(start) => format!("YouTube video · starts at {}", fmt_duration(start)),
                None => "YouTube video".into(),
            };
            vec![
                item("video:open", "play", "Open video link", &detail, LinkAction::Open),
                item("video:queue", "queue", "Add linked video to Up next", "Linked video", LinkAction::Queue),
                item("video:watch-later", "watch-later", "Save linked video to Watch later", "Linked video", LinkAction::WatchLater),
                item("video:playlist", "save", "Save linked video to a playlist…", "Linked video", LinkAction::Playlist),
                item("video:browser", "browser", "Open link in browser", &detail, LinkAction::OpenBrowser),
            ]
        }
        yt::YtLink::Channel { .. } => vec![
            item("channel:open", "user", "Open channel link", "YouTube channel", LinkAction::Open),
            item("channel:browser", "browser", "Open link in browser", "YouTube channel", LinkAction::OpenBrowser),
        ],
        yt::YtLink::Playlist(id) => {
            let detail = format!("YouTube playlist · {id}");
            vec![
                item("playlist:open", "save", "Open playlist link", &detail, LinkAction::Open),
                item("playlist:browser", "browser", "Open link in browser", &detail, LinkAction::OpenBrowser),
            ]
        }
    }
}

fn link_url(link: &yt::YtLink) -> String {
    match link {
        yt::YtLink::Video(video) => video_link_at(&video.id, video.start.unwrap_or(0.).round() as u64),
        yt::YtLink::Channel { url } => url.clone(),
        yt::YtLink::Playlist(id) => format!("https://www.youtube.com/playlist?list={id}"),
    }
}

impl GpuTube {
    /// Ctrl+K: open (or close) the quick-jump palette. Captured before focused fields can
    /// consume the key.
    pub(crate) fn capture_shortcut(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        crate::backend::startup::first_keyboard_input();
        if self.download_confirm_open() {
            return;
        }
        let k = &ev.keystroke;
        if k.key == "k" && (k.modifiers.control || k.modifiers.platform) && !k.modifiers.alt {
            cx.stop_propagation();
            if self.quick_jump {
                self.close_quick_jump(window, cx);
            } else {
                self.open_quick_jump(window, cx);
            }
            return;
        }
        // Workspace tab keys reach the app even from focused search/filter fields.
        if !self.quick_jump
            && self.picker.is_none()
            && !self.workspace_tabs_menu
            && !self.show_keys
            && self.queue_prompt.is_none()
            && !self.quit_prompt
            && !self.welcome_visible()
            && self.hints.is_none()
            && self.video_menu.is_none()
            && self.channel_menu.is_none()
            && self.playlist_menu.is_none()
            && !self.tab_overflow
            && !self.search_filters_open
            && self.confirm_unsub.is_none()
            && self.confirm_delete_playlist.is_none()
            && !self.download_confirm_open()
            && self.confirm_delete_group.is_none()
            && !self.confirm_clear_watched
            && !self.editing_groups
            && self.new_group.is_none()
            && self.playlist_edit.is_none()
            && !(self.device_login.starting || self.device_login.code.is_some())
            && !matches!(self.connect, Connect::Running(_))
            && !matches!(self.data_import, DataImportState::Preview { .. })
            && (k.modifiers.control || k.modifiers.platform)
            && !k.modifiers.alt
        {
            let shift = k.modifiers.shift;
            if k.key.eq_ignore_ascii_case("t") {
                if shift {
                    self.reopen_closed_workspace_tab(window, cx);
                } else {
                    self.new_workspace_tab(window, cx);
                }
                cx.stop_propagation();
            } else if k.key.eq_ignore_ascii_case("w") && (shift || !self.settings.vim) {
                self.close_active_workspace_tab(window, cx);
                cx.stop_propagation();
            } else if k.key == "tab" {
                self.cycle_workspace_tab(if shift { -1 } else { 1 }, window, cx);
                cx.stop_propagation();
            } else if let Ok(n @ 1..=9) = k.key.parse::<usize>() {
                self.switch_workspace_tab_number(n, window, cx);
                cx.stop_propagation();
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
        self.refresh_jump_results(cx, false);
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
        self.cancel_jump_live();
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
            Edit::Changed => self.refresh_jump_results(cx, false),
            Edit::Moved | Edit::Ignored => {}
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn jump_move(&mut self, delta: isize) {
        let n = self.jump_results.len();
        if n == 0 || !self.jump_results.iter().any(|item| !item.is_header()) {
            return;
        }
        let mut next = self.jump_pick as isize;
        for _ in 0..n {
            next = (next + delta).rem_euclid(n as isize);
            let index = next as usize;
            if !self.jump_results[index].is_header() {
                self.jump_pick = index;
                self.jump_scroll.scroll_to_item(index, ScrollStrategy::Center);
                return;
            }
        }
    }

    fn refresh_jump_results(&mut self, cx: &mut Context<Self>, keep_pick: bool) {
        let previous_key = keep_pick
            .then(|| {
                self.jump_results
                    .get(self.jump_pick)
                    .filter(|item| !item.is_header())
                    .map(|item| item.key.clone())
            })
            .flatten();
        let (scope, text) = quick_jump_scope(&self.jump_query);
        let link_items = if scope == JumpScope::All && self.settings.quick_jump_links {
            quick_jump_link(&self.jump_query).map(|link| link_jump_items(&link)).unwrap_or_default()
        } else {
            Vec::new()
        };
        let recent_rank: HashMap<String, usize> = if text.is_empty() {
            let now = unix_seconds();
            jump_recent_order(&self.jump_recent, now)
                .into_iter()
                .enumerate()
                .map(|(rank, key)| (key, rank))
                .collect()
        } else {
            HashMap::new()
        };
        let remaining = QUICK_JUMP_LIMIT.saturating_sub(link_items.len());
        let mut scored: Vec<(i32, usize, JumpItem)> = if scope == JumpScope::Search {
            Vec::new()
        } else {
            self.jump_candidates
                .iter()
                .enumerate()
                .filter(|(_, item)| jump_item_in_scope(item, scope))
                .filter_map(|(i, item)| {
                    if text.is_empty() {
                        let boost = recent_rank
                            .get(&item.key)
                            .map(|rank| 1_000_000 - (*rank as i32) * 100)
                            .unwrap_or(0);
                        Some((boost, i, item.clone()))
                    } else {
                        quick_jump_score_item(text, item).map(|score| (score, i, item.clone()))
                    }
                })
                .collect()
        };
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        scored.truncate(remaining);
        let mut results = link_items;
        if scope == JumpScope::Search {
            results.extend(jump_search_items(text));
        } else {
            results.extend(scored.into_iter().map(|(_, _, item)| item));
        }
        let local_count = results.len();
        let is_link = quick_jump_link(&self.jump_query).is_some();
        let live_key = self
            .settings
            .quick_jump_live
            .then(|| jump_live_query(scope, text, local_count, is_link))
            .flatten();
        if let Some(key) = live_key {
            self.ensure_jump_live(&key, cx);
            if self.jump_live_query == key {
                let mut seen: HashSet<String> = results.iter().map(|item| item.key.clone()).collect();
                if let Some(bundle) = self.jump_live_results.clone() {
                    let before = results.len();
                    let sections = live_jump_sections(scope, &bundle, &mut seen, self.settings.show_subs);
                    if !sections.is_empty() {
                        results.extend(sections);
                    } else if matches!(scope, JumpScope::Search) || before == 0 {
                        results.push(JumpItem::header("live-empty", "No YouTube results"));
                    }
                } else if self.jump_live_loading {
                    results.push(JumpItem::header("live-loading", "Searching YouTube…"));
                } else if let Some(error) = &self.jump_live_error {
                    results.push(JumpItem::header("live-error", format!("YouTube search failed: {error}")));
                }
            }
        } else {
            self.cancel_jump_live();
        }
        results.truncate(QUICK_JUMP_LIMIT);
        let had_previous = previous_key.is_some();
        self.jump_pick = previous_key
            .and_then(|key| results.iter().position(|item| !item.is_header() && item.key == key))
            .or_else(|| results.iter().position(|item| !item.is_header()))
            .unwrap_or(0);
        self.jump_results = results.into();
        if !self.jump_results.is_empty() {
            if keep_pick && had_previous {
                self.jump_scroll.scroll_to_item(self.jump_pick, ScrollStrategy::Center);
            } else {
                self.jump_scroll.scroll_to_item(0, ScrollStrategy::Top);
            }
        }
    }

    pub(crate) fn cancel_jump_live(&mut self) {
        self.jump_live_generation = self.jump_live_generation.wrapping_add(1);
        self.jump_live_query.clear();
        self.jump_live_loading = false;
        self.jump_live_error = None;
        self.jump_live_results = None;
    }

    fn ensure_jump_live(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.jump_live_query == key {
            return;
        }
        if let Some((at, bundle)) = self.jump_live_cache.get(key) {
            if at.elapsed() < JUMP_LIVE_TTL {
                self.jump_live_generation = self.jump_live_generation.wrapping_add(1);
                self.jump_live_query = key.to_string();
                self.jump_live_loading = false;
                self.jump_live_error = None;
                self.jump_live_results = Some(bundle.clone());
                return;
            }
            self.jump_live_cache.remove(key);
        }
        self.jump_live_generation = self.jump_live_generation.wrapping_add(1);
        let generation = self.jump_live_generation;
        self.jump_live_query = key.to_string();
        self.jump_live_loading = true;
        self.jump_live_error = None;
        self.jump_live_results = None;
        let query = key.to_string();
        let cfg = self.cfg.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(180)).await;
            let live = this
                .update(cx, |this, _| {
                    this.quick_jump && this.jump_live_generation == generation && this.jump_live_query == query
                })
                .unwrap_or(false);
            if !live {
                return;
            }
            let q = query.clone();
            let res = blocking::unblock(move || yt::search_live(&cfg, &q, JUMP_LIVE_LIMIT)).await;
            this.update(cx, |this, cx| {
                if this.jump_live_generation != generation || this.jump_live_query != query {
                    return;
                }
                this.jump_live_loading = false;
                match res {
                    Ok(bundle) => {
                        if this.jump_live_cache.len() >= 32
                            && let Some(oldest) = this
                                .jump_live_cache
                                .iter()
                                .min_by(|a, b| a.1.0.cmp(&b.1.0))
                                .map(|(key, _)| key.clone())
                        {
                            this.jump_live_cache.remove(&oldest);
                        }
                        this.jump_live_cache.insert(query.clone(), (Instant::now(), bundle.clone()));
                        this.jump_live_results = Some(bundle);
                        this.jump_live_error = None;
                    }
                    Err(error) => {
                        this.jump_live_results = None;
                        this.jump_live_error = Some(error);
                    }
                }
                if this.quick_jump {
                    this.refresh_jump_results(cx, true);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn build_jump_candidates(&self) -> Vec<JumpItem> {
        let mut items = Vec::new();
        let mut seen = HashSet::new();
        let auth = self.cfg.has_auth();
        if self.settings.quick_jump_tabs {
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
                let aliases = match tab {
                    Tab::Subscriptions => "subs",
                    Tab::Playlists => "pl",
                    Tab::History => "hist",
                    Tab::Downloads => "dl",
                    Tab::Search => "srch",
                    Tab::Settings => "set",
                };
                push_jump(&mut items, &mut seen, JumpItem::new(format!("tab:{tab:?}"), icon, label, "Tab", JumpTarget::Tab(tab)).with_aliases(aliases));
            }
        }

        if self.settings.quick_jump_tabs && self.tabs.len() > 1 {
            for (index, tab) in self.tabs.iter().enumerate() {
                let title = self.workspace_tab_title(index);
                let detail = if index == self.active_tab { "Open tab · current" } else { "Open tab" };
                let icon = if index == self.active_tab { "check" } else { "cinematic" };
                push_jump(&mut items, &mut seen, JumpItem::new(format!("workspace-tab:{}", tab.id), icon, title, detail, JumpTarget::WorkspaceTab(index)));
            }
        }

        if self.settings.quick_jump_channels {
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
        }

        if self.settings.quick_jump_playlists {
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
        }

        if self.settings.quick_jump_panels {
            for lower in self.lower_tabs() {
                let (key, label, icon) = lower_key(lower);
                let aliases = match lower {
                    Lower::WatchLater => "wtl",
                    Lower::Recommended => "rec",
                    Lower::Description => "desc",
                    Lower::Comments => "cmt",
                    Lower::UpNext => "q",
                };
                push_jump(&mut items, &mut seen, JumpItem::new(format!("panel:{key}"), icon, label, "Panel", JumpTarget::Lower(lower)).with_aliases(aliases));
            }
        }

        if self.settings.quick_jump_videos && let Some(video) = &self.current {
            push_jump(&mut items, &mut seen, JumpItem::new(
                format!("video:{}", video.id),
                "play",
                video.title.clone(),
                video_jump_detail(video),
                JumpTarget::Video { video: video.clone(), queue: None },
            ));
        }
        if self.settings.quick_jump_actions && let Some(video) = &self.current {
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
            if self.settings.download_button {
                if !self.is_downloaded_kind(&video.id, DownloadKind::Video)
                    && !self.downloads.is_busy_or_done(&video.id, DownloadKind::Video)
                {
                    push_jump(&mut items, &mut seen, action("download", "download", "Download", JumpAction::Download));
                }
                if !self.is_downloaded_kind(&video.id, DownloadKind::Audio)
                    && !self.downloads.is_busy_or_done(&video.id, DownloadKind::Audio)
                {
                    push_jump(&mut items, &mut seen, action("download-audio", "music", "Download audio only", JumpAction::DownloadAudio));
                }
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
        if self.settings.quick_jump_videos {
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
        }

        if self.settings.quick_jump_settings {
            for section in SettingsSection::ALL {
                let aliases = match section {
                    SettingsSection::Appearance => "app",
                    _ => "",
                };
                push_jump(&mut items, &mut seen, JumpItem::new(
                    format!("settings:{section:?}"),
                    "settings",
                    format!("Settings: {}", section.label()),
                    "Settings",
                    JumpTarget::Settings(section),
                ).with_aliases(aliases));
            }
            let has_account = self.cfg.has_auth() || self.local_data();
            for entry in setting_jump_entries(&self.settings, has_account, self.local_data()) {
                push_jump(&mut items, &mut seen, JumpItem::new(
                    format!("setting:{}", entry.key),
                    "settings",
                    entry.title,
                    format!("Settings · {}", entry.section.label()),
                    JumpTarget::Setting { section: entry.section, key: entry.key },
                ).with_keywords(entry.hint));
            }
        }

        if self.settings.quick_jump_commands {
            push_jump(&mut items, &mut seen, JumpItem::new("action:search", "search", "Search YouTube", "Action", JumpTarget::Action(JumpAction::Search)));
            push_jump(&mut items, &mut seen, JumpItem::new("action:new-tab", "add", "New workspace tab", "Action", JumpTarget::Action(JumpAction::NewTab)).with_aliases("nt"));
            push_jump(&mut items, &mut seen, JumpItem::new("action:close-tab", "close", "Close workspace tab", "Action", JumpTarget::Action(JumpAction::CloseTab)).with_aliases("ct"));
            push_jump(&mut items, &mut seen, JumpItem::new("action:reopen-tab", "recent", "Reopen closed workspace tab", "Action", JumpTarget::Action(JumpAction::ReopenTab)).with_aliases("rt"));
            push_jump(&mut items, &mut seen, JumpItem::new("action:next-tab", "chevron-right", "Next workspace tab", "Action", JumpTarget::Action(JumpAction::NextTab)));
            push_jump(&mut items, &mut seen, JumpItem::new("action:prev-tab", "chevron-left", "Previous workspace tab", "Action", JumpTarget::Action(JumpAction::PrevTab)));
            if matches!(self.tab, Tab::Subscriptions | Tab::Playlists | Tab::History | Tab::Downloads) {
                push_jump(&mut items, &mut seen, JumpItem::new("action:filter", "sliders", "Filter this list", "Action", JumpTarget::Action(JumpAction::Filter)));
            }
            push_jump(&mut items, &mut seen, JumpItem::new(
                "action:cinematic",
                "cinematic",
                if self.cinematic { "Restore layout" } else { "Cinematic viewing mode" },
                "Action",
                JumpTarget::Action(JumpAction::Cinematic),
            ).with_aliases("cy"));
            push_jump(&mut items, &mut seen, JumpItem::new(
                "action:autoplay",
                "play",
                if self.settings.autoplay { "Turn autoplay off" } else { "Turn autoplay on" },
                "Action",
                JumpTarget::Action(JumpAction::Autoplay),
            ).with_keywords("toggle autoplay autoplay next").with_aliases("ap"));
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
        }
        items
    }

    fn activate_quick_jump_pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.jump_results.get(self.jump_pick).cloned() else { return };
        self.finish_jump_item(item, window, cx);
    }

    pub(crate) fn finish_jump_item(&mut self, item: JumpItem, window: &mut Window, cx: &mut Context<Self>) {
        if item.is_header() {
            return;
        }
        self.record_jump_use(&item.key);
        self.jump_return_focus = None;
        self.close_quick_jump(window, cx);
        self.activate_jump_target(item.target, window, cx);
        cx.notify();
    }

    fn record_jump_use(&mut self, key: &str) {
        let uses = self
            .jump_recent
            .iter()
            .find(|entry| entry.key == key)
            .map_or(1, |entry| entry.uses.saturating_add(1).min(999));
        self.jump_recent.retain(|entry| entry.key != key);
        self.jump_recent.insert(0, JumpUse { key: key.to_string(), uses, last: unix_seconds() });
        self.jump_recent.truncate(60);
        let _ = store::save_data("quick_jump_recent", &self.jump_recent);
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
            JumpTarget::WorkspaceTab(index) => self.switch_workspace_tab(index, window, cx),
            JumpTarget::Lower(lower) => {
                self.leave_search_for_jump();
                self.show_lower(lower, cx);
            }
            JumpTarget::Settings(section) => self.open_settings(section, cx),
            JumpTarget::Setting { section, key } => {
                self.jump_to_setting(section, key, cx);
                window.focus(&self.root_focus);
            }
            JumpTarget::Header => {}
            JumpTarget::Search(query) => {
                self.leave_search_for_jump();
                self.query = query;
                self.open_search(window, cx);
                if !self.query.trim().is_empty() {
                    self.run_search(cx);
                }
            }
            JumpTarget::Link { link, action } => {
                self.leave_search_for_jump();
                match action {
                    LinkAction::Open => self.open_link(link, cx),
                    LinkAction::OpenBrowser => {
                        let url = link_url(&link);
                        self.open_url(&url, cx);
                    }
                    LinkAction::Queue | LinkAction::WatchLater | LinkAction::Playlist => {
                        let yt::YtLink::Video(video) = link else { return };
                        let progress = match action {
                            LinkAction::Queue => "Looking up the linked video for Up next…",
                            LinkAction::WatchLater => "Looking up the linked video for Watch later…",
                            _ => "Looking up the linked video for a playlist…",
                        };
                        self.resolve_link_video(video, progress, window, cx, move |this, video, window, cx| {
                            match action {
                                LinkAction::Queue => this.enqueue(video, cx),
                                LinkAction::WatchLater => this.add_to_watch_later(video, cx),
                                _ => {
                                    if this.picker.is_none()
                                        && this.video_menu.is_none()
                                        && this.queue_prompt.is_none()
                                        && !this.quick_jump
                                    {
                                        this.open_save_for(video, window, cx);
                                    }
                                }
                            }
                        });
                    }
                }
            }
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
                JumpAction::Autoplay => self.toggle_autoplay(cx),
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
                JumpAction::DownloadAudio => {
                    if let Some(video) = self.current.clone() {
                        self.download_audio(video, cx);
                    }
                }
                JumpAction::PlaySeparate => {
                    if let Some(video) = self.current.clone() {
                        self.play_separate(&video, cx);
                    }
                }
                JumpAction::Like => self.toggle_like(cx),
                JumpAction::Dislike => self.toggle_dislike(cx),
                JumpAction::NewTab => self.new_workspace_tab(window, cx),
                JumpAction::CloseTab => self.close_active_workspace_tab(window, cx),
                JumpAction::ReopenTab => self.reopen_closed_workspace_tab(window, cx),
                JumpAction::NextTab => self.cycle_workspace_tab(1, window, cx),
                JumpAction::PrevTab => self.cycle_workspace_tab(-1, window, cx),
            },
        }
    }

    /// Resolve a pasted video link's metadata before queueing or saving it.
    fn resolve_link_video(
        &mut self,
        link: yt::VideoLink,
        progress: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, Video, &mut Window, &mut Context<Self>) + 'static,
    ) {
        self.notice = Some(progress.into());
        let (cfg, id) = (self.cfg.clone(), link.id.clone());
        let format = player::format_at(&self.settings, self.settings.quality_override.get(&id).copied());
        let task = blocking::unblock(move || {
            if let Some(video) = prefetch::resolve_link(&id, &format) {
                return Ok(video);
            }
            yt::video(&cfg, &id)
        });
        cx.spawn_in(window, async move |this, cx| {
            let res = task.await;
            this.update_in(cx, |this, window, cx| {
                match res {
                    Ok(video) => {
                        this.notice = None;
                        done(this, video, window, cx);
                        cx.notify();
                    }
                    Err(e) => {
                        this.notice = Some(format!("Couldn't open the link: {e}"));
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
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

    #[test]
    fn quick_jump_recognizes_pasted_links_and_explicit_ids() {
        assert!(matches!(
            quick_jump_link("https://youtu.be/dQw4w9WgXcQ?t=42"),
            Some(yt::YtLink::Video(video)) if video.id == "dQw4w9WgXcQ" && video.start == Some(42.)
        ));
        assert!(matches!(
            quick_jump_link("yt:dQw4w9WgXcQ"),
            Some(yt::YtLink::Video(video)) if video.id == "dQw4w9WgXcQ"
        ));
        assert!(matches!(
            quick_jump_link("dQw4w9WgXcQ"),
            Some(yt::YtLink::Video(video)) if video.id == "dQw4w9WgXcQ"
        ));
        assert!(matches!(
            quick_jump_link("https://www.youtube.com/playlist?list=PLgputubetest1"),
            Some(yt::YtLink::Playlist(id)) if id == "PLgputubetest1"
        ));
        assert!(matches!(
            quick_jump_link("https://www.youtube.com/@mkbhd"),
            Some(yt::YtLink::Channel { url }) if url == "https://www.youtube.com/@mkbhd"
        ));
        assert!(quick_jump_link("recommended").is_none());
        assert!(quick_jump_link("ssssssssssss").is_none());
    }

    #[test]
    fn pasted_links_offer_kind_appropriate_actions() {
        let video = quick_jump_link("https://youtu.be/dQw4w9WgXcQ?t=42").unwrap();
        let items = link_jump_items(&video);
        assert_eq!(items.len(), 5);
        assert!(items[0].detail.contains("starts at"));
        assert!(matches!(items[0].target, JumpTarget::Link { action: LinkAction::Open, .. }));
        assert!(matches!(items[1].target, JumpTarget::Link { action: LinkAction::Queue, .. }));
        assert!(matches!(items[2].target, JumpTarget::Link { action: LinkAction::WatchLater, .. }));
        assert!(matches!(items[3].target, JumpTarget::Link { action: LinkAction::Playlist, .. }));
        assert!(matches!(items[4].target, JumpTarget::Link { action: LinkAction::OpenBrowser, .. }));
        assert_eq!(link_url(&video), "https://youtu.be/dQw4w9WgXcQ?t=42");

        let playlist = quick_jump_link("https://www.youtube.com/playlist?list=PLgputubetest1").unwrap();
        let items = link_jump_items(&playlist);
        assert_eq!(items.len(), 2);
        assert!(items.iter().all(|item| matches!(item.target, JumpTarget::Link { .. })));
    }

    #[test]
    fn quick_jump_scopes_strip_prefixes_and_filter_candidate_kinds() {
        assert_eq!(quick_jump_scope(""), (JumpScope::All, ""));
        assert_eq!(quick_jump_scope("  @ channel a"), (JumpScope::Channels, "channel a"));
        assert_eq!(quick_jump_scope("#queue playlist"), (JumpScope::Playlists, "queue playlist"));
        assert_eq!(quick_jump_scope(":app"), (JumpScope::Settings, "app"));
        assert_eq!(quick_jump_scope(">cy"), (JumpScope::Commands, "cy"));
        assert_eq!(quick_jump_scope("/rust video"), (JumpScope::Search, "rust video"));

        let group = Group {
            id: "id".into(),
            title: "Channel".into(),
            url: "url".into(),
            thumb: None,
            subscribers: None,
            privacy: None,
        };
        let channel = JumpItem::new("channel:id", "user", "Channel", "Channel", JumpTarget::Channel(group.clone()));
        let playlist = JumpItem::new("playlist:id", "save", "Playlist", "Playlist", JumpTarget::Playlist(group));
        let setting = JumpItem::new("settings:Appearance", "settings", "Settings: Appearance", "Settings", JumpTarget::Settings(SettingsSection::Appearance));
        let action = JumpItem::new("action:cinematic", "cinematic", "Cinematic", "Action", JumpTarget::Action(JumpAction::Cinematic));
        assert!(jump_item_in_scope(&channel, JumpScope::Channels));
        assert!(!jump_item_in_scope(&channel, JumpScope::Playlists));
        assert!(jump_item_in_scope(&playlist, JumpScope::Playlists));
        assert!(jump_item_in_scope(&setting, JumpScope::Settings));
        assert!(jump_item_in_scope(&action, JumpScope::Commands));
        assert!(!jump_item_in_scope(&action, JumpScope::Settings));

        let search = jump_search_items("rust video");
        assert_eq!(search.len(), 1);
        assert!(matches!(&search[0].target, JumpTarget::Search(q) if q == "rust video"));
    }

    #[test]
    fn quick_jump_aliases_rank_above_fuzzy_matches() {
        let appearance = JumpItem::new(
            "settings:Appearance", "settings", "Settings: Appearance", "Settings",
            JumpTarget::Settings(SettingsSection::Appearance),
        ).with_aliases("app");
        let other = JumpItem::new(
            "tab:Search", "search", "Search", "Tab", JumpTarget::Action(JumpAction::Search),
        );
        assert_eq!(quick_jump_score_item("app", &appearance), Some(10_500));
        assert!(quick_jump_score_item("app", &other).is_none());
    }

    #[test]
    fn live_search_triggers_for_thin_local_matches_and_slash_scope() {
        assert_eq!(jump_live_query(JumpScope::Search, "rust", 99, false), Some("rust".into()));
        assert_eq!(jump_live_query(JumpScope::All, "rust", 4, false), Some("rust".into()));
        assert_eq!(jump_live_query(JumpScope::All, "rust", 5, false), None);
        assert_eq!(jump_live_query(JumpScope::All, "r", 0, false), None);
        assert_eq!(jump_live_query(JumpScope::All, "rust", 0, true), None);
        assert_eq!(jump_live_query(JumpScope::Channels, " Rust ", 0, false), Some("rust".into()));
        assert_eq!(jump_live_query(JumpScope::Commands, "rust", 0, false), None);
    }

    #[test]
    fn live_search_groups_channels_videos_playlists_and_dedupes() {
        let group = |id: &str, title: &str| Group {
            id: id.into(),
            title: title.into(),
            url: format!("https://www.youtube.com/{id}"),
            thumb: None,
            subscribers: None,
            privacy: None,
        };
        let video = Video {
            id: "vid12345678".into(),
            title: "Live Video".into(),
            channel: Some("Live Channel".into()),
            channel_url: None,
            duration: Some(60.0),
            short: false,
            views: Some(10),
            watched: None,
            live: false,
        };
        let bundle = yt::SearchBundle {
            channels: vec![group("UC1", "Live Channel")],
            videos: vec![video],
            playlists: vec![group("PL1", "Live Playlist")],
        };
        let mut seen = HashSet::new();
        let items = live_jump_sections(JumpScope::All, &bundle, &mut seen, false);
        assert_eq!(
            items.iter().map(|item| item.title.as_str()).collect::<Vec<_>>(),
            vec!["Channels", "Live Channel", "Videos", "Live Video", "Playlists", "Live Playlist"]
        );
        assert!(items[0].is_header());
        assert!(!items[1].is_header());
        assert!(matches!(&items[3].target, JumpTarget::Video { queue: Some(queue), .. } if queue.len() == 1));

        let mut seen = HashSet::from(["channel:UC1".to_string()]);
        assert!(live_jump_sections(JumpScope::Channels, &bundle, &mut seen, false).is_empty());
        let mut seen = HashSet::new();
        let playlists = live_jump_sections(JumpScope::Playlists, &bundle, &mut seen, false);
        assert_eq!(
            playlists.iter().map(|item| item.title.as_str()).collect::<Vec<_>>(),
            vec!["Playlists", "Live Playlist"]
        );
    }

    #[test]
    fn quick_jump_recent_orders_by_frecency() {
        const DAY: u64 = 24 * 60 * 60;
        const NOW: u64 = 100 * DAY;
        let entries = vec![
            JumpUse { key: "old-frequent".into(), uses: 20, last: NOW - 100 * DAY },
            JumpUse { key: "recent".into(), uses: 1, last: NOW - 60 },
            JumpUse { key: "recent-more".into(), uses: 4, last: NOW - 120 },
        ];
        let order = jump_recent_order(&entries, NOW);
        assert_eq!(order, vec!["recent-more".to_string(), "recent".to_string(), "old-frequent".to_string()]);
    }
}
