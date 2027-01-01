use super::*;
use std::sync::atomic::Ordering;

pub(crate) const ACCENT_LABEL: &str = "Accent color";
pub(crate) const ACCENT_HINT: &str = "accent color switches highlights progress seek bar theme appearance";

/// Route the app's connections as Settings → Network says (see backend/proxy.rs).
pub(crate) fn apply_network(s: &Settings) -> Result<(), String> {
    let route = match s.connection.as_str() {
        "bypass" => proxy::Route::Bypass(match s.bypass_method.as_str() {
            "both" => proxy::Split::Both,
            "tcp" => proxy::Split::Tcp,
            _ => proxy::Split::Tls,
        }),
        "proxy" if s.proxy.trim().is_empty() => return Ok(proxy::set_route(proxy::Route::Direct)),
        "proxy" => match proxy::parse_upstream(&s.proxy) {
            Ok(up) => proxy::Route::Upstream(up),
            Err(e) => {
                proxy::set_route(proxy::Route::Direct);
                return Err(format!("Proxy address: {e}"));
            }
        },
        _ => proxy::Route::Direct,
    };
    proxy::set_route(route);
    Ok(())
}

pub(crate) fn option_page(table: &str, label: &str) -> Option<SettingsSection> {
    use SettingsSection::*;
    match table {
        "SHOW" => match label {
            "Subscriptions" | "Playlists" | "History" | "Tab counters" | "Shorts" | "Startup tab" => Some(General),
            "Recommendations" => Some(Recommendations),
            "Local only" | "Hide videos with words" => Some(Advanced),
            "Chapters" | "Description" | "Transcript" | "Comments" | "Watch later tab" => Some(Browsing),
            "Downloads tab" => Some(Downloads),
            "Compact video rows" | "Window buttons" | "Light theme" | "Accent color" | "Reduce motion" | "Animations"
            | "Scrollbars" | "Tab position" | "Vertical tabs" | "Column layout" => Some(Appearance),
            "Vim mode" => Some(Shortcuts),
            _ => None,
        },
        "PLAYER BUTTONS" => Some(Controls),
        "PLAYER" | "SUBTITLES" => Some(Playback),
        "NOTIFICATIONS" => Some(Notifications),
        "VIDEO INFO" => Some(Browsing),
        "DEARROW" => Some(Advanced),
        "RECOMMENDATIONS" => Some(Recommendations),
        "QUICK JUMP" => Some(QuickJump),
        _ => None,
    }
}

pub(crate) fn text_page(label: &str) -> Option<SettingsSection> {
    use SettingsSection::*;
    match label {
        "Topics" => Some(Recommendations),
        "Cast command" => Some(Controls),
        "Subtitle language" | "Extra mpv options" => Some(Playback),
        "Download folder" => Some(Downloads),
        "Hide videos with words" | "Proxy address" => Some(Advanced),
        _ => None,
    }
}

pub(crate) fn toggle_setting_key(table: &str, label: &str) -> String {
    format!("toggle:{table}:{label}")
}

pub(crate) fn choice_setting_key(label: &str) -> String {
    format!("choice:{label}")
}

pub(crate) fn text_setting_key(label: &str) -> String {
    format!("field:{label}")
}

pub(crate) fn segment_setting_key(label: &str) -> String {
    format!("segments:{label}")
}

/// Row in Settings → Appearance that Settings search and Ctrl+K can jump to.
pub(crate) struct SettingJump {
    pub key: String,
    pub title: &'static str,
    pub hint: &'static str,
    pub section: SettingsSection,
}

