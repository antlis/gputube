use super::*;
use std::sync::atomic::Ordering;

/// A channel page URL without query/tab suffix, lower-cased so handle case doesn't matter.
fn channel_url_key(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url.trim()).ok()?;
    let host = parsed.host_str()?.trim_start_matches("www.").trim_start_matches("m.");
    if host != "youtube.com" {
        return None;
    }
    let mut path = parsed.path().trim_end_matches('/').to_string();
    for suffix in ["/videos", "/shorts", "/streams"] {
        if let Some(stripped) = path.strip_suffix(suffix) {
            path = stripped.to_string();
            break;
        }
    }
    let path = path.trim_end_matches('/');
    if let Some(id) = path.strip_prefix("/channel/") {
        let id = id.split('/').next()?;
        return Some(format!("channel:{id}"));
    }
    (path.starts_with("/@") || path.starts_with("/c/") || path.starts_with("/user/")).then(|| path.to_lowercase())
}

/// A canonical `UC…` channel id in a `/channel/<id>` page URL.
fn canonical_id_in_url(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url.trim()).ok()?;
    let path = parsed.path().trim_end_matches('/');
    let id = path.strip_prefix("/channel/")?.split('/').next()?;
    id.starts_with("UC").then(|| id.to_string())
}

/// Whether two channel groups are the same channel, by id, normalised page URL, or a canonical
/// id in the other group's URL.
pub(crate) fn same_channel(a: &Group, b: &Group) -> bool {
    a.id == b.id
        || channel_url_key(&a.url).zip(channel_url_key(&b.url)).is_some_and(|(a, b)| a == b)
        || [(&a.id, &b.url), (&b.id, &a.url)]
            .into_iter()
            .any(|(id, url)| id.starts_with("UC") && canonical_id_in_url(url).as_deref() == Some(id.as_str()))
}

/// Drop duplicate local subscriptions, preferring a canonical `UC…` id when both are present.
pub(crate) fn dedupe_subscriptions(groups: &mut Vec<Group>) -> bool {
    let before = groups.len();
    groups.sort_by_key(|g| !g.id.starts_with("UC"));
    let mut out: Vec<Group> = Vec::with_capacity(before);
    for group in groups.drain(..) {
        if !out.iter().any(|have| same_channel(have, &group)) {
            out.push(group);
        }
    }
    out.sort_by_key(|g| g.title.to_lowercase());
    *groups = out;
    before != groups.len()
}

/// The video's channel as a browsable group, if its channel URL is known.
pub(crate) fn channel_group(v: &Video) -> Option<Group> {
    let url = v.channel_url.clone()?;
    // Used for the cache file name too, so keep it to the id or handle.
    let id = channel_of(v)
        .map(String::from)
        .unwrap_or_else(|| url.trim_end_matches('/').rsplit('/').next().unwrap_or_default().to_string());
    let title = v.channel.clone().unwrap_or_else(|| id.clone());
    Some(Group { id, title, url: format!("{}/videos", url.trim_end_matches('/')), thumb: None, subscribers: None, privacy: None })
}

/// The channel of a video as a group, using the watch page's info when the listing lacks it.
pub(crate) fn local_channel_group(v: &Video, st: Option<&VideoStatus>) -> Option<Group> {
    if let Some(id) = st.and_then(|s| s.channel_id.as_deref()).filter(|id| !id.is_empty()) {
        if let Some(mut group) = channel_group(v) {
            group.id = id.to_string();
            if let Some(st) = st {
                if let Some(name) = st.channel.as_ref().filter(|name| !name.is_empty()) {
                    group.title = name.clone();
                }
                if group.thumb.is_none() {
                    group.thumb = st.avatar.clone();
                }
            }
            return Some(group);
        }
        let st = st?;
        let title = st.channel.clone().filter(|name| !name.is_empty()).or_else(|| v.channel.clone()).unwrap_or_else(|| id.to_string());
        return Some(Group {
            id: id.to_string(),
            title,
            url: format!("https://www.youtube.com/channel/{id}/videos"),
            thumb: st.avatar.clone(),
            subscribers: None,
            privacy: None,
        });
    }
    let mut group = channel_group(v)?;
    if let Some(st) = st {
        if group.thumb.is_none() {
            group.thumb = st.avatar.clone();
        }
    }
    Some(group)
}

