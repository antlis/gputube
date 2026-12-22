use super::*;

impl GpuTube {
    pub(crate) fn render_player(&mut self, width: f32, cx: &mut Context<Self>) -> gpui::Div {
        let Some(video) = self.current.clone() else {
            return div().p_4().text_sm().text_color(themed(MUTED)).child("Pick a video on the left.");
        };
        let pad = if width < 480. { 12. } else { 16. };
        let title_size = if self.cinematic { 24. } else { TEXT_TITLE };
        let resume = self.history.position(&video.id);
        let screen = self.screen(&video, false, cx);
        let cast_status = self.casting.as_ref().map(|c| c.status.clone());
        let (pos, dur, paused, active) = match (&cast_status, &self.state) {
            (Some(Some(c)), _) => (c.position, c.duration, c.paused, true),
            (Some(None), _) => (resume, video.duration.unwrap_or(0.), true, false),
            // A seek the app asked for shows where it is headed while mpv fetches it.
            (None, Some(s)) => {
                let pos = self.seek_target.map_or(s.position, |(t, _)| t);
                (if s.duration > 0. { pos.min(s.duration) } else { pos }, s.duration, s.paused, true)
            }
            (None, None) => (resume, video.duration.unwrap_or(0.), true, false),
        };
        let has_chapters = self.state.as_ref().is_some_and(|s| !s.chapters.is_empty());
        let (play_icon, play_tip) = match (active, paused) {
            (true, true) => ("play", "Play (Space)".to_string()),
            (true, false) => ("pause", "Pause (Space)".to_string()),
            (false, _) if resume > 0. => ("play", format!("Resume at {}", fmt_duration(resume))),
            (false, _) => ("play", "Play".to_string()),
        };
        let time = if self.loading {
            "Loading…".to_string()
        } else {
            format!("{} / {}", fmt_duration(pos), fmt_duration(dur))
        };
        let replay = video.clone();
        let info = {
            let st = self.current_status();
            let ready = st.is_some();
            let s = st.cloned().unwrap_or_default();
            let parts: Vec<String> = [
                st.and_then(|s| s.views.clone()).filter(|_| self.settings.show_views),
                st.and_then(|s| s.date.clone()).filter(|_| self.settings.show_date),
                self.votes
                    .as_ref()
                    .filter(|(id, _)| self.settings.show_votes && *id == video.id)
                    .and_then(|(_, c)| *c)
                    .map(|(likes, dislikes)| format!("{} likes  ·  {} dislikes", fmt_count(likes), fmt_count(dislikes))),
            ]
            .into_iter()
            .flatten()
            .collect();
            // Like and Dislike read as one segmented vote pill instead of two loose buttons.
            let mut votes = Vec::new();
            let vote_button =
                |id: &'static str, icon: &'static str, tooltip: &'static str, active: bool, left: bool, right: bool| {
                    let color = if !ready {
                        themed(MUTED)
                    } else if active {
                        themed(ON_ACCENT)
                    } else {
                        themed(TEXT)
                    };
                    div()
                        .id(id)
                        .flex_none()
                        .size(px(30.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(left && right, |d| d.rounded_full())
                        .when(left && !right, |d| d.rounded_l(px(15.)))
                        .when(!left && right, |d| d.rounded_r(px(15.)))
                        .when(!ready, |d| d.opacity(0.45))
                        .when(ready && active, |d| d.bg(themed(ACCENT)))
                        .when(ready, |d| {
                            d.cursor_pointer()
                                .hover(move |d| if active { d.opacity(0.85) } else { d.bg(themed(BORDER)) })
                        })
                        .child(svg().path(icons::path(icon)).size(px(16.)).text_color(color))
                        .tooltip(tip(tooltip))
                };
            let show_like = !self.local_data() && self.settings.like_button;
            let show_dislike = !self.local_data() && self.settings.dislike_button;
            let vote_count = show_like as usize + show_dislike as usize;
            if show_like {
                let (icon, tip) = if s.liked { ("liked", "Remove like") } else { ("like", "Like") };
                votes.push(
                    vote_button("like", icon, tip, ready && s.liked, true, vote_count == 1)
                        .when(ready, |d| d.on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.toggle_like(cx))),
                );
            }
            if show_dislike {
                let (icon, tip) = if s.disliked { ("disliked", "Remove dislike") } else { ("dislike", "Dislike") };
                votes.push(
                    vote_button("dislike", icon, tip, ready && s.disliked, !show_like, true)
                        .when(ready, |d| d.on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.toggle_dislike(cx))),
                );
            }
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_y_1()
                .text_size(px(TEXT_META))
                .text_color(themed(MUTED))
                .when(video.live, |d| d.child(div().mr_2().child(live_badge(true))))
                .child(parts.join("  ·  "))
                .when(!votes.is_empty(), |d| {
                    d.child(
                        div()
                            .id("vote-pill")
                            .flex_none()
                            .flex()
                            .items_center()
                            .ml_2()
                            .mr_1()
                            .rounded_full()
                            .bg(themed(HOVER))
                            .children(votes),
                    )
                })
                // A live stream's position and length mean little: the badge says it.
                .child(div().ml_auto().pl_2().flex_none().child(if video.live { String::new() } else { time }))
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_3()
            .p(px(pad))
            .child(screen)
            .child({
                // A DeArrow title, with YouTube's own under it, small.
                let (title, original) = self.shown_title(&video, cx);
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_size(px(title_size))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .line_height(relative(1.25))
                            .text_color(themed(TEXT))
                            .line_clamp(2)
                            .child(self.linked_text(format!("title-{}", video.id), title, cx)),
                    )
                    .when_some(original, |d, o| d.child(div().text_xs().text_color(themed(MUTED)).truncate().child(format!("Original title: {o}"))))
            })
            .child(info)
            .child({
                let name = video.channel.clone().unwrap_or_default();
                let subs = self.current_status().and_then(|s| s.subscribers.clone()).filter(|_| self.settings.show_subs);
                match channel_group(&video) {
                    // Styled as a chip (avatar, name, chevron) so it reads as clickable.
                    Some(g) => {
                        // Avatar from your subscriptions, else from YouTube's info on this video.
                        let thumb = self
                            .subs
                            .groups
                            .items()
                            .iter()
                            .find(|s| s.id == g.id)
                            .and_then(|s| s.thumb.clone())
                            .or_else(|| self.current_status().and_then(|st| st.avatar.clone()));
                        let avatar = self.thumb_el(&g.id, thumb, 20., 20., px(10.), cx);
                        div().flex().child(
                            div()
                                .id("channel-link")
                                .flex()
                                .items_center()
                                .gap_2()
                                .pl_1()
                                .pr_3()
                                .py_1()
                                .rounded_full()
                                .bg(themed(HOVER))
                                .text_xs()
                                .text_color(themed(TEXT))
                                .cursor_pointer()
                                .hover(|d| d.bg(themed(BORDER)))
                                .child(avatar)
                                .child(name)
                                .children(subs.map(|s| div().text_color(themed(MUTED)).child(s)))
                                .child(div().text_color(themed(MUTED)).child("›"))
                                .tooltip(tip("Show this channel's videos"))
                                .on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| this.show_channel(g.clone(), cx)),
                        )
                    }
                    None => div().text_xs().text_color(themed(MUTED)).child(name),
                }
            })
            .when(!self.hover_controls() && active && dur > 0., |d| {
                let bounds = Rc::new(std::cell::Cell::new(GBounds::<GPixels>::default()));
                let track = bounds.clone();
                let chapters = self.chapter_list();
                d.child(div().id("inline-seek").relative().h(px(14.)).flex_none().py(px(5.)).cursor_pointer()
                    .child(canvas(move |b, _, _| track.set(b), |_, _, _, _| {}).absolute().inset_0())
                    .child(div().relative().size_full().bg(themed(BORDER))
                        .child(div().h_full().w(relative((pos / dur).clamp(0., 1.) as f32)).bg(themed(ACCENT_TEXT)))
                        .children(chapters.iter().filter(|(t, _)| *t > 0. && *t < dur).map(|(t, _)| {
                            div().absolute().top_0().left(relative((*t / dur) as f32)).w(px(2.)).h_full().bg(themed(PANEL))
                        })))
                    .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, _, cx| {
                        let b = bounds.get();
                        if b.size.width > px(0.) {
                            let fraction = (ev.position().x - b.origin.x) / b.size.width;
                            this.seek_to(dur * fraction.clamp(0., 1.) as f64, cx);
                        }
                    })))
            })
            // With the hover bar on the video, playback controls live there instead.
            .when(!self.hover_controls(), |d| d.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_y_1()
                    .child(icon_button("play", play_icon, play_tip, true).on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| {
                        if this.casting.is_some() {
                            this.pause_toggle(cx);
                        } else if this.state.is_some() {
                            this.player.toggle_pause();
                        } else {
                            this.play(replay.clone(), None, cx);
                        }
                    }))
                    .child(self.step_button("prev", "prev", "Previous (P)", -1, cx))
                    .child(self.step_button("next", "next", "Next (N)", 1, cx))
                    .child(
                        icon_button("back10", "back", "Back 10 seconds (J)", active)
                            .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.seek_by(-10., cx)),
                    )
                    .child(
                        icon_button("fwd10", "forward", "Forward 10 seconds (L)", active)
                            .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.seek_by(10., cx)),
                    )
                    .child(
                        toggle_icon_button("pip", "pip", if self.pip { "Back into the app" } else { "Picture-in-picture" }, active || self.pip, self.pip)
                            .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.toggle_pip(cx)),
                    )
                    .child(
                        icon_button("full", "fullscreen", "Fullscreen (F, Esc to leave)", active)
                            .on_click_hinted(&self.hint_reg(), cx, |this, _, _, _| this.player.set_fullscreen(true)),
                    )
                    .child(
                        div()
                            .id("speed")
                            .mr_2()
                            .h(px(30.))
                            .px_2()
                            .flex()
                            .items_center()
                            .rounded_md()
                            .bg(themed(HOVER))
                            .text_xs()
                            .text_color(themed(TEXT))
                            .cursor_pointer()
                            .hover(|d| d.bg(themed(BORDER)))
                            .child(format!("{}×", self.settings.speed))
                            .tooltip(tip("Playback speed (click to change)"))
                            .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.cycle_speed(cx)),
                    )
                    .when(self.settings.volume_control, |d| d.child(self.volume_bar(cx)))
            ))
            // Explicit action groups: library actions keep labels; utilities stay quiet.
            // Each group wraps as a unit so a narrow player column never strands one icon.
            .child({
                let rule = || div().flex_none().w(px(1.)).h(px(18.)).mx_1().bg(themed(BORDER));
                let mut library: Vec<AnyElement> = self.account_buttons_els(cx).into_iter().map(IntoElement::into_any_element).collect();
                if self.settings.download_button {
                    let saved = self.library.iter().find(|s| s.video.id == video.id).map(|s| s.path.clone());
                    let (tip_text, enabled) = match self.downloads.get(&video.id) {
                        _ if saved.is_some() => (format!("Downloaded to {}", saved.unwrap_or_default()), false),
                        Some(Download { result: None, progress, .. }) => (format!("Downloading {progress:.0}%"), false),
                        Some(Download { result: Some(Ok(f)), .. }) => (format!("Downloaded to {f}"), false),
                        _ => ("Download".to_string(), true),
                    };
                    let v = video.clone();
                    library.push(
                        icon_button("download", "download", tip_text, enabled)
                            .when(enabled, |d| d.on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| this.download(v.clone(), cx)))
                            .into_any_element(),
                    );
                }
                if self.cast_available() {
                    let targets = self.cast_targets();
                    let many = targets.len() > 1;
                    for (i, name) in targets.into_keys().enumerate() {
                        let target = name.clone();
                        library.push(
                            icon_button(("cast", i), "cast", format!("Cast to {name}{}", if i == 0 && !many { " (T)" } else { "" }), true)
                                .on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| this.cast_to(Some(target.clone()), cx))
                                .into_any_element(),
                        );
                    }
                }
                if self.settings.share_button {
                    let key = if self.settings.vim { "yy" } else { "C" };
                    library.push(
                        icon_button("share", "share", format!("Copy link ({key})"), true)
                            .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.copy_link(cx))
                            .into_any_element(),
                    );
                }
                if self.settings.share_time_button {
                    let key = if self.settings.vim { "yt" } else { "⇧C" };
                    library.push(
                        icon_button("share-time", "recent", format!("Copy link at the current time ({key})"), true)
                            .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.copy_link_at_time(cx))
                            .into_any_element(),
                    );
                }
                let mut tools: Vec<AnyElement> = Vec::new();
                let ready = self.casting.is_none() && self.state.is_some();
                tools.push(
                    icon_button("video-refresh", "refresh", "Reload the video at the same position", ready)
                        .when(ready, |d| d.on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.refresh_video(cx)))
                        .into_any_element(),
                );
                if !self.hover_controls()
                    || self.settings.audio_only
                    || self.picked_quality() == Some(0)
                    || self.pip
                    || self.casting.is_some()
                {
                    tools.push(
                        icon_button("player-settings", "settings", "Player settings", true)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, ev: &gpui::MouseDownEvent, window, cx| {
                                    this.open_player_menu_at(ev.position, window, cx);
                                }),
                            )
                            .into_any_element(),
                    );
                }
                if self.settings.history_buttons {
                    let (back, next) = self.nav_targets();
                    let idle = self.casting.is_none();
                    let (can_back, can_next) = (idle && back.is_some(), idle && next.is_some());
                    let title = |i: Option<usize>| i.and_then(|i| self.nav.get(i)).map(|v| v.title.clone());
                    tools.push(
                        icon_button("nav-back", "arrow-left", format!("Back: {} (Alt+←)", title(back).unwrap_or_else(|| "nothing earlier".into())), can_back)
                            .when(can_back, |d| d.on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.nav_go(false, cx)))
                            .into_any_element(),
                    );
                    tools.push(
                        icon_button("nav-forward", "arrow-right", format!("Forward: {} (Alt+→)", title(next).unwrap_or_else(|| "nothing later".into())), can_next)
                            .when(can_next, |d| d.on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.nav_go(true, cx)))
                            .into_any_element(),
                    );
                }
                if self.cc_under_player() {
                    let on = self.state.as_ref().is_some_and(|s| s.sub_on);
                    let key = if self.settings.vim { "v" } else { "V" };
                    let tip_text = format!("Subtitles {} ({key})", if on { "on" } else { "off" });
                    tools.push(
                        icon_button("subtitles", if on { "cc" } else { "cc-off" }, tip_text, true)
                            .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.toggle_subtitles(cx))
                            .into_any_element(),
                    );
                }
                if (!self.hover_controls() || self.pip)
                    && self.casting.is_none()
                    && (self.settings.chapters || self.settings.transcript)
                {
                    let ready = has_chapters || self.transcript_on();
                    let tip = if ready { "In this video" }
                        else if self.loading { "Loading video…" }
                        else { "No chapters available" };
                    tools.push(
                        icon_button("chapters-button", "chapters", tip, ready)
                            .flex_none()
                            .when(ready, |d| d.on_click_hinted(&self.hint_reg(), cx, |this, _, window, cx| {
                                this.open_picker(Picker::Chapters, window, cx);
                            }))
                            .into_any_element(),
                    );
                }
                if self.settings.browser_button {
                    tools.push(
                        icon_button("browser", "browser", if self.settings.vim { "Open in browser (o)" } else { "Open in browser (O)" }, true)
                            .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.open_in_browser(cx))
                            .into_any_element(),
                    );
                }
                let has_library = !library.is_empty();
                let has_tools = !tools.is_empty();
                div()
                    .flex()
                    .flex_none()
                    .flex_wrap()
                    .items_center()
                    .gap_y_1()
                    .when(has_library, |d| {
                        d.child(div().flex().flex_wrap().items_center().gap_y_1().children(library))
                    })
                    .when(has_library && has_tools, |d| d.child(rule()))
                    .child(div().flex().flex_wrap().items_center().gap_y_1().children(tools))
            })
    }

    /// Mute button and a ten-step volume bar (click a step to set the volume).
    pub(crate) fn volume_bar(&self, cx: &mut Context<Self>) -> gpui::Div {
        let muted = self.state.as_ref().is_some_and(|s| s.muted);
        let volume = self.settings.volume;
        let filled = if muted { 0 } else { (volume / 10.).round() as usize };
        let silent = muted || volume == 0.;
        div()
            .flex()
            .items_center()
            .mr_2()
            .child(
                icon_button("mute", if silent { "volume-off" } else { "volume" }, if muted { "Unmute (M)" } else { "Mute (M)" }, true)
                    .on_click_hinted(&self.hint_reg(), cx, |this, _, _, _| this.player.toggle_mute()),
            )
            .child(div().flex().items_center().h(px(30.)).children((1..=10usize).map(|i| {
                div()
                    .id(("volume", i))
                    .h_full()
                    .px(px(1.5))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .child(div().w(px(5.)).h(px(14.)).rounded(px(1.)).bg(if i <= filled { themed(ACCENT) } else { themed(BORDER) }))
                    .tooltip(tip(format!("Volume {}%", i * 10)))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_volume(i as f32 * 10., cx)))
            })))
    }

    /// Subscribe / Save / Watch later labeled actions, as enabled in settings. Greyed until the state is known.
    pub(crate) fn account_buttons_els(&mut self, cx: &mut Context<Self>) -> Vec<Stateful<gpui::Div>> {
        let local = self.local_data();
        let st = self.current_status().cloned();
        let local_channel = if local { self.current_channel_group(st.as_ref()) } else { None };
        let ready = if local { local_channel.is_some() || st.is_some() } else { st.is_some() };
        let save_ready = local || st.is_some();
        let s = st.unwrap_or_default();
        let subscribed = if local {
            local_channel.as_ref().is_some_and(|g| self.local_subscribed(g))
        } else {
            s.subscribed
        };
        let set = &self.settings;
        let action = |id: &'static str, icon: &'static str, label: &'static str, tooltip_text: String, enabled: bool, active: bool| {
            let color = if !enabled {
                themed(MUTED)
            } else if active {
                themed(ON_ACCENT)
            } else {
                themed(TEXT)
            };
            div()
                .id(id)
                .flex_none()
                .mr_1()
                .h(px(30.))
                .px(px(8.))
                .flex()
                .items_center()
                .gap_1()
                .rounded_md()
                .when(enabled && active, |d| d.bg(themed(ACCENT)))
                .when(enabled && !active, |d| d.bg(themed(HOVER)))
                .when(!enabled, |d| d.opacity(0.45))
                .when(enabled, |d| d.cursor_pointer().hover(|d| d.opacity(0.85)))
                .child(svg().path(icons::path(icon)).size(px(14.)).text_color(color))
                .child(div().text_xs().text_color(color).child(label))
                .tooltip(tip(tooltip_text))
        };
        let mut out = Vec::new();
        if set.subscribe_button && (!ready || if local { local_channel.is_some() || s.channel_id.is_some() } else { s.channel_id.is_some() }) {
            let (icon, label, tip) = if subscribed { ("subscribed", "Subscribed", "Unsubscribe") } else { ("subscribe", "Subscribe", "Subscribe") };
            out.push(
                action("subscribe", icon, label, tip.to_string(), ready, ready && !subscribed)
                    .when(ready, |d| d.on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.toggle_subscribe(cx))),
            );
        }
        if set.save_button {
            out.push(
                action("save", "save", "Save", "Save to playlist".to_string(), save_ready, false).when(save_ready, |d| {
                    d.on_click_hinted(&self.hint_reg(), cx, |this, _, window, cx| {
                        if this.picker == Some(Picker::Playlists) { this.close_picker(window, cx) } else { this.open_save(window, cx) }
                    })
                }),
            );
        }
        if set.watch_later_button {
            out.push(
                action("watch-later", "watch-later", "Watch later", "Watch later (W)".to_string(), save_ready, false).when(save_ready, |d| {
                    d.on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.watch_later(cx))
                }),
            );
        }
        out
    }

    /// Prev / Next: play the neighbouring video of the queue; greyed out at its ends.
    pub(crate) fn step_button(
        &self,
        id: &'static str,
        icon: &'static str,
        tip: &'static str,
        step: isize,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui::Div> {
        // Casting a list: these drive the receiver's queue.
        if self.casting.as_ref().is_some_and(|c| c.listed) {
            return icon_button(id, icon, format!("{tip} (on the receiver)"), true)
                .on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| this.next_prev(step > 0, cx));
        }
        let target = if step > 0 { self.next_video() } else { self.neighbor(step) };
        let queued = step > 0 && !self.up_next.is_empty();
        let tip = match &target {
            Some(v) if queued => format!("{tip}, from Up next: {}", v.title),
            Some(v) => format!("{tip}: {}", v.title),
            None => tip.to_string(),
        };
        icon_button(id, icon, tip, target.is_some()).when_some(target, |d, _| {
            d.on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| this.next_prev(step > 0, cx))
        })
    }
}