/// Every visible individual Settings control, in page order.
pub(crate) fn setting_jump_entries(settings: &Settings, has_account: bool, local: bool) -> Vec<SettingJump> {
    use SettingsSection::*;
    let mut entries = Vec::new();
    let mut push = |key: String, title: &'static str, hint: &'static str, section: SettingsSection| {
        entries.push(SettingJump { key, title, hint, section });
    };
    for (table, toggles) in [
        ("SHOW", &TOGGLES[..]),
        ("QUICK JUMP", &QUICK_JUMP_TOGGLES[..]),
        ("PLAYER BUTTONS", &BUTTON_TOGGLES[..]),
        ("PLAYER", &PLAYER_TOGGLES[..]),
        ("SUBTITLES", &SUB_TOGGLES[..]),
        ("NOTIFICATIONS", &NOTIFY_TOGGLES[..]),
        ("VIDEO INFO", &INFO_TOGGLES[..]),
        ("DEARROW", &DEARROW_TOGGLES[..]),
    ] {
        for &(label, hint, _) in toggles {
            let Some(page) = option_page(table, label) else { continue };
            if !has_account && ACCOUNT_ONLY.contains(&label) {
                continue;
            }
            if local && matches!(label, "Like" | "Dislike") {
                continue;
            }
            push(toggle_setting_key(table, label), label, hint, page);
        }
    }
    if settings.recommendations && settings.custom_recs {
        for &(label, hint, _) in REC_TOGGLES {
            push(toggle_setting_key("RECOMMENDATIONS", label), label, hint, Recommendations);
        }
    }
    for &(label, hint, _) in &TEXT_FIELDS {
        let Some(page) = text_page(label) else { continue };
        let visible = match label {
            "Topics" => settings.recommendations && settings.custom_recs,
            "Proxy address" => settings.connection == "proxy",
            _ => true,
        };
        if visible {
            push(text_setting_key(label), label, hint, page);
        }
    }
    for (label, hint, page, visible) in [
        (ACCENT_LABEL, ACCENT_HINT, Appearance, true),
        ("Startup tab", "startup default tab left menu first tab launch open recommended subscriptions playlists history downloads watch later up next", General, true),
        ("Column layout", "column layout columns position swap left right video player menu tabs list order", Appearance, true),
        ("Tab position", "tabs strip horizontal vertical top bottom left right sidebar hidden hide off", Appearance, true),
        ("Vertical tabs", "sidebar rail icons expanded reveal on hover", Appearance, true),
        ("Scrollbars", "hidden on hover always visible", Appearance, true),
        ("Source", "source youtube default home feed custom topics interests disabled", Recommendations, true),
        ("mpv source", "player direct native sabr streaming experimental", Playback, true),
        ("Video rendering", video_rendering::SEARCH, Playback, true),
        ("Max quality", "resolution 1080p 720p 1440p 2160p", Playback, true),
        ("Default speed", "playback speed default", Playback, true),
        ("Subtitle size", "subtitles captions text size", Playback, true),
        ("Check every", "notifications minutes interval", Notifications, settings.notifications),
        ("Connection", "network proxy bypass blocked slowdown russia tor byedpi vpn", Advanced, true),
        ("Method", "bypass split tls tcp", Advanced, settings.connection == "bypass"),
        ("Preset", "proxy tor byedpi preset", Advanced, settings.connection == "proxy"),
    ] {
        if visible {
            push(choice_setting_key(label), label, hint, page);
        }
    }
    if settings.sponsorblock {
        push(
            segment_setting_key("SponsorBlock segments"),
            "SponsorBlock segments",
            "sponsor ads skip categories self-promotion intro outro filler",
            Playback,
        );
    }
    push(
        "action:connect-youtube".into(),
        "Connect YouTube",
        "account login logged in sign in with google tv device code switch account add account browser connect cookies cookies.txt",
        Account,
    );
    push(
        "action:import-data".into(),
        "Import data",
        "Import subscriptions playlists history FreeTube YouTube Takeout NewPipe OPML local",
        Account,
    );
    if settings.connection != "direct" {
        push(
            "action:network-test".into(),
            "Test connection",
            "network proxy bypass connection test",
            Advanced,
        );
    }
    entries
}

impl GpuTube {
    /// Open Settings on a specific subpage, clearing any previous Settings search.
    pub(crate) fn open_settings(&mut self, section: SettingsSection, cx: &mut Context<Self>) {
        self.settings_filter.clear();
        self.settings_highlight = None;
        self.settings_jump = None;
        self.settings_section = section;
        self.select_tab(Tab::Settings, cx);
    }

    /// Open Settings and scroll to / highlight one individual row.
    pub(crate) fn jump_to_setting(&mut self, section: SettingsSection, key: String, cx: &mut Context<Self>) {
        self.open_settings(section, cx);
        self.settings_highlight = Some(key.clone());
        self.settings_jump = Some(key);
        cx.notify();
        if self.settings_scroll.bounds().size.height <= px(0.) {
            // The tracked scroll area gets its bounds during its first layout; notify one
            // more time after that so the row index can be scrolled immediately.
            cx.spawn(async move |this, cx| {
                for _ in 0..12 {
                    cx.background_executor().timer(Duration::from_millis(16)).await;
                    let done = this
                        .update(cx, |this, cx| {
                            if this.settings_jump.is_none() {
                                return true;
                            }
                            cx.notify();
                            false
                        })
                        .unwrap_or(true);
                    if done {
                        break;
                    }
                }
            })
            .detach();
        }
    }