/// Whether `title` says one of `words` (lower-case) as a word of its own: "art" hides "Art
/// school" but not "start".
pub(crate) fn says_any(title: &str, words: &[String]) -> bool {
    if words.is_empty() { return false; }
    let title = title.to_lowercase();
    let edge = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
    words.iter().any(|w| {
        title.match_indices(w.as_str()).any(|(i, _)| {
            let (before, after) = (title[..i].chars().next_back(), title[i + w.len()..].chars().next());
            // A word that itself starts or ends with a symbol (#shorts) needs no edge there.
            (edge(before) || !w.starts_with(char::is_alphanumeric)) && (edge(after) || !w.ends_with(char::is_alphanumeric))
        })
    })
}

/// Channel id (UC…) of a video, from its channel URL.
pub(crate) fn channel_of(v: &Video) -> Option<&str> {
    v.channel_url.as_deref()?.split("/channel/").nth(1).map(|id| id.trim_end_matches('/'))
}

impl GpuTube {
    /// The playing video's channel as a local subscription group.
    pub(crate) fn current_channel_group(&self, st: Option<&VideoStatus>) -> Option<Group> {
        local_channel_group(self.current.as_ref()?, st)
    }

    /// Subscriber count saved with a matching local subscription.
    pub(crate) fn local_subscriber_count(&self, channel: &Group) -> Option<u64> {
        self.local_subs.iter().find(|g| same_channel(g, channel)).and_then(|g| g.subscribers)
    }

    /// Whether this channel is in the local subscription list.
    pub(crate) fn local_subscribed(&self, channel: &Group) -> bool {
        let canonical = self.canonical_channel_id(channel);
        self.local_subs
            .iter()
            .any(|g| same_channel(g, channel) || canonical.as_deref().is_some_and(|id| g.id == id))
    }

    /// Whether `channel` is subscribed in the active source (account or local cache).
    pub(crate) fn channel_subscribed(&self, channel: &Group) -> bool {
        if channel.id == FEED_ID {
            return true;
        }
        if self.local_data() {
            return self.local_subscribed(channel);
        }
        self.subs.groups.items().iter().any(|g| g.id == channel.id)
    }

    /// Best known canonical `UC…` id for a channel group.
    pub(crate) fn canonical_channel_id(&self, channel: &Group) -> Option<String> {
        if channel.id.starts_with("UC") {
            return Some(channel.id.clone());
        }
        if let Some(open) = self.subs.open.as_ref().filter(|open| same_channel(open, channel)) {
            if open.id.starts_with("UC") {
                return Some(open.id.clone());
            }
            if let Some(id) = self.subs.videos.items().iter().find_map(channel_of) {
                return Some(id.to_string());
            }
        }
        if let Some(current) = &self.current {
            if channel_group(current).is_some_and(|g| same_channel(&g, channel)) {
                if let Some(id) = self.current_status().and_then(|s| s.channel_id.clone()) {
                    return Some(id);
                }
            }
        }
        self.local_subs.iter().find(|g| same_channel(g, channel) && g.id.starts_with("UC")).map(|g| g.id.clone())
    }

