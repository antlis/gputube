use super::*;

mod browser;
mod info;
mod menus;
mod overlays;
mod settings;
mod tabs;
mod video;
mod widgets;

pub(crate) use widgets::*;

fn filter_choice(
    id: &'static str,
    label: &'static str,
    active: bool,
    reg: &HintReg,
    cx: &mut Context<GpuTube>,
    apply: impl Fn(&mut yt::SearchFilter) + 'static,
) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .px(px(7.))
        .py(px(2.))
        .rounded_full()
        .border_1()
        .border_color(if active { themed(ACCENT) } else { themed(BORDER) })
        .bg(if active { themed(ACCENT) } else { themed(HOVER) })
        .text_size(px(11.))
        .text_color(if active { themed(ON_ACCENT) } else { themed(MUTED) })
        .cursor_pointer()
        .hover(|d| d.opacity(0.85))
        .on_click_hinted(reg, cx, move |this, _, _, cx| {
            apply(&mut this.search_filter);
            this.search_filters_open = false;
            if !this.query.trim().is_empty() {
                this.run_search(cx);
            }
            cx.notify();
        })
        .child(label)
}

impl Render for GpuTube {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(state) = &self.state {
            crate::platform::trace_pause(if state.paused { "paused" } else { "playing" });
        }
        if !self.startup_first_paint_scheduled {
            self.startup_first_paint_scheduled = true;
            cx.on_next_frame(window, |_, _, _| crate::backend::startup::first_paint());
        }
        if self.startup_list_ready() {
            crate::backend::startup::first_usable_list();
        }
        #[cfg(target_os = "linux")]
        if let Some(embed) = &self.embed {
            Embed::sync_workspace(embed, window, cx);
        }
        if let (true, Some(video)) = (self.fullscreen, self.current.clone()) {
            // Only the video; f / Esc (here, or in mpv with its hotkeys on) and a double click leave fullscreen.
            self.embed_clip = false;
            if window.focused(cx).is_none() {
                window.focus(&self.root_focus);
            }
            return div()
                .relative()
                .size_full()
                .bg(gpui::black())
                .track_focus(&self.root_focus)
                .capture_key_down(cx.listener(Self::capture_shortcut))
                .on_key_down(cx.listener(Self::shortcut))
                .child(self.screen(&video, true, cx))
                .children(self.render_video_menu(window, cx))
                .children(self.render_quick_jump(window, cx));
        }
        let tabs_anim_before = self.tabs_anim.is_some();
        self.step_vertical_tabs_anim(window);
        let auth = self.cfg.has_auth();
        let (_, _, content_w, _) = self.workspace_content_bounds(window);
        let side_picker = self.picker.is_some() && Self::side_picker_fits(content_w);
        if self.picker_side != side_picker {
            self.picker_side = side_picker;
            self.sync_embed();
        }
        let layout_target = self.target_layout_metrics(content_w, side_picker);
        let layout_anim_before = self.layout_anim.is_some();
        let layout = self.animate_layout_metrics(window, layout_target);
        self.embed_clip = tabs_anim_before
            || self.tabs_anim.is_some()
            || layout_anim_before
            || self.layout_anim.is_some();
        let left_px = layout_target.left_w;
        // The row is tab_list() in order, the same order the number keys use. Signed in, Settings
        // is the gear on the right instead of a tab.
        let (tabs, hidden_tabs, narrow_header) = self.header_tabs_layout(left_px);
        let overflow_tip = format!(
            "More tabs: {}",
            hidden_tabs.iter().map(|(label, _)| label.as_str()).collect::<Vec<_>>().join(", ")
        );
        let header_icon = |id: &'static str, icon: &'static str| {
            div()
                .id(id)
                .flex_none()
                .p(px(7.))
                .rounded_md()
                .cursor_pointer()
                .hover(|d| d.bg(themed(HOVER)))
                .child(svg().path(icons::path(icon)).size(px(16.)).text_color(themed(MUTED)))
        };
        let header = if self.searching {
            // Search mode: ← back, a full-width field, ✕ to clear, and a direct filter panel.
            let focused = self.search_focus.is_focused(window);
            let field = div()
                .id("search")
                .track_focus(&self.search_focus)
                .flex_1()
                .min_w_0()
                .mx_1()
                .px_3()
                .py_1()
                .rounded_md()
                .bg(themed(HOVER))
                .border_1()
                .border_color(if focused { themed(MUTED) } else { themed(BORDER) })
                .text_sm()
                .truncate()
                .cursor_text()
                .map(|d| match (self.query.is_empty(), focused) {
                    (_, true) => d.text_color(themed(TEXT)).child(self.caret_text("search", &self.query, "Search YouTube")),
                    (true, false) => d.text_color(themed(MUTED)).child("Search YouTube, or paste a link"),
                    (false, false) => d.text_color(themed(TEXT)).child(self.query.clone()),
                })
                .on_click_hinted(&self.hint_reg(), cx, |this, _, window, cx| {
                    window.focus(&this.search_focus);
                    cx.notify();
                })
                .on_key_down(cx.listener(Self::search_key));
            let f = self.search_filter;
            let active_filters = [
                f.sort != yt::Sort::default(),
                f.uploaded != yt::Uploaded::default(),
                f.length != yt::VideoLength::default(),
                f.kind != yt::Content::default(),
            ]
            .into_iter()
            .filter(|active| *active)
            .count();
            let group = |title: &'static str, options: Vec<Stateful<gpui::Div>>| {
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_1()
                    .child(div().w(px(62.)).flex_none().text_xs().text_color(themed(MUTED)).child(title))
                    .children(options)
            };
            let filter_panel = self.search_filters_open.then(|| {
                let reg = self.hint_reg();
                let sort_options = [
                    ("search-sort-relevance", yt::Sort::Relevance),
                    ("search-sort-date", yt::Sort::UploadDate),
                    ("search-sort-views", yt::Sort::ViewCount),
                    ("search-sort-rating", yt::Sort::Rating),
                ]
                .into_iter()
                .map(|(id, value)| filter_choice(id, value.label(), f.sort == value, &reg, cx, move |f| f.sort = value))
                .collect();
                let uploaded_options = [
                    ("search-uploaded-any", yt::Uploaded::Any),
                    ("search-uploaded-hour", yt::Uploaded::Hour),
                    ("search-uploaded-today", yt::Uploaded::Today),
                    ("search-uploaded-week", yt::Uploaded::Week),
                    ("search-uploaded-month", yt::Uploaded::Month),
                    ("search-uploaded-year", yt::Uploaded::Year),
                ]
                .into_iter()
                .map(|(id, value)| filter_choice(id, value.label(), f.uploaded == value, &reg, cx, move |f| f.uploaded = value))
                .collect();
                let length_options = [
                    ("search-length-any", yt::VideoLength::Any),
                    ("search-length-short", yt::VideoLength::Under4Min),
                    ("search-length-medium", yt::VideoLength::FourTo20Min),
                    ("search-length-long", yt::VideoLength::Over20Min),
                ]
                .into_iter()
                .map(|(id, value)| filter_choice(id, value.label(), f.length == value, &reg, cx, move |f| f.length = value))
                .collect();
                let kind_options = [
                    ("search-kind-videos", yt::Content::Videos),
                    ("search-kind-any", yt::Content::Any),
                    ("search-kind-shorts", yt::Content::Shorts),
                ]
                .into_iter()
                .map(|(id, value)| filter_choice(id, value.label(), f.kind == value, &reg, cx, move |f| f.kind = value))
                .collect();
                let panel = div()
                    .id("search-filters-panel")
                    .mx_2()
                    .mb_2()
                    .p_2()
                    .rounded_md()
                    .bg(themed(PANEL))
                    .border_1()
                    .border_color(themed(BORDER))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(group("Sort", sort_options))
                    .child(group("Uploaded", uploaded_options))
                    .child(group("Length", length_options))
                    .child(group("Type", kind_options));
                fade_in("search-filters-fade", self.settings.reduce_motion, panel)
            });
            div()
                .flex()
                .flex_col()
                .border_b_1()
                .border_color(themed(BORDER))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .px_2()
                        .py(px(5.))
                        .child(
                            header_icon("search-back", "arrow-left")
                                .tooltip(tip("Back (Esc)"))
                                .on_click_hinted(&self.hint_reg(), cx, |this, _, window, cx| this.close_search(window, cx)),
                        )
                        .child(field)
                        .when(!self.query.is_empty(), |d| {
                            d.child(
                                header_icon("search-clear", "close")
                                    .tooltip(tip_left("Clear"))
                                    .on_click_hinted(&self.hint_reg(), cx, |this, _, window, cx| {
                                        this.query.clear();
                                        this.clear_suggestions();
                                        window.focus(&this.search_focus);
                                        cx.notify();
                                    }),
                            )
                        }),
                )
                .when(focused && !self.suggestions.is_empty(), |d| {
                    d.child(
                        div()
                            .flex()
                            .flex_col()
                            .w_full()
                            .px_2()
                            .pb_1()
                            .children(self.suggestions.iter().enumerate().map(|(i, text)| {
                                let text = text.clone();
                                let mouse_text = text.clone();
                                let selected = self.suggest_pick == Some(i);
                                div()
                                    .id(("search-suggestion", i))
                                    .w_full()
                                    .px_2()
                                    .py(px(3.))
                                    .rounded_sm()
                                    .flex()
                                    .items_center()
                                    .text_sm()
                                    .text_color(themed(TEXT))
                                    .when(selected, |d| d.bg(themed(HOVER)))
                                    .hover(|d| d.bg(themed(HOVER)))
                                    .cursor_pointer()
                                    .child(div().flex_1().min_w_0().truncate().child(text.clone()))
                                    // Search on press, before a focus change can remove the list.
                                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                                        this.select_suggestion(mouse_text.clone(), window, cx)
                                    }))
                                    .on_click_hinted(&self.hint_reg(), cx, move |this, _, window, cx| {
                                        this.select_suggestion(text.clone(), window, cx)
                                    })
                            })),
                    )
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_2()
                        .pb(px(2.))
                        .child(
                            self.chip(
                                "search-filters-toggle",
                                if active_filters > 0 { format!("Filters ({active_filters})") } else { "Filters".to_string() },
                                self.search_filters_open,
                            )
                            .tooltip(tip_left("Choose sort, uploaded date, length and type"))
                            .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                                this.search_filters_open = !this.search_filters_open;
                                cx.notify();
                            }),
                        )
                        .when(active_filters > 0, |d| {
                            d.child(
                                self.chip("search-filters-reset", "Reset filters", false)
                                    .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                                        this.search_filter = yt::SearchFilter::default();
                                        this.search_filters_open = false;
                                        if !this.query.trim().is_empty() {
                                            this.run_search(cx);
                                        }
                                        cx.notify();
                                    }),
                            )
                        })
                        .child(div().flex_1())
                        .child(div().text_xs().text_color(themed(MUTED)).child(if self.search_filters_open {
                            "Pick an option"
                        } else {
                            "Search filters"
                        })),
                )
                .children(filter_panel)
        } else {
            div()
            .flex()
            .items_center()
            .px_2()
            .border_b_1()
            .border_color(themed(BORDER))
            .children(tabs.into_iter().map(|(label, tab)| {
                let button = tab_button(label, self.tab == tab);
                // Signed out, the way in is the last tab; say what it does.
                let button = if !auth && !self.local_data() && tab == Tab::Settings {
                    button.tooltip(tip_left("Connect your YouTube account (Settings)"))
                } else {
                    button
                };
                button.on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| this.select_tab(tab, cx))
            }))
            .when(!hidden_tabs.is_empty(), |d| {
                d.child(
                    div()
                        .id("tab-overflow")
                        .ml_1()
                        .p(px(7.))
                        .rounded_md()
                        .cursor_pointer()
                        .when(self.tab_overflow, |d| d.bg(themed(HOVER)))
                        .hover(|d| d.bg(themed(HOVER)))
                        .child(svg().path(icons::path("more")).size(px(16.)).text_color(if self.tab_overflow { themed(ACCENT_TEXT) } else { themed(MUTED) }))
                        .when(!self.tab_overflow, |d| d.tooltip(tip_left(overflow_tip)))
                        .on_click_hinted(&self.hint_reg(), cx, |this, _, window, cx| {
                            if this.tab_overflow {
                                this.close_tab_overflow();
                            } else {
                                this.open_tab_overflow();
                            }
                            window.focus(&this.root_focus);
                            cx.notify();
                        }),
                )
            })
            .child(div().flex_1())
            .child(
                header_icon("search-open", "search")
                    .tooltip(tip_left("Search (/)"))
                    .on_click_hinted(&self.hint_reg(), cx, |this, _, window, cx| this.open_search(window, cx)),
            )
            .when(!narrow_header, |d| {
                d.child({
                    let icon = svg().path(icons::path("refresh")).size(px(16.)).text_color(themed(MUTED));
                    let icon = if self.tab_loading() {
                        // Spins while the current list loads.
                        icon.with_animation("refresh-spin", Animation::new(Duration::from_millis(900)).repeat(), |s, t| {
                            s.with_transformation(Transformation::rotate(radians(t * std::f32::consts::TAU)))
                        })
                        .into_any_element()
                    } else {
                        icon.into_any_element()
                    };
                    div()
                        .id("refresh")
                        .ml_2()
                        .p(px(7.))
                        .rounded_md()
                        .cursor_pointer()
                        .hover(|d| d.bg(themed(HOVER)))
                        .child(icon)
                        .tooltip(tip_left("Refresh list"))
                        .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.load_tab(cx))
                })
            })
            .child(
                div()
                    .id("cinematic")
                    .ml_1()
                    .p(px(7.))
                    .rounded_md()
                    .cursor_pointer()
                    .when(self.cinematic, |d| d.bg(themed(HOVER)))
                    .hover(|d| d.bg(themed(HOVER)))
                    .child(svg().path(icons::path("cinematic")).size(px(16.)).text_color(if self.cinematic { themed(ACCENT_TEXT) } else { themed(MUTED) }))
                    .tooltip(tip_left(if self.cinematic { "Restore previous layout (z)" } else { "Cinematic viewing mode (z)" }))
                    .on_click_hinted(&self.hint_reg(), cx, |this, _, window, cx| this.toggle_cinematic_mode(window, cx)),
            )
            .child(
                div()
                    .id("settings")
                    .ml_1()
                    .px(px(7.))
                    .py(px(9.))
                    .cursor_pointer()
                    .border_b_2()
                    .border_color(if self.tab == Tab::Settings { themed(ACCENT).into() } else { Hsla::transparent_black() })
                    .child(svg().path(icons::path("settings")).size(px(16.)).text_color(if self.tab == Tab::Settings {
                        themed(TEXT)
                    } else {
                        themed(MUTED)
                    }))
                    .tooltip(tip_left("Settings"))
                    .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.select_tab(Tab::Settings, cx)),
            )
        };

        // Search mode includes the filter panel; the normal header keeps its fixed height.
        let header = if self.searching { header.flex_none() } else { header.h(px(HEADER_H)).flex_none() };
        let header_bar = if self.tab_loading() {
            loading_bar("list-loading").into_any_element()
        } else {
            div().h(px(2.)).into_any_element()
        };
        let tool_warning = (!self.tools_missing.is_empty()).then(|| {
            div()
                .id("tool-warning")
                .flex_none()
                .px_3()
                .py_2()
                .border_b_1()
                .border_color(themed(BORDER))
                .bg(themed(HOVER))
                .text_sm()
                .text_color(themed(TEXT))
                .children(self.tools_missing.iter().map(|line| div().child(line.clone())))
        });
        let show_left_rail = (self.left_collapsed || side_picker) && layout.left_w <= 25.5;
        let show_right_rail = self.right_collapsed && !side_picker && layout.right_w <= 25.5;
        let left = div()
            .flex()
            .flex_col()
            .min_w_0()
            .w_full()
            .h_full()
            .child(header)
            .children(tool_warning)
            .child(header_bar)
            .child(div().flex().flex_col().flex_1().min_h_0().child(self.render_list(window, cx)))