    pub(crate) fn toggle(&mut self, field: fn(&mut Settings) -> &mut bool, cx: &mut Context<Self>) {
        let was_local = self.local_data();
        let mix = self.settings.mix_topics;
        let on = field(&mut self.settings);
        *on = !*on;
        self.settings.continue_height = self.settings.continue_height.max(crate::ui::video_row_h(self.settings.compact_rows));
        self.settings.save();
        if mix != self.settings.mix_topics {
            self.reset_recs(cx);
            return;
        }
        LIGHT.store(self.settings.light_theme, std::sync::atomic::Ordering::Relaxed);
        set_accent(self.settings.accent_color);
        if self.settings.recommendations && matches!(self.recs, Load::Idle) {
            self.load_recs(cx);
        }
        let tabs = self.tab_list();
        if !tabs.contains(&self.tab) && !self.searching {
            self.select_tab(tabs[0], cx);
        }
        if was_local != self.local_data() {
            self.switch_local_data(cx);
        }
        self.apply_player_settings(cx);
    }

    pub(crate) fn set_accent_color(&mut self, color: store::AccentColor, cx: &mut Context<Self>) {
        if self.settings.accent_color == color {
            return;
        }
        self.settings.accent_color = color;
        store::save_settings_queued(self.settings.clone());
        set_accent(color);
        self.player.set_accent(&crate::backend::accent::accent_ass(color, self.settings.light_theme));
        cx.notify();
    }

    /// Local only changed: drop account lists (and ignore their in-flight fetches), then load
    /// the lists of the source that is now selected.
    pub(crate) fn switch_local_data(&mut self, cx: &mut Context<Self>) {
        self.data_generation.fetch_add(1, Ordering::Relaxed);
        for key in ["subs", "subs.videos", "subs.live", "subs.channel_playlists", "subs.channel_about", "feed", "playlists", "playlists.videos", "history", "watch-later"] {
            *self.generations.entry(key).or_insert(0) += 1;
        }
        self.subs.groups = Load::Idle;
        self.subs.videos = Load::Idle;
        self.subs.open = None;
        self.playlists.groups = Load::Idle;
        self.playlists.videos = Load::Idle;
        self.playlists.open = None;
        self.feed = Load::Idle;
        self.live = Load::Idle;
        self.live_at = None;
        self.watch_later = Load::Idle;
        self.yt_history = Load::Idle;
        self.yt_history_next = None;
        self.yt_history_asked = None;
        self.recs_next = None;
        self.recs_more.clear();
        self.recs_more_requested = false;
        self.rec_chips.clear();
        self.rec_chip = None;
        self.status = None;
        self.status_requested = None;
        self.status_failed = None;
        *self.generations.entry("status").or_default() += 1;
        self.playlist_owner = None;
        self.picker = None;
        self.picker_side = false;
        self.focus_return = None;
        self.tab_overflow = false;
        self.tab_overflow_return = None;
        self.save_editable = None;
        self.picker_video = None;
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
        if self.local_data() {
            self.load_local_subs(cx);
            self.refresh_local_playlists();
        }
        let tabs = self.tab_list();
        if !tabs.contains(&self.tab) {
            self.tab = tabs[0];
        }
        self.load_tab(cx);
        if !self.local_data() && self.cfg.has_auth() && self.settings.subscriptions && matches!(self.feed, Load::Idle) {
            self.fetch(cx, "feed", |s| &mut s.feed, Some("feed".into()), |cfg, on| yt::feed(cfg, on));
        }
        cx.notify();
    }

    fn refresh_network(&mut self) -> Result<(), String> {
        let previous = prefetch::generation();
        let network = apply_network(&self.settings);
        if previous != prefetch::generation() {
            self.prefetch_queue.clear();
            self.prefetched.clear();
        }
        network
    }

    /// Apply player settings to the running video now: speed directly; anything else that
    /// changes the backend or its options reloads the current video at the same position.
    pub(crate) fn apply_player_settings(&mut self, cx: &mut Context<Self>) {
        self.apply_player_settings_with_source(false, cx);
    }

    pub(crate) fn apply_player_settings_with_source(&mut self, source_changed: bool, cx: &mut Context<Self>) {
        if let Err(e) = self.refresh_network() {
            self.notice = Some(e);
        }
        let paused = self.state.as_ref().is_none_or(|s| s.paused);
        let changed = self.player.config_changed(&self.cfg, &self.settings, self.pip);
        self.player.set_speed(self.settings.speed);
        self.player.set_autoplay(self.settings.autoplay);
        self.player.set_accent(&crate::backend::accent::accent_ass(self.settings.accent_color, self.settings.light_theme));
        let reload_source = source_changed && self.casting.is_none();
        if (changed || reload_source) && self.current.is_some() {
            let paused = if reload_source {
                // A manual source change is a fresh attempt. A failed player
                // has no state and must not restart paused at zero.
                self.stall_retried = None;
                self.end_retried = None;
                let active = self.state.as_ref().filter(|s| s.playing && !s.idle && !s.ended);
                if let Some(s) = active {
                    self.link_start = Some(s.position);
                }
                active.is_some_and(|s| s.paused)
            } else {
                paused
            };
            let video = self.current.clone().unwrap();
            self.start(video, paused);
        }
        self.sync_embed();
        cx.notify();
    }

