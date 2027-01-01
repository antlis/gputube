use super::*;

impl GpuTube {
    /// Confirmation for clearing completed entries only; the files stay on disk.
    pub(crate) fn render_clear_downloads_prompt(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        if !self.confirm_clear_downloads {
            return None;
        }
        let count = self.library.len();
        let first_title = self.library.first().map(|s| s.video.title.clone()).unwrap_or_default();
        let subject = if count > 1 { format!("{first_title} and {} more", count - 1) } else { first_title };
        let note = if count == 1 {
            "Remove 1 download from this list. The file stays on disk.".to_string()
        } else {
            format!("Remove {count} downloads from this list. Files stay on disk.")
        };
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .child(div().id("clear-downloads-backdrop").absolute().top_0().left_0().size_full().occlude().bg(gpui::black().opacity(0.5)))
                .child(
                    div().absolute().top_0().left_0().size_full().flex().items_center().justify_center().child(
                        fade_in(
                            "clear-downloads-fade",
                            self.settings.reduce_motion,
                            div()
                                .id("clear-downloads-prompt")
                                .occlude()
                                .w(px(420.))
                                .p_4()
                                .flex()
                                .flex_col()
                                .gap_3()
                                .rounded_md()
                                .bg(themed(HOVER))
                                .border_1()
                                .border_color(themed(BORDER))
                                .shadow_lg()
                                .child(div().text_color(themed(TEXT)).child("Clear download list?"))
                                .child(div().text_sm().text_color(themed(MUTED)).line_clamp(2).child(subject))
                                .child(div().text_xs().text_color(themed(MUTED)).child(note))
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap_2()
                                        .child(
                                            self.chip("clear-downloads-confirm", "Clear list", false)
                                                .border_1()
                                                .border_color(themed(BORDER))
                                                .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                                                    this.approve_clear_downloads_list(cx);
                                                }),
                                        )
                                        .child(
                                            self.chip("clear-downloads-cancel", "Cancel", false)
                                                .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                                                    this.cancel_clear_downloads_list(cx);
                                                }),
                                        ),
                                ),
                        ),
                    ),
                ),
        )
    }

    pub(crate) fn render_delete_download_prompt(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let ids = self.confirm_delete_download.clone()?;
        let single = ids.len() == 1;
        let first_title = ids.first()
            .and_then(|key| self.library.iter().find(|s| s.video.id == key.0 && s.kind == key.1))
            .map(|s| s.video.title.clone())
            .unwrap_or_default();
        let heading = if single { "Delete downloaded file?".to_string() } else { format!("Delete {} downloaded files?", ids.len()) };
        let subject = if single { first_title } else { format!("{first_title} and {} more", ids.len().saturating_sub(1)) };
        let note = if single { "This permanently removes the file from disk.".to_string() } else { format!("This permanently removes {} files from disk.", ids.len()) };
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .child(div().id("delete-download-backdrop").absolute().top_0().left_0().size_full().occlude().bg(gpui::black().opacity(0.5)))
                .child(
                    div().absolute().top_0().left_0().size_full().flex().items_center().justify_center().child(
                        fade_in(
                            "delete-download-fade",
                            self.settings.reduce_motion,
                            div()
                                .id("delete-download-prompt")
                                .occlude()
                                .w(px(420.))
                                .p_4()
                                .flex()
                                .flex_col()
                                .gap_3()
                                .rounded_md()
                                .bg(themed(HOVER))
                                .border_1()
                                .border_color(themed(BORDER))
                                .shadow_lg()
                                .child(div().text_color(themed(TEXT)).child(heading))
                                .child(div().text_sm().text_color(themed(MUTED)).line_clamp(2).child(subject))
                                .child(div().text_xs().text_color(themed(MUTED)).child(note))
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap_2()
                                        .child(
                                            self.chip("delete-download-yes", "Yes, delete", true)
                                                .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                                                    this.approve_delete_download(cx);
                                                }),
                                        )
                                        .child(
                                            self.chip("delete-download-no", "No, keep", false)
                                                .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                                                    this.cancel_delete_download(cx);
                                                }),
                                        ),
                                ),
                        ),
                    ),
                ),
        )
    }

    pub(crate) fn render_quit_prompt(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let name = self.casting.as_ref().filter(|_| self.quit_prompt)?.name.clone();
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .child(div().id("quit-backdrop").absolute().top_0().left_0().size_full().occlude().bg(gpui::black().opacity(0.5)))
                .child(
                    div().absolute().top_0().left_0().size_full().flex().items_center().justify_center().child(
                        fade_in("quit-prompt-fade", self.settings.reduce_motion, div()
                            .id("quit-prompt")
                            .occlude()
                            .w(px(340.))
                            .p_4()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .rounded_md()
                            .bg(themed(HOVER))
                            .border_1()
                            .border_color(themed(BORDER))
                            .shadow_lg()
                            .child(div().text_sm().text_color(themed(TEXT)).child(format!("Still casting to {name}")))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_2()
                                    .child(
                                        self.chip("quit-stop", format!("Stop {name} and quit"), true)
                                            .on_click_hinted(&self.hint_reg(), cx, |this, _, window, _| this.quit_cast(true, window)),
                                    )
                                    .child(
                                        self.chip("quit-keep", "Keep playing and quit", true)
                                            .on_click_hinted(&self.hint_reg(), cx, |this, _, window, _| this.quit_cast(false, window)),
                                    )
                                    .child(self.chip("quit-cancel", "Cancel", true).on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                                        this.quit_prompt = false;
                                        cx.notify();
                                    })),
                            ),
                        ),
                    ),
                ),
        )
    }

    /// A Play-all request when Up next already holds videos: prompt instead of silently
    /// replacing the queue. Keys K (keep), R (replace), Esc (cancel) mirror the buttons.
    pub(crate) fn render_queue_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<gpui::Div> {
        self.queue_prompt.as_ref()?;
        if !self.queue_prompt_focused {
            self.queue_prompt_focused = true;
            window.focus(&self.queue_prompt_focus);
        }
        let prompt = self.queue_prompt.as_ref()?;
        let n = self.up_next.len();
        let plural = if n == 1 { "" } else { "s" };
        let title = format!("Play {}?", prompt.label);
        let detail = format!(
            "Up next has {n} video{plural}. Keep it queued after this playlist, or replace it."
        );
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .child(
                    div()
                        .id("queue-prompt-backdrop")
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .occlude()
                        .bg(gpui::black().opacity(0.5))
                        .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.cancel_queue_prompt(window, cx))),
                )
                .child(
                    div().absolute().top_0().left_0().size_full().flex().items_center().justify_center().child(
                        fade_in("queue-prompt-fade", self.settings.reduce_motion, div()
                            .id("queue-prompt")
                            .track_focus(&self.queue_prompt_focus)
                            .on_key_down(cx.listener(Self::queue_prompt_key))
                            .occlude()
                            .w(px(460.))
                            .p_4()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .rounded_md()
                            .bg(themed(HOVER))
                            .border_1()
                            .border_color(themed(BORDER))
                            .shadow_lg()
                            .child(div().text_sm().font_weight(gpui::FontWeight::MEDIUM).text_color(themed(TEXT)).child(title))
                            .child(div().text_sm().text_color(themed(MUTED)).child(detail))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_2()
                                    .child(
                                        self.chip("queue-keep", "Keep Up next and play (K)", true)
                                            .on_click_hinted(&self.hint_reg(), cx, |this, _, window, cx| this.resolve_queue_prompt(true, window, cx)),
                                    )
                                    .child(
                                        self.chip("queue-replace", "Replace Up next and play (R)", false)
                                            .on_click_hinted(&self.hint_reg(), cx, |this, _, window, cx| this.resolve_queue_prompt(false, window, cx)),
                                    )
                                    .child(
                                        self.chip("queue-cancel", "Cancel (Esc)", false)
                                            .on_click_hinted(&self.hint_reg(), cx, |this, _, window, cx| this.cancel_queue_prompt(window, cx)),
                                    ),
                            ),
                        ),
                    ),
                ),
        )
    }

    /// Overflow chooser for header tabs that do not fit in the current menu column.
    pub(crate) fn render_tab_overflow_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<gpui::Div> {
        if !self.tab_overflow {
            return None;
        }
        let (content_x, content_y, content_w, _) = self.workspace_content_bounds(window);
        let menu_w = if self.player_collapsed { content_w } else { content_w * self.menu_fraction() };
        let (_, hidden, _) = self.header_tabs_layout(menu_w);
        if hidden.is_empty() {
            self.close_tab_overflow();
            cx.notify();
            return None;
        }
        let menu_right = if self.menu_is_left() { content_x + menu_w } else { content_x + content_w };
        let left = (menu_right - 212.).max(content_x + 8.);
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .child(
                    div()
                        .id("tab-overflow-backdrop")
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .occlude()
                        .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                            this.close_tab_overflow();
                            window.focus(&this.root_focus);
                            cx.notify();
                        })),
                )
                .child(fade_in("tab-overflow-fade", self.settings.reduce_motion, div()
                        .id("tab-overflow-menu")
                        .absolute()
                        .left(px(left))
                        .top(px(content_y + HEADER_H))
                        .w(px(204.))
                        .py_1()
                        .rounded_md()
                        .bg(themed(HOVER))
                        .border_1()
                        .border_color(themed(BORDER))
                        .shadow_lg()
                        .occlude()
                        .children(hidden.into_iter().enumerate().map(|(i, (label, tab))| {
                            div()
                                .id(("tab-overflow-item", i))
                                .px_3()
                                .py_2()
                                .text_sm()
                                .cursor_pointer()
                                .text_color(if self.tab == tab { themed(TEXT) } else { themed(MUTED) })
                                .when(self.tab == tab, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                                .hover(|d| d.bg(themed(BORDER)).text_color(themed(TEXT)))
                                .child(label)
                                .on_click_hinted(&self.menu_hint_reg(), cx, move |this, _, window, cx| {
                                    this.close_tab_overflow();
                                    this.select_tab(tab, cx);
                                    window.focus(&this.root_focus);
                                })
                        })))),
        )
    }

    /// Notices, Undo and the sleep timer, in the bottom-right corner (under the controls they'd
    /// be covered by the lower pane when the player is short).
    pub(crate) fn render_toasts(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let lines: Vec<String> = self.notice.iter().cloned().chain(self.sleep_status()).collect();
        let undo = self.history_undo.as_ref().map(|u| {
            let message = u.message.clone();
            div()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(themed(HOVER))
                .border_1()
                .border_l_4()
                .border_color(themed(ACCENT))
                .shadow_lg()
                .flex()
                .items_center()
                .gap_3()
                .max_w(px(560.))
                .child(div().text_sm().text_color(themed(TEXT)).child(message))
                .child(
                    self.chip("history-undo", "Undo (Ctrl+Z)", true)
                        .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.undo_history_removal(cx)),
                )
                .into_any_element()
        });
        let rec_undo = self.rec_undo.as_ref().map(|u| {
            let message = u.message.clone();
            div()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(themed(HOVER))
                .border_1()
                .border_l_4()
                .border_color(themed(ACCENT))
                .shadow_lg()
                .flex()
                .items_center()
                .gap_3()
                .max_w(px(560.))
                .child(div().text_sm().text_color(themed(TEXT)).child(message))
                .child(
                    self.chip("recommendation-undo", "Undo", true)
                        .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.undo_recommendation_change(cx)),
                )
                .into_any_element()
        });
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        lines.hash(&mut hasher);
        self.history_undo.as_ref().map(|u| (&u.id, &u.message)).hash(&mut hasher);
        self.rec_undo.as_ref().map(|u| &u.message).hash(&mut hasher);
        let toast_box = || {
            div()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(themed(HOVER))
                .border_1()
                .border_l_4()
                .border_color(themed(ACCENT))
                .shadow_lg()
                .text_sm()
                .text_color(themed(TEXT))
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        for n in lines {
            let copy_text = n.clone();
            let is_notice = self.notice.as_deref() == Some(n.as_str());
            if is_notice {
                rows.push(
                    toast_box()
                        .max_w(px(560.))
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().flex_1().min_w_0().line_clamp(2).child(copy_text.clone()))
                        .child(
                            div()
                                .id("toast-copy")
                                .flex_none()
                                .size(px(22.))
                                .rounded_md()
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(|d| d.bg(themed(BORDER)))
                                .tooltip(tip_above("Copy message"))
                                .child(svg().path(icons::path("copy")).size(px(13.)).text_color(themed(MUTED)))
                                .on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
                                    this.notice_seen = None;
                                    cx.notify();
                                }),
                        )
                        .child(
                            div()
                                .id("toast-close")
                                .flex_none()
                                .size(px(22.))
                                .rounded_md()
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(|d| d.bg(themed(BORDER)))
                                .tooltip(tip_above("Dismiss"))
                                .child(svg().path(icons::path("close")).size(px(13.)).text_color(themed(MUTED)))
                                .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                                    this.notice = None;
                                    this.notice_seen = None;
                                    cx.notify();
                                }),
                        )
                        .into_any_element(),
                );
            } else {
                rows.push(toast_box().max_w(px(480.)).line_clamp(2).child(n).into_any_element());
            }
        }
        rows.extend(undo);
        rows.extend(rec_undo);
        (!rows.is_empty()).then(|| {
            let toast = div()
                .absolute()
                .bottom(px(if self.cinematic && !self.cinematic_queue_open { 52. } else { 16. }))
                .right(px(16.))
                .flex()
                .flex_col()
                .items_end()
                .gap_2()
                .children(rows);
            fade_in(("toast-fade", hasher.finish()), self.settings.reduce_motion, toast)
        })
    }

    fn playlist_picker_body(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let lists: Arc<[Group]> = self.save_targets().into();
        if lists.is_empty() {
            if self.playlists.groups.items().is_empty() || self.save_editable.is_none() {
                skeleton(Rows::Groups)
            } else {
                self.status("No matching playlists.")
            }
        } else {
            uniform_list(
                "save-list",
                lists.len(),
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    range
                        .map(|i| {
                            let g = lists[i].clone();
                            let cover = this.thumb_el(&g.id, g.thumb.clone(), 64., 36., px(4.), cx);
                            div()
                                .id(i)
                                .w_full()
                                .h(px(52.))
                                .px_4()
                                .flex()
                                .items_center()
                                .gap_3()
                                .text_sm()
                                .text_color(themed(TEXT))
                                .cursor_pointer()
                                .hover(|d| d.bg(themed(HOVER)))
                                .child(cover)
                                .child(div().truncate().child(g.title.clone()))
                                .on_click_hinted(&this.hint_reg(), cx, move |this, _, window, cx| this.save_to(g.clone(), window, cx))
                        })
                        .collect()
                }),
            )
            .flex_1()
            .scrollbar(self.settings.scrollbars)
            .into_any_element()
        }
    }

    /// The playlist and chapter pickers share focus, filtering controls and layout.
    pub(crate) fn render_picker(&mut self, picker: Picker, window: &mut Window, cx: &mut Context<Self>, side_panel: bool) -> AnyElement {
        let title = self.current.as_ref().map(|v| v.title.clone()).unwrap_or_default();
        let focused = self.picker_focus.is_focused(window);
        let chapters = self.chapter_list();
        let has_chapters = picker == Picker::Chapters && !chapters.is_empty();
        if picker == Picker::Chapters && !has_chapters && self.chapter_tab == ChapterTab::Chapters {
            self.chapter_tab = ChapterTab::Transcript;
        }
        let (heading, body) = match picker {
            Picker::Playlists => ("Save to playlist", self.playlist_picker_body(cx)),
            Picker::Chapters => (
                "In this video",
                match self.chapter_tab {
                    ChapterTab::Chapters if has_chapters => self.render_chapters(chapters, cx),
                    _ => self.render_transcript(cx),
                },
            ),
        };
        let transcript_tab = picker == Picker::Chapters && (!has_chapters || self.chapter_tab == ChapterTab::Transcript);
        let placeholder = if transcript_tab { "Search transcript" } else { "Type to filter…" };
        let overlay = div()
            .id("picker-overlay")
            // Block hover/clicks from reaching the player controls underneath.
            .occlude()
            .track_focus(&self.picker_focus)
            .on_key_down(cx.listener(Self::picker_key))
            // The overlay occludes the window root's hitbox, so it forwards text-selection
            // drags and release itself (see `textsel::text`).
            .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _: &gpui::MouseDownEvent, _, cx| {
                if !this.text_press && this.text_sel.take().is_some() {
                    cx.notify();
                }
            }))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| this.text_drag(e.position, cx)))
            .on_mouse_up(gpui::MouseButton::Left, cx.listener(|this, _: &gpui::MouseUpEvent, _, _| this.text_release()))
            .when(!side_panel, |d| d.absolute().top_0().left_0())
            .size_full()
            .flex()
            .flex_col()
            .bg(themed(PANEL))
            .child(
                div()
                    .flex()
                    .items_center()
                    .px_4()
                    .pt_2()
                    .gap_2()
                    .child(div().flex_1().min_w_0().text_color(themed(TEXT)).child(heading))
                    .child(
                        icon_button("picker-close", "close", "Close (Esc)", true)
                            .flex_none()
                            .mr_0()
                            .on_click_hinted(&self.hint_reg(), cx, |this, _, window, cx| this.close_picker(window, cx)),
                    ),
            )
            .child(
                div()
                    .px_4()
                    .mb_2()
                    .text_xs()
                    .text_color(themed(MUTED))
                    .line_clamp(2)
                    .child(title),
            )
            .when(has_chapters, |d| {
                d.child(
                    div()
                        .flex()
                        .px_4()
                        .mb_1()
                        .border_b_1()
                        .border_color(themed(BORDER))
                        .child(tab_button("Chapters", self.chapter_tab == ChapterTab::Chapters).on_click_hinted(
                            &self.hint_reg(),
                            cx,
                            |this, _, window, cx| this.show_chapter_tab(ChapterTab::Chapters, window, cx),
                        ))
                        .child(tab_button("Transcript", self.chapter_tab == ChapterTab::Transcript).on_click_hinted(
                            &self.hint_reg(),
                            cx,
                            |this, _, window, cx| this.show_chapter_tab(ChapterTab::Transcript, window, cx),
                        )),
                )
            })
            .child(
                div()
                    .mx_4()
                    .when(picker == Picker::Chapters, |d| d.mt_2())
                    .px_2()
                    .h(px(30.))
                    .rounded_md()
                    .bg(themed(HOVER))
                    .border_1()
                    .border_color(if focused { themed(MUTED) } else { themed(BORDER) })
                    .text_sm()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div().flex_1().min_w_0().h_full().flex().items_center().truncate().map(|d| match (self.picker_filter.is_empty(), focused) {
                            (_, true) => d.text_color(themed(TEXT)).child(self.caret_text("picker", &self.picker_filter, placeholder)),
                            (true, false) if transcript_tab => d.text_color(themed(MUTED)).child(placeholder),
                            (true, false) => d.text_color(themed(MUTED)).child("Click here, then type to filter"),
                            _ => d.text_color(themed(TEXT)).child(self.picker_filter.clone()),
                        }),
                    )
                    .when(!self.picker_filter.is_empty(), |d| {
                        d.child(
                            icon_button("clear-picker-filter", "close", "Clear filter", true)
                                .flex_none()
                                .mr_0()
                                .p(px(2.))
                                .on_click_hinted(&self.hint_reg(), cx, |this, _, window, cx| {
                                    this.clear_picker_filter();
                                    window.focus(&this.picker_focus);
                                    cx.notify();
                                }),
                        )
                    }),
            )
            .child(div().flex().flex_col().flex_1().min_h_0().child(body));
        fade_in("picker-fade", self.settings.reduce_motion, overlay)
    }

    /// Ctrl+K quick jump over the whole window: one field, matched tabs, channels, playlists,
    /// videos, settings pages and commands.
    pub(crate) fn render_quick_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.quick_jump {
            return None;
        }
        let win_h = f32::from(window.viewport_size().height);
        let max_rows = (((win_h - 170.).max(44.)) / 44.).floor().clamp(1., 8.) as usize;
        let results = self.jump_results.clone();
        let result_count = results.iter().filter(|item| !item.is_header()).count();
        let list_h = results.len().min(max_rows) as f32 * 44.;
        let focused = self.jump_focus.is_focused(window);
        let (scope, _) = quick_jump_scope(&self.jump_query);
        let placeholder = "Jump anywhere…  @channel  #playlist  :setting  >command  /search";
        let input_content = if focused {
            self.caret_text("jump", &self.jump_query, placeholder)
        } else if self.jump_query.is_empty() {
            div().text_color(themed(MUTED)).child(placeholder)
        } else {
            div().child(self.jump_query.clone())
        };
        let input = div()
            .id("quick-jump-input")
            .flex_1()
            .min_w_0()
            .px_2()
            .py(px(3.))
            .text_sm()
            .text_color(themed(TEXT))
            .cursor_text()
            .child(input_content)
            .on_click(cx.listener(|this, _, window, cx| {
                window.focus(&this.jump_focus);
                cx.notify();
            }));
        let body: AnyElement = if results.is_empty() {
            div()
                .id("quick-jump-empty")
                .px_4()
                .py_6()
                .text_sm()
                .text_color(themed(MUTED))
                .child(if self.jump_query.trim().is_empty() { "Nothing to jump to yet." } else { "No matches." })
                .into_any_element()
        } else {
            let pick = self.jump_pick;
            let row_results = results.clone();
            uniform_list(
                "quick-jump-list",
                row_results.len(),
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    range
                        .map(|i|                         {
                            let item = row_results[i].clone();
                            let selected = i == pick;
                            let click_item = item.clone();
                            let row = div()
                                .id(("quick-jump-row", i))
                                .relative()
                                .w_full()
                                .h(px(44.))
                                .px_3()
                                .flex()
                                .items_center()
                                .gap_3();
                            if item.is_header() {
                                row.child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_xs()
                                        .text_color(themed(MUTED))
                                        .child(item.title.clone()),
                                )
                            } else {
                                row.cursor_pointer()
                                    .when(selected, |d| d.bg(themed(SELECTED)))
                                    .when(!selected, |d| d.hover(|d| d.bg(themed(HOVER))))
                                    .when(selected, |d| {
                                        d.child(div().absolute().left_0().top_0().h_full().w(px(2.)).bg(themed(ACCENT)))
                                    })
                                    .child(
                                        svg()
                                            .path(icons::path(item.icon))
                                            .size(px(16.))
                                            .flex_none()
                                            .text_color(if selected { themed(ACCENT_TEXT) } else { themed(MUTED) }),
                                    )
                                    .child(div().flex_1().min_w_0().truncate().text_sm().text_color(themed(TEXT)).child(item.title.clone()))
                                    .child(div().flex_none().max_w(px(220.)).truncate().text_xs().text_color(themed(MUTED)).child(item.detail.clone()))
                                    .on_click_hinted(&this.hint_reg(), cx, move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.finish_jump_item(click_item.clone(), window, cx);
                                    })
                            }
                        })
                        .collect()
                }),
            )
            .h(px(list_h))
            .scrollbar(self.settings.scrollbars)
            .tracked(self.jump_scroll.clone())
            .into_any_element()
        };
        let panel = div()
            .id("quick-jump-panel")
            .track_focus(&self.jump_focus)
            .on_key_down(cx.listener(Self::quick_jump_key))
            .occlude()
            .w(px(640.))
            .max_w(relative(0.92))
            .flex()
            .flex_col()
            .rounded_lg()
            .bg(themed(PANEL))
            .border_1()
            .border_color(themed(BORDER))
            .shadow_lg()
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(themed(BORDER))
                    .child(svg().path(icons::path("search")).size(px(16.)).flex_none().text_color(themed(MUTED)))
                    .child(input)
                    .child(
                        div()
                            .id("quick-jump-close")
                            .flex_none()
                            .p(px(6.))
                            .rounded_md()
                            .cursor_pointer()
                            .hover(|d| d.bg(themed(HOVER)))
                            .child(svg().path(icons::path("close")).size(px(14.)).text_color(themed(MUTED)))
                            .on_click_hinted(&self.hint_reg(), cx, |this, _, window, cx| this.close_quick_jump(window, cx)),
                    ),
            )
            .child(body)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .px_3()
                    .py_2()
                    .border_t_1()
                    .border_color(themed(BORDER))
                    .child(div().text_xs().text_color(themed(MUTED)).child(match scope {
                        JumpScope::All => "↑↓ Move  ·  Enter Open  ·  Esc Close  ·  @ # : > / scope",
                        JumpScope::Commands => "Commands  ·  ↑↓ Move  ·  Enter Open  ·  Esc Close",
                        JumpScope::Channels => "Channels  ·  ↑↓ Move  ·  Enter Open  ·  Esc Close",
                        JumpScope::Playlists => "Playlists  ·  ↑↓ Move  ·  Enter Open  ·  Esc Close",
                        JumpScope::Settings => "Settings  ·  ↑↓ Move  ·  Enter Open  ·  Esc Close",
                        JumpScope::Search => "YouTube search  ·  Enter Search  ·  Esc Close",
                    }))
                    .child(div().text_xs().text_color(themed(MUTED)).child(format!(
                        "{} result{}",
                        result_count,
                        if result_count == 1 { "" } else { "s" }
                    ))),
            );
        let overlay = div()
            .id("quick-jump-overlay")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .child(
                div()
                    .id("quick-jump-backdrop")
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .occlude()
                    .bg(gpui::black().opacity(0.55))
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.close_quick_jump(window, cx))),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .items_start()
                    .justify_center()
                    .pt(px(72.))
                    .child(fade_in("quick-jump-fade", self.settings.reduce_motion, panel)),
            );
        Some(overlay.into_any_element())
    }

    /// Full-window keyboard cheatsheet (?): keys as keycaps, grouped in columns.
    pub(crate) fn render_cheatsheet(&self, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        let keycap = |k: &str| {
            div()
                .min_w(px(28.))
                .px_2()
                .py(px(2.))
                .flex()
                .justify_center()
                .rounded_md()
                .bg(themed(HOVER))
                .border_1()
                .border_b_2()
                .border_color(themed(BORDER))
                .text_sm()
                .text_color(themed(TEXT))
                .child(k.to_string())
        };
        let (items, groups): (Vec<(String, &'static str)>, &[(&str, usize, usize)]) = if self.settings.vim {
            (self.keys.vim_cheatsheet_items(), &VIM_SHEET_GROUPS[..])
        } else {
            (self.keys.normal_cheatsheet_items(), &SHEET_GROUPS[..])
        };
        let mut rest: &[(String, &'static str)] = &items;
        let mut columns = [div().flex_1().min_w_0().flex().flex_col().gap_6(), div().flex_1().min_w_0().flex().flex_col().gap_6()];
        for &(title, n, col) in groups {
            let (chunk, tail) = rest.split_at(n.min(rest.len()));
            rest = tail;
            let group = div()
                .flex()
                .flex_col()
                .gap_2()
                .child(div().pb_1().text_xs().text_color(themed(ACCENT_TEXT)).child(title.to_uppercase()))
                .children(chunk.iter().map(|(keys, what)| {
                    div()
                        .flex()
                        .items_center()
                        .gap_4()
                        .child(
                            div()
                                .w(px(170.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap_1()
                                .children(keys.split(" / ").map(|k| keycap(k))),
                        )
                        // min_w_0 so long descriptions wrap inside the card.
                        .child(div().flex_1().min_w_0().text_sm().text_color(themed(MUTED)).child(*what))
                }));
            let c = std::mem::replace(&mut columns[col], div());
            columns[col] = c.child(group);
        }
        div()
            .id("cheatsheet")
            .occlude()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(themed(BG))
            .on_click(cx.listener(|this, _, _, cx| {
                this.show_keys = false;
                this.sync_embed();
                cx.notify();
            }))
            .child(
                div()
                    .w(px(980.))
                    .max_w(relative(0.92))
                    .max_h(relative(0.92))
                    .p_8()
                    .rounded_xl()
                    .bg(themed(PANEL))
                    .border_1()
                    .border_color(themed(BORDER))
                    .flex()
                    .flex_col()
                    .gap_6()
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .child(div().flex_1().text_2xl().text_color(themed(TEXT)).child(if self.settings.vim {
                                "Keyboard shortcuts · Vim mode"
                            } else {
                                "Keyboard shortcuts"
                            }))
                            .child(div().text_xs().text_color(themed(MUTED)).child("? or Esc to close")),
                    )
                    // Scrolls when the window is too short for it.
                    .child(div().id("sheet-body").flex_1().min_h_0().overflow_y_scroll().flex().items_start().gap_10().children(columns).scrollbar(self.settings.scrollbars)),
            )
    }
}