    /// Apply a local subscription change in memory and persist it on the background writer.
    /// Only the latest edit completes visibly; a failed write restores the previous list.
    pub(crate) fn update_local_subs<R: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        mutate: impl FnOnce(&mut Vec<Group>) -> R,
        done: impl FnOnce(&mut Self, R, &mut Context<Self>) + 'static,
    ) {
        if !self.startup_local_loaded {
            self.notice = Some("Local subscriptions are still loading — try again.".into());
            cx.notify();
            return;
        }
        let generation = self.data_generation.load(Ordering::Relaxed);
        let previous = self.local_subs.clone();
        let version = self.local_subs_version.wrapping_add(1);
        self.local_subs_version = version;
        let result = mutate(&mut self.local_subs);
        self.local_subs.sort_by_key(|g| g.title.to_lowercase());
        let snapshot = self.local_subs.clone();
        let rx = store::save_data_queued("local_subscriptions", snapshot);
        if self.local_data() {
            self.subs.groups = Load::Ready(self.local_subs.clone());
        }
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
                if this.local_subs_version != version {
                    return;
                }
                match res {
                    Ok(()) => {
                        if this.local_data() {
                            this.refresh_live_after_local_change(cx);
                        }
                        if this.data_generation.load(Ordering::Relaxed) == generation {
                            done(this, result, cx);
                            cx.notify();
                        }
                    }
                    Err(e) => {
                        this.local_subs = previous;
                        let same_generation = this.data_generation.load(Ordering::Relaxed) == generation;
                        if this.local_data() {
                            this.subs.groups = Load::Ready(this.local_subs.clone());
                            this.refresh_live_after_local_change(cx);
                            cx.notify();
                        }
                        if same_generation {
                            this.notice = Some(format!("Couldn't save local subscriptions: {e}"));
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

    /// Live subscriptions are fetched per subscribed channel; reload after local subs change.
    fn refresh_live_after_local_change(&mut self, cx: &mut Context<Self>) {
        if self.local_data() && self.subs_live && self.browser_ref(Tab::Subscriptions).open.is_none() {
            self.live = Load::Idle;
            self.live_at = None;
            self.load_live(cx);
        }
    }

    /// When a channel opened from a handle URL finishes loading, use its canonical `UC…` id,
    /// and migrate a local subscription stored under that handle.
    pub(crate) fn canonicalize_open_channel(&mut self, cx: &mut Context<Self>) {
        if !self.local_data() {
            return;
        }
        let Some(open) = self.subs.open.clone() else { return };
        if open.id.starts_with("UC") {
            return;
        }
        let Some(canonical) = self.subs.videos.items().iter().find_map(channel_of).map(str::to_string) else { return };
        let mut updated = open.clone();
        updated.id = canonical.clone();
        self.subs.open = Some(updated);
        if !self.local_subs.iter().any(|g| same_channel(g, &open) && g.id != canonical) {
            return;
        }
        let old = open;
        self.update_local_subs(cx, move |groups| {
            for group in groups.iter_mut() {
                if same_channel(group, &old) {
                    group.id = canonical.clone();
                }
            }
        }, |_, (), _| {});
    }

    /// Per channel id, feed videos you haven't seen in its list or played; total under FEED_ID.
    /// One pass over the feed, so it's cheap enough to compute on every render.
    pub(crate) fn unseen_counts(&self) -> HashMap<String, usize> {
        if self.feed.items().is_empty() { return HashMap::new(); }
        let played: HashSet<&str> = self.history.items.iter().map(|w| w.video.id.as_str()).collect();
        let words = self.hide_words();
        let mut counts = HashMap::new();
        for v in self.feed.items() {
            if self.seen.ids.contains(&v.id) || played.contains(v.id.as_str()) || !self.in_active_group(v) || self.is_muted(v) || says_any(&v.title, &words) {
                continue;
            }
            *counts.entry(FEED_ID.to_string()).or_default() += 1;
            if let Some(ch) = channel_of(v) {
                *counts.entry(ch.to_string()).or_default() += 1;
            }
        }
        counts
    }

    /// Desktop notifications for feed videos of channels with the bell on, not notified yet.
    pub(crate) fn notify_uploads(&mut self) {
        if !self.startup_stores_loaded {
            return;
        }
        let words = self.hide_words();
        self.flags_version = self.flags_version.wrapping_add(1);
        let fresh: Vec<Video> = self
            .feed
            .items()
            .iter()
            .filter(|v| channel_of(v).is_some_and(|c| self.flags.notify.contains(c)))
            .filter(|v| !self.flags.notified.contains(&v.id) && !self.seen.ids.contains(&v.id))
            .filter(|v| !says_any(&v.title, &words))
            .cloned()
            .collect();
        // Forget ids that left the feed, so the set stays small.
        let in_feed: HashSet<&str> = self.feed.items().iter().map(|v| v.id.as_str()).collect();
        self.flags.notified.retain(|id| in_feed.contains(id.as_str()));
        if fresh.is_empty() {
            let _ = store::save_data("channel_flags", &self.flags);
            return;
        }
        self.flags.notified.extend(fresh.iter().map(|v| v.id.clone()));
        let _ = store::save_data("channel_flags", &self.flags);
        if !self.settings.notifications {
            return;
        }
        // A few: one each; many (e.g. after a long time closed): one summary.
        let messages: Vec<(String, String)> = if fresh.len() <= 3 {
            fresh.iter().map(|v| (v.channel.clone().unwrap_or_default(), v.title.clone())).collect()
        } else {
            let mut names: Vec<String> = fresh.iter().filter_map(|v| v.channel.clone()).collect();
            names.dedup();
            vec![(format!("{} new videos", fresh.len()), names.join(", "))]
        };
        std::thread::spawn(move || {
            for (summary, body) in messages {
                let _ = notify_rust::Notification::new().appname("GPUTube").summary(&summary).body(&body).show();
            }
        });
    }

    /// Turn mute / notify on or off for a channel.
    pub(crate) fn toggle_flag(&mut self, notify: bool, channel: &str, cx: &mut Context<Self>) {
        if !self.startup_stores_loaded {
            self.notice = Some("Channel flags are still loading — try again.".into());
            cx.notify();
            return;
        }
        self.flags_version = self.flags_version.wrapping_add(1);
        let set = if notify { &mut self.flags.notify } else { &mut self.flags.muted };
        let on = set.insert(channel.to_string());
        if !on {
            set.remove(channel);
        }
        if notify && on {
            // Only uploads from now on: what's in the feed already isn't news.
            let ids: Vec<String> = self.feed.items().iter().filter(|v| channel_of(v) == Some(channel)).map(|v| v.id.clone()).collect();
            self.flags.notified.extend(ids);
        }
        let _ = store::save_data("channel_flags", &self.flags);
        self.notice = Some(match (notify, on) {
            (true, true) => "Notifications on for this channel".into(),
            (true, false) => "Notifications off for this channel".into(),
            (false, true) => "Muted: hidden from New uploads".into(),
            (false, false) => "Unmuted".into(),
        });
        cx.notify();
    }

    pub(crate) fn is_muted(&self, v: &Video) -> bool {
        channel_of(v).is_some_and(|c| self.flags.muted.contains(c))
    }

    /// The group Subscriptions is filtered to, if any.
    pub(crate) fn active_group(&self) -> Option<&ChannelGroup> {
        let name = self.active_group.as_deref()?;
        self.groups.iter().find(|g| g.name == name)
    }

    /// Group size as the list shows it: members that are still subscriptions and match the filter.
    /// A group can hold channels you later unfollow, and `group_items` only lists subscriptions.
    pub(crate) fn group_sizes(&self) -> Vec<usize> {
        group_counts(&self.groups, self.subs.groups.items(), &self.list_filter.trim().to_lowercase())
    }

    /// Whether a feed video's channel is in the active group (always true without one).
    pub(crate) fn in_active_group(&self, v: &Video) -> bool {
        self.active_group().is_none_or(|g| channel_of(v).is_some_and(|c| g.channels.iter().any(|m| m == c)))
    }

    pub(crate) fn save_groups(&self) {
        let _ = store::save_data("groups", &self.groups);
    }

    pub(crate) fn select_group(&mut self, name: Option<String>, cx: &mut Context<Self>) {
        self.active_group = if self.active_group == name { None } else { name };
        self.confirm_delete_group = None;
        cx.notify();
    }

    pub(crate) fn toggle_membership(&mut self, group: &str, channel: &str, cx: &mut Context<Self>) {
        if let Some(g) = self.groups.iter_mut().find(|g| g.name == group) {
            match g.channels.iter().position(|c| c == channel) {
                Some(i) => {
                    g.channels.remove(i);
                }
                None => g.channels.push(channel.to_string()),
            }
            self.save_groups();
        }
        cx.notify();
    }

    pub(crate) fn delete_group(&mut self, name: String, cx: &mut Context<Self>) {
        if self.confirm_delete_group.as_deref() != Some(name.as_str()) {
            self.confirm_delete_group = Some(name);
        } else {
            self.groups.retain(|g| g.name != name);
            self.save_groups();
            self.active_group = None;
            self.confirm_delete_group = None;
        }
        cx.notify();
    }

    /// Typing a new group's name: Enter creates it (and, in a channel, adds that channel).
    pub(crate) fn new_group_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = &mut self.new_group else { return };
        match edit_text(&mut self.caret, "group", name, ev, cx) {
            Edit::Submit => {
                let name = name.trim().to_string();
                self.new_group = None;
                window.blur();
                if !name.is_empty() && !self.groups.iter().any(|g| g.name == name) {
                    let channel = self.subs.open.as_ref().filter(|g| g.id != FEED_ID).map(|g| g.id.clone());
                    self.groups.push(ChannelGroup { name: name.clone(), channels: channel.into_iter().collect() });
                    self.save_groups();
                    if self.subs.open.is_none() {
                        self.active_group = Some(name);
                    }
                }
            }
            Edit::Cancel => {
                self.new_group = None;
                window.blur();
            }
            Edit::Changed => {}
            Edit::Moved => {}
            Edit::Ignored => {}
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Subscribe to `channel`, or unsubscribe after a confirming second click.
    pub(crate) fn toggle_channel_sub(&mut self, channel: Group, subscribed: bool, cx: &mut Context<Self>) {
        if subscribed && self.confirm_unsub.as_deref() != Some(channel.id.as_str()) {
            self.confirm_unsub = Some(channel.id.clone());
            cx.notify();
            return;
        }
        self.confirm_unsub = None;
        let (id, on) = (channel.id.clone(), !subscribed);
        if self.local_data() {
            let mut target = channel.clone();
            if let Some(canonical) = self.canonical_channel_id(&target) {
                target.id = canonical;
            }
            let target_id = target.id.clone();
            let title = channel.title.clone();
            self.update_local_subs(cx, move |groups| {
                groups.retain(|g| !same_channel(g, &target));
                if on {
                    groups.push(target);
                }
            }, move |this, (), cx| {
                if let Some((_, st)) = &mut this.status {
                    if st.channel_id.as_deref() == Some(target_id.as_str()) {
                        st.subscribed = on;
                    }
                }
                this.notice = Some(format!("{} {}", if on { "Subscribed to" } else { "Unsubscribed from" }, title));
                cx.notify();
            });
            cx.notify();
            return;
        }
        self.with_account(cx, move |a| a.subscribe(&id, on), move |this, res, _| match res {
            Ok(()) => {
                if let Load::Ready(groups) | Load::Loading(groups) = &mut this.subs.groups {
                    groups.retain(|g| g.id != channel.id);
                    if on {
                        groups.push(channel.clone());
                        groups.sort_by_key(|g| g.title.to_lowercase());
                    }
                }
                store::save_list("subs", this.subs.groups.items());
                // Keep the player's subscribe button in sync if it's the same channel.
                if let Some((_, st)) = &mut this.status {
                    if st.channel_id.as_deref() == Some(channel.id.as_str()) {
                        st.subscribed = on;
                    }
                }
                this.notice = Some(format!("{} {}", if on { "Subscribed to" } else { "Unsubscribed from" }, channel.title));
            }
            Err(e) => this.notice = Some(e),
        });
        cx.notify();
    }

    /// A video without its channel (a Short from YouTube's history) gets it from its watch page:
    /// the playing one (so the channel button shows), and its rows in History.
    pub(crate) fn fill_channel(&mut self, id: &str, st: &account::VideoStatus) {
        let (Some(name), Some(channel)) = (&st.channel, &st.channel_id) else { return };
        let url = format!("https://www.youtube.com/channel/{channel}");
        let fill = |v: &mut Video| {
            if v.id == id && v.channel_url.is_none() {
                v.channel = Some(name.clone());
                v.channel_url = Some(url.clone());
            }
        };
        if let Some(v) = self.current.as_mut() {
            fill(v);
        }
        if let Load::Ready(list) | Load::Loading(list) = &mut self.yt_history {
            if list.iter().any(|v| v.id == id && v.channel_url.is_none()) {
                list.iter_mut().for_each(fill);
                store::save_list("history", list);
            }
        }
        self.history.set_channel(id, name, &url);
        self.history.save();
    }
}

/// Group members that are still subscriptions and match the list filter: what opening it shows.
fn group_counts(groups: &[ChannelGroup], subs: &[Group], filter: &str) -> Vec<usize> {
    if groups.is_empty() { return Vec::new(); }
    let mut visible = HashMap::with_capacity(subs.len());
    for sub in subs {
        if filter.is_empty() || sub.title.to_lowercase().contains(filter) {
            *visible.entry(&sub.id).or_insert(0usize) += 1;
        }
    }
    let mut seen = HashSet::new();
    groups.iter().map(|group| {
        seen.clear();
        group.channels.iter().filter(|id| seen.insert(*id)).filter_map(|id| visible.get(id)).sum()
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sub(id: &str, title: &str) -> Group {
        Group { id: id.into(), title: title.into(), url: String::new(), thumb: None, subscribers: None, privacy: None }
    }

    #[test]
    fn group_count_is_what_the_list_shows() {
        let group = ChannelGroup { name: "Games".into(), channels: vec!["UC1".into(), "UC2".into(), "UC3".into()] };
        let subs = vec![sub("UC1", "Alpha"), sub("UC3", "Gamma")];
        assert_eq!(group_counts(std::slice::from_ref(&group), &subs, ""), [2]);
        assert_eq!(group_counts(std::slice::from_ref(&group), &subs, "alpha"), [1]);
        assert_eq!(group_counts(std::slice::from_ref(&group), &subs, "beta"), [0]);
    }

    #[test]
    fn group_counts_share_the_filter_and_ignore_duplicate_members() {
        let groups = [
            ChannelGroup { name: "One".into(), channels: vec!["UC1".into(), "UC1".into(), "UC2".into()] },
            ChannelGroup { name: "Two".into(), channels: vec!["UC2".into(), "UC3".into()] },
        ];
        let subs = [sub("UC1", "Alpha"), sub("UC2", "Gamma")];
        assert_eq!(group_counts(&groups, &subs, ""), [2, 1]);
        assert_eq!(group_counts(&groups, &subs, "gam"), [1, 1]);
    }

    #[test]
    fn local_channel_group_prefers_canonical_id() {
        let video = Video {
            id: "vid".into(),
            title: "Video".into(),
            channel: Some("Handle Name".into()),
            channel_url: Some("https://www.youtube.com/@handle".into()),
            duration: None,
            short: false,
            views: None,
            watched: None,
            live: false,
        };
        let status = VideoStatus { channel_id: Some("UCxyz".into()), channel: Some("Canonical Name".into()), ..Default::default() };
        let group = local_channel_group(&video, Some(&status)).unwrap();
        assert_eq!(group.id, "UCxyz");
        assert_eq!(group.url, "https://www.youtube.com/@handle/videos");
        assert_eq!(group.title, "Canonical Name");
    }

    #[test]
    fn dedupe_keeps_canonical_subscription() {
        let mut groups = vec![
            Group { id: "@handle".into(), title: "Handle".into(), url: "https://www.youtube.com/@handle/videos".into(), thumb: None, subscribers: None, privacy: None },
            Group { id: "UCxyz".into(), title: "Canonical".into(), url: "https://www.youtube.com/@handle/videos".into(), thumb: None, subscribers: None, privacy: None },
        ];
        assert!(dedupe_subscriptions(&mut groups));
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].id, "UCxyz");
    }

    #[test]
    fn channel_urls_ignore_scheme_host_and_query() {
        let a = Group {
            id: "@Handle".into(),
            title: "Handle".into(),
            url: "http://m.youtube.com/@handle/videos?si=123".into(),
            thumb: None,
            subscribers: None,
            privacy: None,
        };
        let b = Group {
            id: "other".into(),
            title: "Handle".into(),
            url: "https://www.youtube.com/@handle/streams/".into(),
            thumb: None,
            subscribers: None,
            privacy: None,
        };
        assert!(same_channel(&a, &b));
    }

    #[test]
    fn same_channel_matches_canonical_id_in_other_url() {
        let open = Group {
            id: "UCxyz".into(),
            title: "Handle".into(),
            url: "https://www.youtube.com/@handle/videos".into(),
            thumb: None,
            subscribers: None,
            privacy: None,
        };
        let stored = Group {
            id: "@handle".into(),
            title: "Canonical".into(),
            url: "https://www.youtube.com/channel/UCxyz/videos".into(),
            thumb: None,
            subscribers: None,
            privacy: None,
        };
        assert!(same_channel(&open, &stored));
    }
}