    /// Settings → Network → Test connection: one request to YouTube the way the app sends them.
    pub(crate) fn test_connection(&mut self, cx: &mut Context<Self>) {
        // Use what's in the field even if it was never left with Enter/Esc: the route only
        // switches then, so testing right after pasting reported the previous proxy instead.
        if let Err(e) = self.refresh_network() {
            self.net_test = Some(format!("Doesn't work: {e}"));
            cx.notify();
            return;
        }
        self.net_test = Some("Testing…".into());
        let through_proxy = proxy::url().is_some();
        let task = blocking::unblock(move || {
            let start = Instant::now();
            // First whether the proxy gets through at all, with its reason when it doesn't (the
            // HTTP client only knows "Proxy failed to connect").
            if through_proxy {
                if let Err(e) = proxy::check("www.youtube.com") {
                    return (Err(e), start.elapsed());
                }
            }
            let res = http::agent_with_timeout(Duration::from_secs(12)).get("https://www.youtube.com/generate_204").call();
            // The proxy says why in its answer's status line ("502 1.2.3.4:443: timed out").
            let res = res.map(drop).map_err(|e| match e {
                ureq::Error::Status(code, resp) => format!("{code} {}", resp.status_text()),
                e if e.to_string().contains("timed out") => "no answer within 12 s".to_string(),
                e => e.to_string(),
            });
            (res, start.elapsed())
        });
        cx.spawn(async move |this, cx| {
            let (res, took) = task.await;
            this.update(cx, |this, cx| {
                this.net_test = Some(match res {
                    Ok(()) => format!("YouTube answers: {} ms", took.as_millis()),
                    Err(e) => format!("Doesn't work: {e}"),
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setting_jump_entries_match_visibility_and_have_unique_keys() {
        let mut settings = Settings::default();
        settings.recommendations = true;
        settings.custom_recs = false;
        settings.notifications = true;
        settings.sponsorblock = false;
        settings.connection = "direct".into();

        let entries = setting_jump_entries(&settings, false, false);
        let mut keys: Vec<_> = entries.iter().map(|entry| entry.key.as_str()).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), entries.len());
        assert!(entries.iter().any(|entry| entry.key == toggle_setting_key("QUICK JUMP", "Quick jump: commands")));
        assert!(entries.iter().any(|entry| entry.key == choice_setting_key("Accent color")));
        assert!(entries.iter().any(|entry| entry.key == choice_setting_key("Scrollbars")));
        assert!(entries.iter().any(|entry| entry.key == choice_setting_key("Column layout")));
        assert!(entries.iter().any(|entry| entry.key == choice_setting_key("Tab position")));
        assert!(entries.iter().any(|entry| entry.key == choice_setting_key("Vertical tabs")));
        assert!(entries.iter().any(|entry| entry.key == text_setting_key("Hide videos with words")));
        assert!(entries.iter().any(|entry| entry.key == "action:connect-youtube"));
        assert!(entries.iter().any(|entry| entry.key == "action:import-data"));
        assert!(!entries.iter().any(|entry| entry.key == toggle_setting_key("SHOW", "Subscriptions")));
        assert!(!entries.iter().any(|entry| entry.key == toggle_setting_key("PLAYER BUTTONS", "Watch later")));
        assert!(!entries.iter().any(|entry| entry.key == text_setting_key("Topics")));
        assert!(!entries.iter().any(|entry| entry.key == text_setting_key("Proxy address")));
        assert!(!entries.iter().any(|entry| entry.key == choice_setting_key("Preset")));

        settings.custom_recs = true;
        settings.connection = "proxy".into();
        settings.sponsorblock = true;
        let entries = setting_jump_entries(&settings, true, true);
        assert!(entries.iter().any(|entry| entry.key == text_setting_key("Topics")));
        assert!(entries.iter().any(|entry| entry.key == toggle_setting_key("RECOMMENDATIONS", "Mix topics evenly")));
        assert!(entries.iter().any(|entry| entry.key == text_setting_key("Proxy address")));
        assert!(entries.iter().any(|entry| entry.key == choice_setting_key("Preset")));
        assert!(entries.iter().any(|entry| entry.key == choice_setting_key("Check every")));
        assert!(entries.iter().any(|entry| entry.key == segment_setting_key("SponsorBlock segments")));
        assert!(entries.iter().any(|entry| entry.key == "action:network-test"));
    }
}
