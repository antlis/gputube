use super::*;
use crate::backend::sponsorblock;

/// Keep the track's geometry stable while only the filled portion changes.
pub(super) fn progress_fill(position: f64, duration: f64) -> impl IntoElement + Styled {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            let color = themed(ACCENT_TEXT);
            window.paint_video_progress(position, cx, move |seconds, window, _| {
                let mut fill = bounds;
                fill.size.width *= (seconds / duration).clamp(0., 1.) as f32;
                window.paint_quad(gpui::fill(fill, color));
                true
            });
        },
    )
}

pub(super) fn playback_clock(
    position: f64,
    format: impl Fn(f64) -> String + 'static,
) -> impl IntoElement {
    let initial = format(position);
    div()
        .relative()
        // Let normal GPUI text layout reserve the exact space used by the clock.
        .child(div().opacity(0.).child(initial))
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, cx| {
                    let style = window.text_style();
                    let size = style.font_size.to_pixels(window.rem_size());
                    let height = window.line_height();
                    window.paint_video_progress(position, cx, move |seconds, window, cx| {
                        let label = format(seconds);
                        let run = style.to_run(label.len());
                        let line =
                            window
                                .text_system()
                                .shape_line(label.into(), size, &[run], None);
                        let fits = line.width <= bounds.size.width + px(1.);
                        line.paint(bounds.origin, height, window, cx).is_ok() && fits
                    });
                },
            )
            .absolute()
            .inset_0(),
        )
}

/// Display counts beside the vote buttons when either is shown; otherwise keep the text line.
fn vote_parts(votes: Option<(u64, u64)>, show_like: bool, show_dislike: bool) -> (Option<u64>, Option<u64>, Option<String>) {
    match votes {
        Some((likes, dislikes)) if show_like || show_dislike => (
            show_like.then_some(likes).filter(|n| *n > 0),
            show_dislike.then_some(dislikes).filter(|n| *n > 0),
            None,
        ),
        Some((likes, dislikes)) => {
            let mut counts = Vec::new();
            if likes > 0 {
                counts.push(format!("{} likes", fmt_count(likes)));
            }
            if dislikes > 0 {
                counts.push(format!("{} dislikes", fmt_count(dislikes)));
            }
            (None, None, (!counts.is_empty()).then(|| counts.join("  ·  ")))
        }
        None => (None, None, None),
    }
}

