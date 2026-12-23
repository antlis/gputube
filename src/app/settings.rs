use super::*;
use std::sync::atomic::Ordering;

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

impl GpuTube {
    /// Open Settings on a specific subpage, clearing any previous Settings search.
    pub(crate) fn open_settings(&mut self, section: SettingsSection, cx: &mut Context<Self>) {
        self.settings_filter.clear();
        self.settings_section = section;
        self.select_tab(Tab::Settings, cx);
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
        if self.settings.recommendations && matches!(self.recs, Load::Idle) {
            self.load_recs(cx);
        }
        if self.tab == Tab::Downloads && !self.downloads_on() {
            self.select_tab(self.tab_list()[0], cx);
        }
        if was_local != self.local_data() {
            self.switch_local_data(cx);
        }
        self.apply_player_settings(cx);
    }

    /// Local only changed: drop account lists (and ignore their in-flight fetches), then load
    /// the lists of the source that is now selected.
    pub(crate) fn switch_local_data(&mut self, cx: &mut Context<Self>) {
        self.data_generation.fetch_add(1, Ordering::Relaxed);
        for key in ["subs", "subs.videos", "subs.live", "feed", "playlists", "playlists.videos", "history", "watch-later"] {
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
        self.recs_more_requested = false;
        self.status = None;
        self.status_requested = None;
        self.playlist_owner = None;
        self.picker = None;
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