;
        let player_w = layout.right_w;
        let player = div().flex().flex_col().min_h_0().child(self.render_player(player_w, cx));
        let right = div().relative().flex().flex_col().size_full().min_w_0().bg(themed(PANEL));
        // Windows already has a title bar; a second row of window buttons just duplicates it.
        let right = if self.settings.window_buttons && !cfg!(windows) {
            let control = |id: &'static str, icon: &'static str, tooltip: &'static str, hover: u32, color: u32| {
                div()
                    .id(id)
                    .p(px(7.))
                    .rounded_md()
                    .cursor_pointer()
                    .hover(move |d| d.bg(themed(hover)))
                    .child(svg().path(icons::path(icon)).size(px(14.)).text_color(themed(color)))
                    .tooltip(tip(tooltip))
            };
            right.child(
                div()
                    .flex()
                    .justify_end()
                    .items_center()
                    .h(px(HEADER_H))
                    .flex_none()
                    .px_2()
                    .border_b_1()
                    .border_color(themed(BORDER))
                    .child(control("win-min", "minimize", "Minimize", HOVER, MUTED).on_click(|_, window, _| window.minimize_window()))
                    .child(control("win-max", "maximize", "Maximize", HOVER, MUTED).on_click(|_, window, _| window.zoom_window()))
                    .child(control("win-close", "close", "Close", ACCENT, ON_ACCENT).on_click(cx.listener(|this, _, window, cx| this.request_close(window, cx)))),
            )
        } else {
            right
        };
        let show_recs = self.settings.recommendations;
        let show_comments = self.comments_on();
        let show_desc = self.description_on();
        let show_later = self.watch_later_on();
        let has_lower = show_recs || !self.up_next.is_empty() || show_comments || show_desc || show_later;
        let right = if self.cinematic && !self.cinematic_queue_open {
            // Cinematic: playback owns the column and the queue stays one click away.
            right.child(player.flex_1()).child(self.render_cinematic_strip(cx))
        } else if (has_lower || self.cinematic) && !self.player_full {
            let lower = match self.lower {
                Lower::Description if show_desc => Lower::Description,
                Lower::Comments if show_comments => Lower::Comments,
                Lower::WatchLater if show_later => Lower::WatchLater,
                Lower::Comments | Lower::WatchLater | Lower::Recommended | Lower::Description if show_recs => Lower::Recommended,
                _ => Lower::UpNext,
            };
            let body = match lower {
                Lower::Description => self.render_description(cx),
                Lower::Comments => self.render_comments(window, cx),
                Lower::WatchLater => self.render_watch_later(cx),
                Lower::Recommended => self.render_recs(cx),
                Lower::UpNext if self.up_next.is_empty() => self.status("Nothing queued. Hover a video and press + to add it."),
                Lower::UpNext => {
                    let list = self.video_list("up-next", &self.up_next.clone(), None, None, cx);
                    let n = self.up_next.len();
                    let save = (self.cfg.has_auth() || self.local_data()).then(|| self.playlist_name_chip("Save as playlist", true, window, cx));
                    let cast = self.cast_available().then(|| {
                        self.chip("up-next-cast", format!("Cast all {n}"), true).on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                            let videos = this.up_next.clone();
                            this.cast_list(None, videos, cx);
                        })
                    });
                    if save.is_some() || cast.is_some() {
                        div()
                            .flex()
                            .flex_col()
                            .size_full()
                            .child(div().flex().flex_none().gap_2().px_3().py_1().children(save).children(cast))
                            .child(div().flex().flex_col().flex_1().min_h_0().child(list))
                            .into_any_element()
                    } else {
                        list
                    }
                }
            };
            right
                .child(
                    player
                        .h(if self.lower_full { px(0.).into() } else { relative(self.player_fraction()) })
                        .overflow_hidden()
                        .flex_none(),
                )
                .child(divider("split-player", Split::Player, cx))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .px_2()
                        .border_b_1()
                        .border_color(themed(BORDER))
                        .when(show_recs, |d| {
                            d.child(
                                tab_button("Recommended", lower == Lower::Recommended).on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                                    this.show_lower(Lower::Recommended, cx);
                                }),
                            )
                        })
                        .when(show_desc, |d| {
                            d.child(tab_button("Description", lower == Lower::Description).on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                                this.show_lower(Lower::Description, cx);
                            }))
                        })
                        .when(show_later, |d| {
                            let label = match &self.watch_later {
                                Load::Ready(v) if !v.is_empty() => format!("Watch later ({})", v.len()),
                                _ => "Watch later".to_string(),
                            };
                            d.child(tab_button(label, lower == Lower::WatchLater).on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                                this.show_lower(Lower::WatchLater, cx);
                            }))
                        })
                        .when(show_comments, |d| {
                            d.child(tab_button("Comments", lower == Lower::Comments).on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                                this.show_lower(Lower::Comments, cx);
                            }))
                        })
                        .child(
                            tab_button(
                                if self.up_next.is_empty() { "Up next".to_string() } else { format!("Up next ({})", self.up_next.len()) },
                                lower == Lower::UpNext,
                            )
                            .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                                this.show_lower(Lower::UpNext, cx);
                            }),
                        )
                        .when(self.cinematic, |d| {
                            d.child(div().flex_1()).child(
                                self.chip("cinematic-collapse", "Collapse queue", false)
                                    .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.toggle_cinematic_queue(cx)),
                            )
                        }),
                )
                .child(div().flex().flex_col().flex_1().min_h_0().child(body))
        } else {
            right.child(player.flex_1())
        };
        let right = if let Some(picker) = (!side_picker).then_some(self.picker).flatten() {
            right.child(self.render_picker(picker, window, cx, false))
        } else {
            right
        };

        // Nothing focused (e.g. after leaving a text field): give focus back to the root so
        // keyboard shortcuts keep working.
        if window.focused(cx).is_none() {
            window.focus(&self.root_focus);
        }
        let key = self.left_key();
        if key != self.vim_list {
            // Remember where we were in the old list; come back to the new list's last spot.
            self.vim_positions.insert(std::mem::take(&mut self.vim_list), self.vim_cursor);
            self.vim_cursor = self.vim_positions.get(&key).copied().unwrap_or(0);
            self.vim_list = key;
            self.list_filter.clear();
            let history_row = (self.tab == Tab::History)
                .then(|| self.vim_cursor.checked_sub(self.continue_rows()))
                .flatten()
                .map(|ix| self.history_row_index(ix));
            match history_row {
                Some(row) => self.history_list.scroll_to_reveal_item(row),
                None => self.vim_scroll.scroll_to_item(self.vim_cursor, ScrollStrategy::Center),
            }
        }
        if self.picker.is_some() || self.channel_menu.is_some() || self.playlist_menu.is_some() {
            self.kb_focus = None;
        }
        // The ring follows its element if the layout moved it since the last frame. A layout
        // just restored by Cinematic already put it back, so skip the stale target once.
        if self.kb_focus.is_some() && !self.kb_hold {
            let targets = self.kb_targets(window);
            self.kb_focus = self.kb_current(&targets).map(|i| targets[i].0).or(self.kb_focus);
        }
        self.kb_hold = false;
        let kb_ring = (!self.quick_jump).then_some(self.kb_focus).flatten().map(|b| {
            let win = window.viewport_size();
            let x = (b.origin.x - px(2.)).max(px(0.));
            let y = (b.origin.y - px(2.)).max(px(0.));
            let right = (b.origin.x + b.size.width + px(2.)).min(win.width);
            let bottom = (b.origin.y + b.size.height + px(2.)).min(win.height);
            div()
                .absolute()
                .left(x)
                .top(y)
                .w((right - x).max(px(0.)))
                .h((bottom - y).max(px(0.)))
                .rounded_md()
                .border_2()
                .border_color(themed(FOCUS))
        });
        // Collected again during this frame's paint (see hint_target).
        self.hint_targets.borrow_mut().clear();
        self.menu_hint_targets.borrow_mut().clear();
        let hint_overlay = self.hints.as_ref().map(|(targets, typed)| hint_labels(targets, typed));
        let sheet = self.show_keys.then(|| self.render_cheatsheet(cx));
        let welcome = self.welcome_visible().then(|| self.render_welcome(window, cx));
        let show_tabs = self.workspace_tabs_visible();
        let tabs = show_tabs.then(|| self.workspace_tab_strip(cx));
        let mut main = div().flex().flex_1().min_w_0().min_h_0();
        if layout.left_w > 0.5 {
            let child = if show_left_rail {
                div()
                    .id("show-left-pane")
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(themed(PANEL))
                    .border_r_1()
                    .border_color(themed(BORDER))
                    .cursor_pointer()
                    .hover(|d| d.bg(themed(HOVER)))
                    .child(svg().path(icons::path("chevron-right")).size(px(14.)).text_color(themed(MUTED)))
                    .tooltip(tip(if side_picker { "Show left column and close picker" } else { "Show left column (b)" }))
                    .on_click_hinted(&self.hint_reg(), cx, move |this, _, window, cx| {
                        if side_picker {
                            this.close_picker(window, cx);
                        } else {
                            this.toggle_left_collapsed(cx);
                        }
                    })
                    .into_any_element()
            } else {
                left.into_any_element()
            };
            main = main.child(
                div().flex_none().w(px(layout.left_w)).h_full().overflow_hidden().child(child),
            );
        }
        if layout.divider_w > 0.5 {
            main = main.child(
                div().flex_none().w(px(layout.divider_w)).h_full().overflow_hidden()
                    .child(divider("split-columns", Split::Columns, cx)),
            );
        }
        if layout.right_w > 0.5 {
            let child = if show_right_rail {
                div()
                    .id("show-right-pane")
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(themed(PANEL))
                    .border_l_1()
                    .border_color(themed(BORDER))
                    .cursor_pointer()
                    .hover(|d| d.bg(themed(HOVER)))
                    .child(svg().path(icons::path("chevron-left")).size(px(14.)).text_color(themed(MUTED)))
                    .tooltip(tip("Show right column (B)"))
                    .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.toggle_right_collapsed(cx))
                    .into_any_element()
            } else {
                right.into_any_element()
            };
            main = main.child(
                div().flex_none().w(px(layout.right_w)).h_full().overflow_hidden().child(child),
            );
        }
        if layout.picker_w > 0.5 {
            if let Some(picker) = self.picker.or(self.closing_picker) {
                let panel = self.render_picker(picker, window, cx, true);
                let panel_w = Self::side_picker_width(content_w);
                main = main.child(
                    div()
                        .id("picker-side-panel")
                        .flex_none()
                        .w(px(layout.picker_w))
                        .h_full()
                        .flex()
                        .justify_end()
                        .overflow_hidden()
                        .border_l_1()
                        .border_color(themed(BORDER))
                        .child(div().flex_none().w(px(panel_w)).h_full().child(panel)),
                );
            }
        }
        let vertical = self.settings.tab_position.vertical();
        let after = matches!(self.settings.tab_position, store::TabPosition::Bottom | store::TabPosition::Right);
        let shell = if show_tabs && vertical {
            div().flex().flex_row()
        } else if show_tabs {
            div().flex().flex_col()
        } else {
            div().flex()
        };
        let shell = match (show_tabs, tabs) {
            (true, Some(tabs)) if after => shell.child(main).child(tabs),
            (true, Some(tabs)) => shell.child(tabs).child(main),
            _ => shell.child(main),
        };
        div()
            .size_full()
            .relative()
            .flex()
            .font_family(FONT_UI)
            .track_focus(&self.root_focus)
            .capture_key_down(cx.listener(Self::capture_shortcut))
            .on_key_down(cx.listener(Self::shortcut))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.kb_focus.take().is_some() {
                        cx.notify();
                    }
                    // Pressed off any text: the selection goes (a press on text sets its own
                    // first — that block is deeper in the tree, and presses bubble outwards).
                    // Read text_press without consuming it; the root's mouse-up will clear it.
                    let on_text = this.text_press;
                    if !on_text && this.text_sel.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .bg(themed(BG))
            .text_color(themed(TEXT))
            .child(shell.size_full())
            .children(self.render_workspace_tabs_menu(window, cx))
            .children(self.render_tab_overflow_menu(window, cx))
            .children(self.render_channel_menu(window, cx))
            .children(self.render_video_menu(window, cx))
            .children(self.render_playlist_menu(window, cx))
            .children(kb_ring)
            .children(self.render_queue_prompt(window, cx))
            .children(self.render_quit_prompt(cx))
            .children(self.render_clear_downloads_prompt(cx))
            .children(self.render_delete_download_prompt(cx))
            .children(self.render_toasts(cx))
            .children(sheet)
            .children(hint_overlay)
            .children(welcome)
            .children(self.render_quick_jump(window, cx))
            // While dragging, X keeps sending us pointer events even over mpv's window.
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, window, cx| {
                // A text selection grows with the drag wherever the pointer goes — past the
                // block's edges, where the block's own handler can't follow it. Only while
                // the press is down (text_press); a plain move after release must not extend.
                this.text_drag(e.position, cx);
                let Some(split) = this.dragging else { return };
                if this.cinematic && !matches!(split, Split::Continue | Split::Downloads) {
                    this.dragging = None;
                    return;
                }
                let (content_x, content_y, content_w, content_h) = this.workspace_content_bounds(window);
                match split {
                    Split::Columns => {
                        // Dragged to an edge: hide that column, keeping the width for later.
                        let at = (f32::from(e.position.x) - content_x) / content_w.max(1.);
                        this.left_collapsed = at < 0.08;
                        this.right_collapsed = at > 0.92;
                        if !this.left_collapsed && !this.right_collapsed {
                            this.settings.split = at.clamp(0.2, 0.8);
                        }
                        this.sync_embed();
                    }
                    Split::Player => {
                        let at = (f32::from(e.position.y) - content_y) / content_h.max(1.);
                        this.settings.player = at.clamp(0.02, 0.9);
                        this.lower_full = false;
                        this.player_full = false;
                    }
                    Split::Continue => {
                        let (y, h) = this.drag_from;
                        let row_h = video_row_h(this.settings.compact_rows);
                        let max = (content_h - 250.).max(row_h);
                        this.settings.continue_height = (h + f32::from(e.position.y) - y).clamp(row_h, max);
                    }
                    Split::Downloads => {
                        let (y, h) = this.drag_from;
                        let row_h = DOWNLOAD_JOB_ROW_H;
                        let max = (content_h - 250.).max(row_h);
                        this.settings.downloads_queue_height = (h + f32::from(e.position.y) - y).clamp(row_h, max);
                    }
                }
                cx.notify();
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.text_release();
                    if this.dragging.take().is_some() {
                        this.settings.save();
                    }
                }),
            )
    }
}