impl GpuTube {
    pub(crate) fn render_player(&mut self, width: f32, cx: &mut Context<Self>) -> gpui::Div {
        let Some(video) = self.current.clone() else {
            return div().p_4().text_sm().text_color(themed(MUTED)).child("Pick a video on the left.");
        };
        let pad = if width < 480. { 12. } else { 16. };
        let title_size = if self.cinematic { 24. } else { TEXT_TITLE };
        let resume = self.history.position(&video.id);
        let screen = self.screen(&video, false, cx);
        let aspect = self
            .embed
            .as_ref()
            .and_then(|e| e.borrow().gpu_aspect_ratio());
        let gpu = aspect.is_some();
        let inline =
            aspect.filter(|_| self.hover_controls() && !self.pip && self.casting.is_none());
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
        let replay = video.clone();
        let vote_totals = self
            .votes
            .as_ref()
            .filter(|(id, _)| self.settings.show_votes && *id == video.id)
            .and_then(|(_, counts)| *counts);
        let show_like = !self.local_data() && self.settings.like_button;
        let show_dislike = !self.local_data() && self.settings.dislike_button;
        let (_, _, vote_text) = vote_parts(vote_totals, show_like, show_dislike);
        let info = {
            let st = self.current_status();
            let parts: Vec<String> = [
                st.and_then(|s| s.views.clone()).filter(|_| self.settings.show_views),
                st.and_then(|s| s.date.clone()).filter(|_| self.settings.show_date),
                vote_text,
            ]
            .into_iter()
            .flatten()
            .collect();
            (!parts.is_empty()).then(|| {
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_y_1()
                    .text_size(px(TEXT_META))
                    .text_color(themed(MUTED))
                    .child(parts.join("  ·  "))
            })
        };

        // Keep the picture fixed while wrapped actions and controls scroll below it.
        let details = div()
            .flex()
            .flex_col()
            .gap_3()
            .flex_none()
            .child({
                // A DeArrow title, with YouTube's own under it, small.
                let (title, original) = self.shown_title(&video, cx);
                let display_title = if video.live {
                    title.strip_prefix('🔴').map_or(title.clone(), |rest| rest.trim_start().to_string())
                } else {
                    title.clone()
                };
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(title_size))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .line_height(relative(1.25))
                                    .text_color(themed(TEXT))
                                    .line_clamp(2)
                                    .child(self.linked_text(format!("title-{}", video.id), display_title, cx)),
                            )
                            .when(video.live, |d| d.child(live_badge(true))),
                    )
                    .when_some(original, |d, o| d.child(div().text_xs().text_color(themed(MUTED)).truncate().child(format!("Original title: {o}"))))
            })
            .when_some(info, |d, info| d.child(info))
            .child({
                let group = channel_group(&video);
                let name = group
                    .as_ref()
                    .map(|g| g.title.clone())
                    .filter(|title| !title.trim().is_empty())
                    .or_else(|| video.channel.clone())
                    .unwrap_or_default();
                let local_subs = if self.local_data() {
                    group.as_ref().and_then(|g| self.local_subscriber_count(g))
                } else {
                    None
                };
                let subs = self
                    .current_status()
                    .and_then(|s| s.subscribers.clone())
                    .filter(|_| self.settings.show_subs)
                    .or_else(|| local_subs.filter(|_| self.settings.show_subs).map(|n| format!("{} subscribers", fmt_count(n))));
                // With an account the watch page fills in the channel name, avatar and subscriber
                // line together. Reserve each line's text box while that loads, so the row keeps
                // its height when they arrive.
                let status_pending = self.cfg.has_auth()
                    && self.current_status().is_none()
                    && self.status_failed.as_deref() != Some(video.id.as_str())
                    && (self.account_buttons() || self.info_wanted() || group.is_none());
                let name_pending = status_pending && name.is_empty();
                let subs_pending = status_pending && subs.is_none() && self.settings.show_subs;
                let text = div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    // Keep the Subscribe button at a stable x while the name and subscriber
                    // line settle; names wider than this still size the column naturally.
                    .when(self.cfg.has_auth(), |d| d.min_w(px(132.)))
                    .when(name_pending, |d| {
                        d.child(pulse(
                            "channel-name-skeleton",
                            div()
                                .relative()
                                .w(px(112.))
                                .text_sm()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                // Invisible text keeps the same line box as the real name.
                                .child(div().opacity(0.0).child("\u{00a0}"))
                                .child(div().absolute().left_0().top(px(5.)).w_full().h(px(12.)).rounded_sm().bg(themed(HOVER))),
                        ))
                    })
                    .when(!name_pending, |d| {
                        d.child(
                            div()
                                .text_sm()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(themed(TEXT))
                                .truncate()
                                .child(name.clone()),
                        )
                    })
                    .when_some(subs, |d, s| {
                        d.child(div().text_xs().text_color(themed(MUTED)).truncate().child(s))
                    })
                    .when(subs_pending, |d| {
                        d.child(pulse(
                            "channel-subs-skeleton",
                            div()
                                .relative()
                                .w(px(76.))
                                .text_xs()
                                .child(div().opacity(0.0).child("\u{00a0}"))
                                .child(div().absolute().left_0().top(px(4.)).w_full().h(px(10.)).rounded_sm().bg(themed(HOVER))),
                        ))
                    });
                // With an account the watch page fills in a missing channel asynchronously, so
                // keep the avatar slot reserved from the first frame; otherwise the row grows
                // when the channel (and logo) arrives.
                let channel = match group {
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
                        let avatar = self.thumb_el(&g.id, thumb, 36., 36., px(18.), cx);
                        div()
                            .id("channel-link")
                            .flex()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .py_1()
                            .pl_1()
                            .pr_2()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(|d| d.bg(themed(HOVER)))
                            .tooltip(tip(format!("{name}\nShow this channel's videos")))
                            .child(avatar)
                            .child(text)
                            .on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| this.show_channel(g.clone(), cx))
                            .into_any_element()
                    }
                    None if self.cfg.has_auth() => div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .min_w_0()
                        .py_1()
                        .pl_1()
                        .pr_2()
                        .rounded_md()
                        .child(div().size(px(36.)).flex_none().rounded_full().bg(themed(HOVER)))
                        .child(text)
                        .into_any_element(),
                    None => text.into_any_element(),
                };
                let account_buttons = self.account_buttons_shown();
                let subscribe = if account_buttons { self.subscribe_pill(cx) } else { None };
                let votes = self.vote_pill(cx);
                let library = if account_buttons { self.account_buttons_els(cx) } else { Vec::new() };
                let tools = self.player_tools_els(has_chapters, cx);
                let has_library = !library.is_empty();
                let has_tools = !tools.is_empty();
                let has_toolbar = votes.is_some() || has_library || has_tools;
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_3()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_4()
                            .min_w(px(220.))
                            .flex_1()
                            .child(channel)
                            .when_some(subscribe, |d, s| d.child(s)),
                    )
                    .when(has_toolbar, |d| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .flex_none()
                                .gap_1()
                                .when_some(votes, |d, v| d.child(div().mr_1().child(v)))
                                .when(has_library, |d| {
                                    d.child(div().flex().items_center().gap_1().children(library))
                                })
                                .when(has_tools, |d| {
                                    d.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .when(has_library, |d| {
                                                d.child(div().flex_none().w(px(1.)).h(px(18.)).mx_1().bg(themed(BORDER)))
                                            })
                                            .children(tools),
                                    )
                                }),
                        )
                    })
            })
            .when(!self.hover_controls() && active && dur > 0., |d| {
                let bounds = Rc::new(std::cell::Cell::new(GBounds::<GPixels>::default()));
                let track = bounds.clone();
                let chapters = if self.settings.chapters {
                    self.chapter_list()
                } else {
                    Default::default()
                };
                let segments = self.segments(cx);
                let segment_spans = segments.map_or_else(Vec::new, |list| sponsorblock::visible_spans(list.as_slice(), dur));
                d.child(div().id("inline-seek").relative().h(px(14.)).flex_none().py(px(5.)).cursor_pointer()
                    .child(canvas(move |b, _, _| track.set(b), |_, _, _, _| {}).absolute().inset_0())
                    .child(div().relative().size_full().bg(themed(BORDER))
                        .child(if gpu {
                            progress_fill(pos, dur).size_full().into_any_element()
                        } else {
                            div().h_full().w(relative((pos / dur).clamp(0., 1.) as f32))
                                .bg(themed(ACCENT_TEXT)).into_any_element()
                        })
                        .children(segment_spans.iter().map(|span| {
                            div().absolute().top_0().left(relative(span.start)).w(relative((span.end - span.start).max(0.))).h_full()
                                .bg(rgb(span.color)).opacity(0.7)
                        }))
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
                    .when(dur > 0., |d| {
                        d.child(
                            div()
                                .id("playback-time")
                                .flex_none()
                                .px_1()
                                .text_xs()
                                .text_color(themed(MUTED))
                                .child(if gpu {
                                    let duration = fmt_duration(dur);
                                    playback_clock(pos, move |seconds| {
                                        format!("{} / {duration}", fmt_duration(seconds))
                                    })
                                    .into_any_element()
                                } else {
                                    format!("{} / {}", fmt_duration(pos), fmt_duration(dur))
                                        .into_any_element()
                                }),
                        )
                    })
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
                    .child({
                        let on = self.settings.autoplay;
                        div()
                            .id("autoplay-toggle")
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_2()
                            .h(px(30.))
                            .px_2()
                            .mr_2()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(|d| d.bg(themed(HOVER)))
                            .child(div().text_xs().text_color(themed(TEXT)).child("Autoplay"))
                            .child(
                                div()
                                    .w(px(30.))
                                    .h(px(16.))
                                    .p(px(2.))
                                    .rounded_full()
                                    .flex()
                                    .flex_none()
                                    .when(on, |d| d.justify_end())
                                    .bg(if on { themed(ACCENT) } else { themed(BORDER) })
                                    .child(div().size(px(12.)).rounded_full().bg(themed(ON_ACCENT))),
                            )
                            .tooltip(tip(format!(
                                "Autoplay {} (click to turn {})",
                                if on { "on" } else { "off" },
                                if on { "off" } else { "on" }
                            )))
                            .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.toggle_autoplay(cx))
                    })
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
            ));

        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_3()
            .px(px(pad))
            .py(px(pad))
            .when(inline.is_some(), |d| d.py(px(4.)).gap_1())
            .child(if let Some(aspect) = inline {
                // Reserve picture space before measuring wrapped metadata. The
                // details scroll independently and the split remains user-sized.
                let height = (width - 2. * pad).max(0.) / aspect;
                screen
                    .flex_none()
                    .flex_basis(px(height))
                    .max_h(relative(0.91))
            } else {
                screen.min_h(relative(0.35))
            })
            .child(
                div()
                    .id(SharedString::from(format!("player-details-{}", video.id)))
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(details)
                    .scrollbar(self.settings.scrollbars),
            )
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

    /// Quiet icon actions for Save and Watch later, matching the other player toolbar controls.
    pub(crate) fn account_buttons_els(&mut self, cx: &mut Context<Self>) -> Vec<Stateful<gpui::Div>> {
        let local = self.local_data();
        let save_ready = local || self.current_status().is_some();
        let set = &self.settings;
        let mut out = Vec::new();
        if set.save_button {
            out.push(
                icon_button("save", "save", "Save to playlist", save_ready)
                    .mr_0()
                    .flex_none()
                    .when(!save_ready, |d| d.opacity(0.45))
                    .when(save_ready, |d| {
                        d.on_click_hinted(&self.hint_reg(), cx, |this, _, window, cx| {
                            if this.picker == Some(Picker::Playlists) { this.close_picker(window, cx) } else { this.open_save(window, cx) }
                        })
                    }),
            );
        }
        if set.watch_later_button {
            out.push(
                icon_button("watch-later", "watch-later", "Watch later (W)", save_ready)
                    .mr_0()
                    .flex_none()
                    .when(!save_ready, |d| d.opacity(0.45))
                    .when(save_ready, |d| {
                        d.on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.watch_later(cx))
                    }),
            );
        }
        out
    }

    /// Refresh, player menu, history prev/next, subtitles and chapters in the player toolbar.
    pub(crate) fn player_tools_els(&mut self, has_chapters: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut tools: Vec<AnyElement> = Vec::new();
        let ready = self.casting.is_none() && self.state.is_some();
        tools.push(
            icon_button("video-refresh", "refresh", "Reload the video at the same position", ready)
                .mr_0()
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
                    .mr_0()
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
                    .mr_0()
                    .when(can_back, |d| d.on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.nav_go(false, cx)))
                    .into_any_element(),
            );
            tools.push(
                icon_button("nav-forward", "arrow-right", format!("Forward: {} (Alt+→)", title(next).unwrap_or_else(|| "nothing later".into())), can_next)
                    .mr_0()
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
                    .mr_0()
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
                    .mr_0()
                    .flex_none()
                    .when(ready, |d| d.on_click_hinted(&self.hint_reg(), cx, |this, _, window, cx| {
                        this.toggle_chapters(window, cx);
                    }))
                    .into_any_element(),
            );
        }
        tools
    }

    /// The channel Subscribe pill, styled like YouTube's: inverted fill beside the channel details.
    pub(crate) fn subscribe_pill(&mut self, cx: &mut Context<Self>) -> Option<Stateful<gpui::Div>> {
        if !self.settings.subscribe_button {
            return None;
        }
        let local = self.local_data();
        let st = self.current_status().cloned();
        let local_channel = if local { self.current_channel_group(st.as_ref()) } else { None };
        let ready = if local { local_channel.is_some() || st.is_some() } else { st.is_some() };
        let s = st.unwrap_or_default();
        let subscribed = if local {
            local_channel.as_ref().is_some_and(|g| self.local_subscribed(g))
        } else {
            s.subscribed
        };
        let has_channel = if local {
            local_channel.is_some() || s.channel_id.is_some()
        } else {
            s.channel_id.is_some()
        };
        if ready && !has_channel {
            return None;
        }
        let (label, tooltip_text) = if subscribed { ("Subscribed", "Unsubscribe") } else { ("Subscribe", "Subscribe") };
        let pill = div()
            .id("subscribe")
            .flex_none()
            .h(px(32.))
            .px(px(16.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .text_sm()
            .font_weight(gpui::FontWeight::MEDIUM)
            .when(ready && subscribed, |d| d.bg(themed(HOVER)).text_color(themed(TEXT)).border_1().border_color(themed(BORDER)))
            .when(ready && !subscribed, |d| d.bg(themed(TEXT)).text_color(themed(BG)))
            .when(!ready, |d| d.bg(themed(HOVER)).text_color(themed(MUTED)).opacity(0.45))
            .when(ready, |d| {
                d.cursor_pointer()
                    .hover(|d| d.opacity(0.85))
                    .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.toggle_subscribe(cx))
            })
            .child(label)
            .tooltip(tip(tooltip_text));
        Some(pill)
    }

    /// Like / Dislike segmented pill with counts beside the icons (falling back to icon-only while loading).
    pub(crate) fn vote_pill(&self, cx: &mut Context<Self>) -> Option<Stateful<gpui::Div>> {
        let local = self.local_data();
        let show_like = !local && self.settings.like_button;
        let show_dislike = !local && self.settings.dislike_button;
        if !show_like && !show_dislike {
            return None;
        }
        let st = self.current_status();
        let ready = st.is_some();
        let s = st.cloned().unwrap_or_default();
        let totals = self
            .votes
            .as_ref()
            .filter(|(id, _)| self.current.as_ref().is_some_and(|v| v.id == *id) && self.settings.show_votes)
            .and_then(|(_, counts)| *counts);
        let (like_count, dislike_count, _) = vote_parts(totals, show_like, show_dislike);
        let vote_button = |id: &'static str,
                           icon: &'static str,
                           label: &'static str,
                           active: bool,
                           left: bool,
                           right: bool,
                           count: Option<u64>| {
            let color = if !ready {
                themed(MUTED)
            } else if active {
                themed(ON_ACCENT)
            } else {
                themed(TEXT)
            };
            let tip_text = match count {
                Some(n) => format!("{label} ({})", fmt_count(n)),
                None => label.to_string(),
            };
            div()
                .id(id)
                .flex_none()
                .h(px(32.))
                .when(count.is_some(), |d| d.px(px(10.)).gap_1())
                .when(count.is_none(), |d| d.w(px(32.)))
                .flex()
                .items_center()
                .justify_center()
                .when(left && right, |d| d.rounded_full())
                .when(left && !right, |d| d.rounded_l(px(16.)))
                .when(!left && right, |d| d.rounded_r(px(16.)))
                .when(!ready, |d| d.opacity(0.45))
                .when(ready && active, |d| d.bg(themed(ACCENT)))
                .when(ready, |d| {
                    d.cursor_pointer()
                        .hover(move |d| if active { d.opacity(0.85) } else { d.bg(themed(BORDER)) })
                })
                .child(svg().path(icons::path(icon)).size(px(16.)).text_color(color))
                .when_some(count, |d, n| {
                    d.child(div().text_size(px(12.)).font_weight(gpui::FontWeight::MEDIUM).text_color(color).child(fmt_count(n)))
                })
                .tooltip(tip(tip_text))
        };
        let mut votes: Vec<AnyElement> = Vec::new();
        if show_like {
            let (icon, label) = if s.liked { ("liked", "Remove like") } else { ("like", "Like") };
            votes.push(
                vote_button("like", icon, label, ready && s.liked, true, !show_dislike, like_count)
                    .when(ready, |d| d.on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.toggle_like(cx)))
                    .into_any_element(),
            );
        }
        if show_like && show_dislike {
            votes.push(div().w(px(1.)).h(px(16.)).bg(themed(BORDER)).into_any_element());
        }
        if show_dislike {
            let (icon, label) = if s.disliked { ("disliked", "Remove dislike") } else { ("dislike", "Dislike") };
            votes.push(
                vote_button("dislike", icon, label, ready && s.disliked, !show_like, true, dislike_count)
                    .when(ready, |d| d.on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.toggle_dislike(cx)))
                    .into_any_element(),
            );
        }
        Some(
            div()
                .id("vote-pill")
                .flex_none()
                .flex()
                .items_center()
                .rounded_full()
                .bg(themed(HOVER))
                .children(votes),
        )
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vote_counts_move_to_buttons_or_stay_in_the_info_line() {
        assert_eq!(vote_parts(None, true, true), (None, None, None));
        assert_eq!(vote_parts(Some((12_000, 500)), true, true), (Some(12_000), Some(500), None));
        assert_eq!(vote_parts(Some((12_000, 0)), true, true), (Some(12_000), None, None));
        assert_eq!(vote_parts(Some((0, 0)), false, false), (None, None, None));
        assert_eq!(vote_parts(Some((12_000, 500)), true, false), (Some(12_000), None, None));
        assert_eq!(
            vote_parts(Some((12_000, 500)), false, false),
            (None, None, Some("12K likes  ·  500 dislikes".to_string()))
        );
    }
}