impl GpuTube {
    /// The video area: thumbnail underneath, mpv's embedded window placed on top of it.
    pub(crate) fn screen(&mut self, video: &Video, full: bool, cx: &mut Context<Self>) -> gpui::Div {
        let mut screen = div()
            .relative()
            // A cache hit means a file exists. GPUI may still be decoding it,
            // or the file may be unreadable. Keep one backdrop throughout.
            .bg(themed(HOVER))
            .overflow_hidden()
            .on_mouse_down(MouseButton::Right, cx.listener(|this, ev: &gpui::MouseDownEvent, window, cx| {
                if this.current.is_some() {
                    this.open_player_context_menu_at(ev.position, window, cx);
                    cx.stop_propagation();
                }
            }));
        if full {
            screen = screen.size_full();
        } else {
            // Fills the player section; mpv letterboxes the video inside.
            screen = screen.w_full().flex_1().min_h_0();
        }
        if let Thumb::Ready(path) = self.thumb(&video.id, Some(video.thumb_url()), cx) {
            screen = screen.child(img(path).size_full().object_fit(ObjectFit::Contain));
        }
        // Keep the indicator underneath the canvas so the first frame covers
        // both it and the poster in the same paint. No second pulse behind it.
        let waiting = self.loading
            || self.embed.as_ref().is_some_and(|e| e.borrow().waiting_for_picture());
        if waiting && !self.pip && self.casting.is_none() && self.playback_error.is_none() {
            let indicator = if self.settings.reduce_motion {
                div()
                    .rounded_full()
                    .bg(gpui::black().opacity(0.65))
                    .px(px(14.))
                    .py(px(7.))
                    .text_sm()
                    .text_color(gpui::white())
                    .child("Loading…")
                    .into_any_element()
            } else {
                svg()
                    .path(icons::path("loader"))
                    .size(px(34.))
                    .text_color(gpui::white())
                    .with_animation(
                        "screen-spin",
                        Animation::new(Duration::from_millis(900)).repeat(),
                        |s, t| s.with_transformation(Transformation::rotate(radians(t * std::f32::consts::TAU))),
                    )
                    .into_any_element()
            };
            screen = screen.child(
                div()
                    .id("screen-loading")
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(gpui::black().opacity(0.28))
                    .child(indicator),
            );
        }
        if let Some(embed) = self.embed.clone() {
            let clip_to_previous = self.embed_clip;
            let place_seq = self.embed_place_seq.clone();
            screen = screen.child(
                canvas(|_, _, _| {}, move |b, _, window, cx| {
                    let gpu = embed.borrow().draws_in_gpui();
                    if gpu {
                        embed.borrow_mut().paint_gpu_video(window, b);
                        return;
                    }
                    let s = window.scale_factor();
                    let px = |v: gpui::Pixels| (f32::from(v) * s).round();
                    let x = px(b.origin.x) as i32;
                    let y = px(b.origin.y) as i32;
                    let r = px(b.origin.x + b.size.width) as i32;
                    let bot = px(b.origin.y + b.size.height) as i32;
                    let (w, h) = ((r - x).max(0) as u32, (bot - y).max(0) as u32);
                    let embed = embed.clone();
                    let seq = place_seq.get().wrapping_add(1);
                    place_seq.set(seq);
                    // A native X11 child sits above the GPU surface. Move it only after
                    // this frame is presented so it stays aligned with animated panels.
                    window.defer(cx, move |_, _| {
                        if place_seq.get() == seq {
                            embed.borrow_mut().place(x, y, w, h, s, clip_to_previous);
                        }
                    });
                })
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );
        }
        if self.pip {
            screen = screen.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .bg(gpui::black().opacity(0.7))
                    .child(div().text_sm().text_color(themed(TEXT)).child("Playing in picture-in-picture"))
                    .child(
                        self.chip("pip-back", "Bring it back here", true)
                            .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.toggle_pip(cx)),
                    ),
            );
        }
        if let Some(c) = &self.casting {
            let (name, status) = (c.name.clone(), c.status.clone());
            let line = match &status {
                Some(s) if s.playing => format!("{} / {}", fmt_duration(s.position), fmt_duration(s.duration)),
                _ => "Starting…".to_string(),
            };
            let listed = self.casting.as_ref().is_some_and(|c| c.listed);
            let queue_line = status.as_ref().and_then(|s| s.queue).map(|(i, n)| format!("{} of {n}", i + 1));
            let now_title = status.as_ref().map(|s| s.title.clone()).filter(|t| !t.is_empty());
            let paused = status.as_ref().is_some_and(|s| s.paused);
            screen = screen.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .bg(gpui::black().opacity(0.85))
                    .child(div().text_sm().text_color(themed(TEXT)).child(format!("Casting to {name}")))
                    .children(queue_line.map(|q| div().text_xs().text_color(themed(MUTED)).child(q)))
                    .children(now_title.map(|t| div().max_w(px(420.)).px_4().text_sm().text_color(themed(TEXT)).truncate().child(t)))
                    .child(div().text_xs().text_color(themed(MUTED)).child(line))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .when(listed, |d| {
                                d.child(
                                    self.chip("cast-prev", "Previous", true)
                                        .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.next_prev(false, cx)),
                                )
                            })
                            .child(
                                self.chip("cast-back", "−10s", status.is_some())
                                    .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.seek_by(-10., cx)),
                            )
                            .child(
                                self.chip("cast-pause", if paused { "Play" } else { "Pause" }, status.is_some())
                                    .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.pause_toggle(cx)),
                            )
                            .child(
                                self.chip("cast-fwd", "+10s", status.is_some())
                                    .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.seek_by(10., cx)),
                            )
                            .when(listed, |d| {
                                d.child(
                                    self.chip("cast-next", "Next", true)
                                        .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.next_prev(true, cx)),
                                )
                            })
                            .child(
                                self.chip("cast-stop", "Stop", true)
                                    .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.stop_cast(cx)),
                            ),
                    )
                    .child(
                        self.chip("cast-here", "Back to this screen", true)
                            .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.end_cast("Cast view closed, it keeps playing there", cx)),
                    ),
            );
        }
        // Nothing playing yet (e.g. after startup): clicking the picture starts it. The playback
        // buttons under the video are replaced by the hover bar, which exists only in mpv's window.
        if !full && !self.pip && !self.loading && self.state.is_none() && self.playback_error.is_none() && self.hover_controls() {
            let v = video.clone();
            screen = screen.child(
                div().id("screen-play").absolute().top_0().left_0().size_full().child(
                    div()
                        .id("screen-play-btn")
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .bg(gpui::black().opacity(0.32))
                        .hover(|d| d.bg(gpui::black().opacity(0.4)))
                        .child(svg().path(icons::path("play")).size(px(72.)).text_color(gpui::white()))
                        .on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| this.play(v.clone(), None, cx)),
                ),
            );
        }
        // mpv in this process has no window to get the pointer from: the app passes it on.
        if let (Some(embed), true) = (self.embed.clone(), self.player.needs_pointer() && self.state.is_some() && self.casting.is_none() && !self.pip) {
            let at = {
                let embed = embed.clone();
                move |p: gpui::Point<gpui::Pixels>, window: &Window| {
                    embed.borrow().video_point(f32::from(p.x), f32::from(p.y), window.scale_factor())
                }
            };
            let (at_move, at_down) = (at.clone(), at);
            screen = screen.child(
                div()
                    .id("screen-pointer")
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .on_mouse_move(cx.listener(move |this, ev: &gpui::MouseMoveEvent, window, _| {
                        this.player.pointer(Some(at_move(ev.position, window)), None, false);
                    }))
                    .on_hover(cx.listener(|this, hovered: &bool, _, _| {
                        if !*hovered {
                            this.player.pointer(None, None, false);
                        }
                    }))
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener({
                            let at = at_down.clone();
                            move |this, ev: &gpui::MouseDownEvent, window, _| {
                                this.flush_steps();
                                this.player.pointer(Some(at(ev.position, window)), Some(0), ev.click_count > 1);
                            }
                        }),
                    )
                    .on_mouse_down(
                        gpui::MouseButton::Right,
                        cx.listener(move |this, ev: &gpui::MouseDownEvent, window, _| {
                            this.player.pointer(Some(at_down(ev.position, window)), Some(2), false);
                        }),
                    ),
            );
        }
        if let Some(error) = self.playback_error.clone() {
            let open_video = video.clone();
            let report = playback_error_report(video, &error);
            screen = screen.child(
                div()
                    .id("playback-error")
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2()
                    .p_3()
                    .bg(gpui::black().opacity(0.9))
                    .child(
                        div()
                            .id("playback-error-body")
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_2()
                            .pt_1()
                            .pb_1()
                            .child(svg().path(icons::path("alert")).flex_none().size(px(30.)).text_color(gpui::white()))
                            .child(
                                div()
                                    .flex_none()
                                    .max_w(px(600.))
                                    .text_center()
                                    .whitespace_normal()
                                    .text_size(px(16.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(gpui::white())
                                    .child(error.title.clone()),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .max_w(px(600.))
                                    .text_center()
                                    .whitespace_normal()
                                    .text_size(px(12.5))
                                    .text_color(gpui::white().opacity(0.9))
                                    .child(error.explanation.clone()),
                            )
                            .when_some(error.detail.clone(), |d, detail| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .max_w(px(600.))
                                        .px_2()
                                        .py_1()
                                        .rounded_md()
                                        .bg(gpui::white().opacity(0.12))
                                        .text_size(px(11.))
                                        .text_color(gpui::white().opacity(0.72))
                                        .whitespace_normal()
                                        .child(format!("Player detail: {detail}")),
                                )
                            })
                            .scrollbar(self.settings.scrollbars),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .flex_wrap()
                            .justify_center()
                            .gap_2()
                            .child(
                                div()
                                    .id("playback-retry")
                                    .px_4()
                                    .py(px(6.))
                                    .rounded_full()
                                    .bg(gpui::white())
                                    .text_color(gpui::black())
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .cursor_pointer()
                                    .hover(|d| d.opacity(0.86))
                                    .child("Retry")
                                    .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.retry_playback(cx);
                                    }),
                            )
                            .child(
                                div()
                                    .id("playback-open-browser")
                                    .px_4()
                                    .py(px(6.))
                                    .rounded_full()
                                    .bg(gpui::white().opacity(0.16))
                                    .text_color(gpui::white())
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .cursor_pointer()
                                    .hover(|d| d.bg(gpui::white().opacity(0.24)))
                                    .child("Open in browser")
                                    .on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.open_video_in_browser(&open_video, cx);
                                    }),
                            )
                            .child(
                                div()
                                    .id("playback-copy-error")
                                    .px_4()
                                    .py(px(6.))
                                    .rounded_full()
                                    .bg(gpui::white().opacity(0.16))
                                    .text_color(gpui::white())
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .cursor_pointer()
                                    .hover(|d| d.bg(gpui::white().opacity(0.24)))
                                    .child("Copy error")
                                    .on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        cx.write_to_clipboard(ClipboardItem::new_string(report.clone()));
                                        this.notice = Some("Error details copied".into());
                                        this.notice_seen = None;
                                        cx.notify();
                                    }),
                            ),
                    ),
            );
        }
        screen
    }
}
