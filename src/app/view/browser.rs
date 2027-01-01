use super::*;

#[derive(Clone, Copy, Default)]
pub(crate) struct WatchState {
    position: f64,
    finished: bool,
    watched_at: u64,
}

fn about_asset_key(prefix: &str, id: &str) -> String {
    let mut key = String::from(prefix);
    key.push('-');
    for ch in id.chars().filter(|ch| ch.is_ascii_alphanumeric() || *ch == '-' || *ch == '_').take(64) {
        key.push(ch);
    }
    key
}

impl GpuTube {
    /// Search mode with nothing searched yet (or the field cleared): recent queries.
    pub(crate) fn render_recent_searches(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.recent_searches.is_empty() {
            return self.status("Type and press Enter to search YouTube.");
        }
        div()
            .flex()
            .flex_col()
            .py_2()
            .child(
                div()
                    .px_3()
                    .pb_1()
                    .text_size(px(TEXT_LABEL))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(themed(MUTED))
                    .child("RECENT SEARCHES"),
            )
            .children(self.recent_searches.iter().enumerate().map(|(i, q)| {
                let q = q.clone();
                div()
                    .id(("recent", i))
                    .px_3()
                    .py_2()
                    .flex()
                    .items_center()
                    .gap_3()
                    .text_sm()
                    .text_color(themed(TEXT))
                    .cursor_pointer()
                    .hover(|d| d.bg(themed(HOVER)))
                    .child(svg().path(icons::path("recent")).size(px(14.)).text_color(themed(MUTED)))
                    .child(q.clone())
                    .on_click_hinted(&self.hint_reg(), cx, move |this, _, window, cx| {
                        this.query = q.clone();
                        this.run_search(cx);
                        window.blur();
                    })
            }))
            .child(
                div()
                    .id("clear-recent")
                    .px_3()
                    .pt_2()
                    .text_xs()
                    .text_color(themed(MUTED))
                    .cursor_pointer()
                    .hover(|d| d.text_color(themed(TEXT)))
                    .child("Clear recent searches")
                    .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                        this.recent_searches.clear();
                        let _ = store::save_data("searches", &this.recent_searches);
                        cx.notify();
                    }),
            )
            .into_any_element()
    }

    /// The left list's filter field (Ctrl+F). Filters as you type; Esc clears.
    pub(crate) fn filter_field(&self, placeholder: &'static str, window: &Window, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        let focused = self.filter_focus.is_focused(window);
        let empty = self.list_filter.is_empty();
        div()
            .id("list-filter")
            .track_focus(&self.filter_focus)
            .flex()
            .items_center()
            .gap_2()
            .min_w(px(160.))
            .px_2()
            .py(px(3.))
            .rounded_md()
            .bg(themed(HOVER))
            .border_1()
            .border_color(if focused { themed(MUTED) } else { themed(BORDER) })
            .text_xs()
            .cursor_text()
            .child(svg().path(icons::path("search")).size(px(12.)).flex_none().text_color(themed(MUTED)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(if empty { themed(MUTED) } else { themed(TEXT) })
                    .map(|d| match (empty, focused) {
                        (_, true) => d.text_color(themed(TEXT)).child(self.caret_text("filter", &self.list_filter, placeholder)),
                        (true, false) => d.child(format!("{placeholder} (Ctrl+F)")),
                        (false, false) => d.child(self.list_filter.clone()),
                    }),
            )
            .when(!empty, |d| {
                d.child(
                    div()
                        .id("clear-list-filter")
                        .flex_none()
                        .cursor_pointer()
                        .rounded_sm()
                        .p(px(2.))
                        .hover(|d| d.bg(themed(BORDER)))
                        .child(svg().path(icons::path("close")).size(px(12.)).text_color(themed(MUTED)))
                        .tooltip(tip_left("Clear filter"))
                        .on_click_hinted(&self.hint_reg(), cx, |this, _, window, cx| {
                            this.list_filter.clear();
                            this.vim_cursor = 0;
                            window.focus(&this.filter_focus);
                            cx.notify();
                        }),
                )
            })
            .on_click_hinted(&self.hint_reg(), cx, |this, _, window, cx| {
                window.focus(&this.filter_focus);
                cx.notify();
            })
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                match edit_text(&mut this.caret, "filter", &mut this.list_filter, ev, cx) {
                    Edit::Submit => window.blur(),
                    Edit::Cancel => {
                        this.list_filter.clear();
                        this.tab_panel_open = false;
                        window.blur();
                    }
                    Edit::Changed => {
                        // The list changed under the selection.
                        this.vim_cursor = 0;
                    }
                    Edit::Moved => {}
                    Edit::Ignored => {}
                }
                cx.stop_propagation();
                cx.notify();
            }))
    }

    /// A focused text field's text with its cursor and selection; `placeholder` when empty.
    pub(crate) fn caret_text(&self, id: &'static str, text: &str, placeholder: &str) -> gpui::Div {
        let (pos, anchor) = self.caret.get(id, text);
        let (start, end) = (pos.min(anchor), pos.max(anchor));
        // Stretched to the line's height by the row.
        let bar = || div().flex_none().w(px(1.)).bg(themed(TEXT));
        let part = |t: &str| (!t.is_empty()).then(|| div().flex_none().child(t.to_string()));
        let row = div().flex().min_w_0().overflow_hidden().whitespace_nowrap();
        if text.is_empty() {
            return row.child(bar()).child(div().text_color(themed(MUTED)).child(placeholder.to_string()));
        }
        row.children(part(&text[..start]))
            .when(pos == start, |d| d.child(bar()))
            .children(part(&text[start..end]).map(|d| d.bg(themed_accent_wash())))
            .when(pos == end && start != end, |d| d.child(bar()))
            .children(part(&text[end..]))
    }

    /// A full-width bar holding the filter field.
    pub(crate) fn filter_bar(&self, placeholder: &'static str, window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .flex()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(themed(BORDER))
            .child(self.filter_field(placeholder, window, cx).flex_1())
    }

    /// Filter row with a right-side button toggling a panel of controls.
    /// `reset` is shown only when a filter is active; downloads pass false (actions, not filters).
    pub(crate) fn tab_panel_bar(
        &self,
        placeholder: &'static str,
        icon: &'static str,
        tooltip: &'static str,
        reset: bool,
        window: &Window,
        cx: &mut Context<Self>,
        panel: gpui::Div,
        on_reset: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> gpui::Div {
        let reg = self.hint_reg();
        div()
            .flex()
            .flex_col()
            .border_b_1()
            .border_color(themed(BORDER))
            .child(
                div()
                    .flex()
                    .items_center()
                    .px_3()
                    .py_2()
                    .child(self.filter_field(placeholder, window, cx).flex_1())
                    .child(
                        div()
                            .id("tab-panel-toggle")
                            .flex_none()
                            .p(px(7.))
                            .ml_1()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(|d| d.bg(themed(HOVER)))
                            .child(svg().path(icons::path(icon)).size(px(16.)).text_color(themed(MUTED)))
                            .tooltip(tip_left(tooltip))
                            .on_click_hinted(&reg, cx, |this, _, _, cx| {
                                this.tab_panel_open = !this.tab_panel_open;
                                cx.notify();
                            }),
                    )
                    .when(reset, |d| {
                        d.child(
                            div()
                                .id("tab-panel-reset")
                                .flex_none()
                                .p(px(7.))
                                .rounded_md()
                                .cursor_pointer()
                                .hover(|d| d.bg(themed(HOVER)))
                                .child(svg().path(icons::path("close")).size(px(16.)).text_color(themed(MUTED)))
                                .tooltip(tip_left("Reset filters"))
                                .on_click_hinted(&reg, cx, move |this, _, _, cx| {
                                    on_reset(this, cx);
                                    this.tab_panel_open = false;
                                    cx.notify();
                                }),
                        )
                    }),
            )
            .when(self.tab_panel_open, |d| {
                d.child(
                    div()
                        .id("tab-panel")
                        .mx_2()
                        .mb_2()
                        .p_2()
                        .rounded_md()
                        .bg(themed(PANEL))
                        .border_1()
                        .border_color(themed(BORDER))
                        .child(panel),
                )
            })
    }

    /// A round icon button for the channel header; red when `on`.
    pub(crate) fn icon_chip(&self, id: &'static str, icon: &str, on: bool, tooltip: impl Into<SharedString>) -> Stateful<gpui::Div> {
        div()
            .id(id)
            .flex_none()
            .size(px(28.))
            .ml_1()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(if on { themed(ACCENT) } else { themed(HOVER) })
            .cursor_pointer()
            .hover(|d| d.opacity(0.85))
            .child(svg().path(icons::path(icon)).size(px(14.)).text_color(if on { themed(ON_ACCENT) } else { themed(TEXT) }))
            .tooltip(tip_left(tooltip))
    }

    /// A small rounded chip (filter bar, group editor).
    pub(crate) fn chip(&self, id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool) -> Stateful<gpui::Div> {
        div()
            .id(id)
            .flex_none()
            .flex()
            .items_center()
            .px_3()
            .py(px(3.))
            .rounded_full()
            .text_xs()
            .bg(if on { themed(ACCENT) } else { themed(HOVER) })
            .text_color(if on { themed(ON_ACCENT) } else { themed(TEXT) })
            .cursor_pointer()
            .hover(|d| d.opacity(0.85))
            .child(label.into())
    }

    /// Chip in Playlists that shows only your own playlists, or only the ones you saved; again shows all.
    pub(crate) fn owner_chip(&self, label: &'static str, owner: Owner, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        self.chip(label, label, self.playlist_owner == Some(owner)).on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| {
            this.playlist_owner = if this.playlist_owner == Some(owner) { None } else { Some(owner) };
            cx.notify();
        })
    }

    /// A chip opening the playlist field (`queue`: the one in Up next, else the one in Playlists);
    /// while that field is in use, the field itself.
    pub(crate) fn playlist_name_chip(&self, label: &'static str, queue: bool, window: &Window, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        match &self.playlist_edit {
            Some((target, text)) if (*target == PlaylistEdit::Queue) == queue => {
                let focused = self.playlist_edit_focus.is_focused(window);
                let placeholder = match target {
                    PlaylistEdit::Describe(_) => "Description",
                    PlaylistEdit::New | PlaylistEdit::Queue => "New playlist name",
                    PlaylistEdit::Rename(_) => "Playlist name",
                };
                div()
                    .id("playlist-name-field")
                    .track_focus(&self.playlist_edit_focus)
                    .flex_none()
                    .min_w(px(140.))
                    .px_3()
                    .py(px(3.))
                    .rounded_full()
                    .border_1()
                    .border_color(themed(MUTED))
                    .text_xs()
                    .text_color(if text.is_empty() && !focused { themed(MUTED) } else { themed(TEXT) })
                    .map(|d| if focused { d.child(self.caret_text("playlist", text, placeholder)) } else { d.child(if text.is_empty() { placeholder.to_string() } else { text.clone() }) })
                    .on_key_down(cx.listener(Self::playlist_edit_key))
            }
            _ => {
                let target = if queue { PlaylistEdit::Queue } else { PlaylistEdit::New };
                self.chip(if queue { "save-queue" } else { "new-playlist" }, label, false)
                    .on_click_hinted(&self.hint_reg(), cx, move |this, _, window, cx| this.edit_playlist_name(target.clone(), String::new(), window, cx))
            }
        }
    }

    /// The "+ Group" chip, or the field for typing a new group's name.
    pub(crate) fn new_group_chip(&self, window: &Window, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        match &self.new_group {
            Some(name) => {
                let focused = self.new_group_focus.is_focused(window);
                div()
                    .id("new-group-field")
                    .track_focus(&self.new_group_focus)
                    .flex_none()
                    .min_w(px(110.))
                    .px_3()
                    .py(px(3.))
                    .rounded_full()
                    .border_1()
                    .border_color(themed(MUTED))
                    .text_xs()
                    .text_color(if name.is_empty() && !focused { themed(MUTED) } else { themed(TEXT) })
                    .map(|d| if focused { d.child(self.caret_text("group", name, "Group name")) } else { d.child(if name.is_empty() { "Group name".to_string() } else { name.clone() }) })
                    .on_key_down(cx.listener(Self::new_group_key))
            }
            None => self.chip("new-group", "+ Group", false).on_click_hinted(&self.hint_reg(), cx, |this, _, window, cx| {
                this.new_group = Some(String::new());
                window.focus(&this.new_group_focus);
                cx.notify();
            }),
        }
    }

    /// Above the channel list: All, each group, + Group, and Delete for the selected group.
    pub(crate) fn render_group_bar(&self, window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        let active = self.active_group.clone();
        let has_active = active.is_some();
        let mut bar = div()
            .flex()
            .flex_wrap()
            .gap_1()
            .child(
                self.chip("group-all", "All", active.is_none())
                    .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.select_group(None, cx)),
            );
        for (i, (g, shown)) in self.groups.iter().zip(self.group_sizes()).enumerate() {
            let name = g.name.clone();
            let saved = g.channels.len();
            let note = if saved > shown {
                format!("{shown} of {saved} channels in this group are in your subscriptions.\nThe other {} aren't in your subscription list right now.", saved - shown)
            } else {
                format!("{shown} subscribed channels")
            };
            bar = bar.child(
                self.chip(("group", i), g.name.clone(), active.as_deref() == Some(g.name.as_str()))
                    // Channel count, dimmer than the name.
                    .child(div().ml(px(6.)).opacity(0.6).child(shown.to_string()))
                    .tooltip(tip_left(note))
                    .on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| this.select_group(Some(name.clone()), cx)),
            );
        }
        bar = bar.child(self.new_group_chip(window, cx));
        if matches!(&self.subs.groups, Load::Loading(_)) {
            bar = bar.child(div().text_xs().text_color(themed(MUTED)).child("Refreshing subscriptions…"));
        }
        if let Some(name) = active {
            let confirming = self.confirm_delete_group.as_deref() == Some(name.as_str());
            bar = bar.child(
                self.chip("delete-group", if confirming { "Delete group?" } else { "Delete" }, confirming)
                    .when(!confirming, |d| d.text_color(themed(MUTED)))
                    .tooltip(tip_left("Click twice to delete this group (channels stay subscribed)"))
                    .on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| this.delete_group(name.clone(), cx)),
            );
        }
        self.tab_panel_bar("Filter channels", "filter", "Channel groups", has_active, window, cx, bar, |this, _| {
            this.active_group = None;
            this.playlist_owner = None;
        })
    }

    /// In a channel's header: which groups the channel belongs to (click to toggle).
    pub(crate) fn render_group_editor(&self, channel: &str, window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        let mut row = div().flex().flex_wrap().gap_1().px_3().py_2().border_b_1().border_color(themed(BORDER));
        if self.groups.is_empty() {
            row = row.child(div().text_xs().text_color(themed(MUTED)).mr_2().child("No groups yet:"));
        }
        for (i, (g, shown)) in self.groups.iter().zip(self.group_sizes()).enumerate() {
            let member = g.channels.iter().any(|c| c == channel);
            let (name, ch) = (g.name.clone(), channel.to_string());
            let saved = g.channels.len();
            let note = if saved > shown {
                format!("{shown} of {saved} channels in this group are in your subscriptions.\nThe other {} aren't in your subscription list right now.", saved - shown)
            } else {
                format!("{shown} subscribed channels")
            };
            row = row.child(
                self.chip(("member", i), g.name.clone(), member)
                    // Channel count, as in the group bar of the list.
                    .child(div().ml(px(6.)).opacity(0.6).child(shown.to_string()))
                    .tooltip(tip_left(note))
                    .on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| this.toggle_membership(&name, &ch, cx)),
            );
        }
        row.child(self.new_group_chip(window, cx))
    }

    /// The Downloads tab: active/queued jobs at the top, completed downloads below.
    pub(crate) fn render_downloads(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let filter = self.list_filter.clone();
        let shorts = self.settings.shorts;
        if self.downloads_view_revision != self.library_revision
            || self.downloads_view_filter != filter
            || self.downloads_view_shorts != shorts
        {
            let mut videos = Vec::with_capacity(self.library.len());
            let mut kinds = Vec::with_capacity(self.library.len());
            for saved in &self.library {
                if (!shorts && saved.video.short) || !self.video_matches(&saved.video) {
                    continue;
                }
                videos.push(saved.video.clone());
                kinds.push(saved.kind);
            }
            self.downloads_view = videos.into();
            self.downloads_view_kinds = kinds.into();
            self.downloads_view_revision = self.library_revision;
            self.downloads_view_filter = filter;
            self.downloads_view_shorts = shorts;
        }
        let videos = self.downloads_view.clone();
        let kinds = self.downloads_view_kinds.clone();
        let filtering = !self.list_filter.trim().is_empty();
        let queue = self.render_download_jobs(cx);
        let body = if videos.is_empty() && filtering {
            self.clear_filter_status("No downloads match this filter.", cx)
        } else if videos.is_empty() && queue.is_some() {
            self.status("Completed downloads appear here.")
        } else if videos.is_empty() {
            self.status("No downloads yet. Use Download in a video's right-click menu.")
        } else {
            self.render_download_list(videos, kinds, cx)
        };
        let selected = self.downloads_selected.len();
        let has_downloads = !self.library.is_empty();
        let actions = div()
            .flex()
            .flex_wrap()
            .gap_1()
            .when(selected > 0, |d| {
                let files = if selected == 1 { "file" } else { "files" };
                d.child(
                    self.chip("downloads-remove-selected", format!("Remove {selected} from list"), false)
                        .tooltip(tip("Remove from this list. Files stay on disk."))
                        .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.remove_selected_downloads(cx)),
                )
                .child(
                    self.chip("downloads-delete-selected", format!("Delete {selected} {files}"), false)
                        .tooltip(tip("Delete selected downloaded files from disk"))
                        .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.request_delete_selected_downloads(cx)),
                )
            })
            .when(selected == 0 && has_downloads, |d| {
                d.child(
                    self.chip("downloads-clear-list", "Clear list", false)
                        .tooltip(tip("Remove downloads from this list. Files stay on disk."))
                        .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.request_clear_downloads_list(cx)),
                )
                .child(
                    self.chip("downloads-clean-all", "Delete all files", false)
                        .tooltip(tip("Delete all downloaded files from disk"))
                        .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.request_clean_all_downloads(cx)),
                )
            });
        let bar = self.tab_panel_bar("Filter downloads", "more", "Actions", false, window, cx, actions, |_, _| {});
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(bar)
            .children(queue)
            .child(div().flex().flex_col().flex_1().min_h_0().child(body))
            .into_any_element()
    }

    fn render_download_list(&self, videos: Arc<[Video]>, kinds: Arc<[DownloadKind]>, cx: &mut Context<Self>) -> AnyElement {
        let watched: Arc<HashSet<String>> = Arc::new(self.watched_ids().into_iter().map(str::to_string).collect());
        let watch_by_id = self.history_watch_map();
        let scrollbars = self.settings.scrollbars;
        uniform_list(
            "downloads",
            videos.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                range
                    .map(|i| {
                        let video = videos[i].clone();
                        let kind = kinds[i];
                        let selected = this.vim_selected(i)
                            || this.downloads_selected.contains(&(video.id.clone(), kind));
                        let watch = watch_by_id.get(&video.id).copied().unwrap_or_default();
                        let dim = watched.contains(&video.id);
                        this.video_row(i, video, videos.clone(), dim, false, selected, true, Some(kind), None, false, false, false, watch, cx)
                    })
                    .collect()
            }),
        )
        .flex_1()
        .scrollbar(scrollbars)
        .tracked(self.vim_scroll.clone())
        .into_any_element()
    }

    fn download_job_button(&self, id: (&'static str, usize), icon: &'static str, tooltip: &'static str) -> Stateful<gpui::Div> {
        div()
            .id(id)
            .flex_none()
            .size(px(24.))
            .rounded_md()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|d| d.bg(themed(BORDER)))
            .child(svg().path(icons::path(icon)).size(px(14.)).text_color(themed(MUTED)))
            .tooltip(tip(tooltip))
    }

    /// Active, queued and failed/cancelled jobs, plus per-playlist/channel batch progress.
    fn render_download_jobs(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let rows: Arc<[usize]> = self
            .downloads
            .jobs
            .iter()
            .enumerate()
            .filter(|(_, j)| j.state != DownloadState::Completed)
            .map(|(i, _)| i)
            .collect::<Vec<_>>()
            .into();
        if rows.is_empty() {
            return None;
        }
        let failed = self.downloads.jobs.iter().filter(|j| j.state == DownloadState::Failed).count();
        let mut panel = div().flex().flex_col();
        let batches = self.downloads.batch_summaries();
        if !batches.is_empty() {
            panel = panel.child(
                div()
                    .flex()
                    .flex_col()
                    .px_3()
                    .py_2()
                    .gap_1()
                    .border_b_1()
                    .border_color(themed(BORDER))
                    .children(batches.into_iter().map(|batch| {
                        let mut status = format!("{} / {} done", batch.completed, batch.total);
                        if batch.active > 0 {
                            status.push_str(&format!(" · {} downloading", batch.active));
                        }
                        if batch.queued > 0 {
                            status.push_str(&format!(" · {} queued", batch.queued));
                        }
                        if batch.failed > 0 {
                            status.push_str(&format!(" · {} failed", batch.failed));
                        }
                        if batch.cancelled > 0 {
                            status.push_str(&format!(" · {} cancelled", batch.cancelled));
                        }
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_xs()
                            .child(svg().path(icons::path("download")).size(px(12.)).text_color(themed(MUTED)))
                            .child(div().text_color(themed(TEXT)).truncate().child(if batch.kind == DownloadKind::Audio {
                                format!("{} · Audio only", batch.label)
                            } else {
                                batch.label
                            }))
                            .child(div().flex_none().text_color(themed(MUTED)).child(status))
                    })),
            );
        }
        panel = panel.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .px_3()
                .py(px(4.))
                .text_size(px(10.))
                .text_color(themed(MUTED))
                .child("DOWNLOAD QUEUE")
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .when(failed > 0, |d| {
                            d.child(
                                self.chip("downloads-retry-failed", format!("Retry {failed} failed"), false)
                                    .tooltip(tip("Retry all failed downloads"))
                                    .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.retry_failed_downloads(cx)),
                            )
                        })
                        .child(if failed > 0 { "Failed jobs kept" } else { "Session only" }),
                ),
        );
        let scrollbars = self.settings.scrollbars;
        let row_count = rows.len();
        let queue_h = self.settings.downloads_queue_height.min(row_count as f32 * DOWNLOAD_JOB_ROW_H).max(DOWNLOAD_JOB_ROW_H);
        panel = panel.child(
            div()
                .h(px(queue_h))
                .w_full()
                .child(
                    uniform_list(
                        "download-jobs",
                        row_count,
                        cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                            range
                                .map(|i| {
                                    let job = rows.get(i).and_then(|&idx| this.downloads.jobs.get(idx)).cloned();
                                    job.map_or_else(
                                        || div().into_any_element(),
                                        |job| this.download_job_row(&job, i, cx),
                                    )
                                })
                                .collect()
                        }),
                    )
                    .size_full()
                    .scrollbar(scrollbars),
                ),
        );
        panel = panel.child(divider("split-downloads", Split::Downloads, cx));
        Some(panel.into_any_element())
    }

    fn download_job_row(&mut self, job: &Download, i: usize, cx: &mut Context<Self>) -> AnyElement {
        let thumb = self.video_thumb(&job.video, 64., 36., px(4.), cx);
        let attempt = job.attempt;
        let mut actions = div().flex().flex_none().items_center().gap_1();
        match job.state {
            DownloadState::Queued | DownloadState::Downloading => {
                actions = actions.child(
                    self.download_job_button(("download-cancel", i), "close", "Cancel download")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.cancel_download(attempt, cx);
                        })),
                );
            }
            DownloadState::Failed | DownloadState::Cancelled => {
                actions = actions
                    .child(
                        self.download_job_button(("download-retry", i), "refresh", "Retry download")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.retry_download(attempt, cx);
                            })),
                    )
                    .child(
                        self.download_job_button(("download-remove", i), "trash", "Remove from queue")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.remove_download_job(attempt, cx);
                            })),
                    );
            }
            DownloadState::Completed => {}
        }
        let status = job.status();
        let batch = job.batch.as_ref().map(|b| format!("{} · {}/{}", b.label, b.index, b.total));
        let mut meta = Vec::new();
        if let Some(batch) = batch {
            meta.push(batch);
        }
        if job.kind == DownloadKind::Audio {
            meta.push("Audio only".into());
        }
        if let Some(detail) = &job.detail {
            meta.push(detail.clone());
        }
        let meta = meta.join(" · ");
        let progress = (job.progress / 100.).clamp(0., 1.);
        let bar_color = match job.state {
            DownloadState::Failed => themed(ERROR),
            DownloadState::Downloading | DownloadState::Completed => themed(ACCENT_TEXT),
            _ => themed(MUTED),
        };
        div()
            .h(px(DOWNLOAD_JOB_ROW_H))
            .w_full()
            .flex_none()
            .flex()
            .flex_col()
            .justify_center()
            .gap_1()
            .px_3()
            .border_b_1()
            .border_color(themed(BORDER))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(thumb)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(div().text_sm().text_color(themed(TEXT)).truncate().child(job.video.title.clone()))
                            .child(
                                div()
                                    .id(("download-status", i))
                                    .text_xs()
                                    .text_color(if matches!(job.state, DownloadState::Failed) { themed(ERROR) } else { themed(MUTED) })
                                    .truncate()
                                    .tooltip(tip(status.clone()))
                                    .child(status),
                            )
                            .when_some((!meta.is_empty()).then_some(meta), |d, meta| {
                                d.child(div().text_size(px(10.)).text_color(themed(MUTED)).truncate().child(meta))
                            }),
                    )
                    .child(actions),
            )
            .child(
                div()
                    .h(px(4.))
                    .w_full()
                    .rounded_full()
                    .bg(themed(BORDER))
                    .child(
                        div()
                            .h_full()
                            .rounded_full()
                            .bg(bar_color)
                            .w(relative(if job.state == DownloadState::Queued { 0. } else { progress })),
                    ),
            )
            .into_any_element()
    }

    /// The Watch later tab: fetched the first time it is shown.
    pub(crate) fn render_watch_later(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if matches!(self.watch_later, Load::Idle) {
            self.load_watch_later(cx);
        }
        let watch_later_failed = match &self.watch_later {
            Load::Failed(e) => Some(e.clone()),
            _ => None,
        };
        if let Some(e) = watch_later_failed {
            return self.failed_with(&e, cx, Self::retry_watch_later);
        }
        if let Some(p) = self.placeholder(&self.watch_later, "Watch later is empty.", Rows::Videos) {
            return p;
        }
        let v = self.watch_later.items();
        let list = self.video_list("watch-later", v, Some(0), None, cx);
        if !self.cfg.has_auth() && !self.local_data() {
            return list;
        }
        let watched = self.watched_ids();
        let n = v.iter().filter(|x| watched.contains(x.id.as_str())).count();
        let label = if self.confirm_clear_watched { format!("Remove {n} watched?") } else { "Remove watched".to_string() };
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(
                div().flex().flex_none().px_3().py_1().child(
                    self.chip("watch-later-clear", label, self.confirm_clear_watched)
                        .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.remove_watched_from_watch_later(cx)),
                ),
            )
            .child(div().flex().flex_col().flex_1().min_h_0().child(list))
            .into_any_element()
    }

    /// The Up next queue in the left column.
    pub(crate) fn render_up_next(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.up_next.is_empty() {
            return self.status("Nothing queued. Hover a video and press + to add it.");
        }
        let list = self.video_list("up-next", &self.up_next.clone(), Some(0), None, cx);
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

    /// `watched`: dim the thumbnail only, leaving text and progress legible.
    /// `in_up_next`: the row is in the Up next list (✕ instead of +).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn video_row(
        &mut self,
        id: impl Into<ElementId>,
        video: Video,
        queue: Arc<[Video]>,
        watched: bool,
        in_up_next: bool,
        selected: bool,
        in_downloads: bool,
        download_kind: Option<DownloadKind>,
        playlist: Option<Group>,
        in_history: bool,
        in_recs: bool,
        in_continue: bool,
        watch: WatchState,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui::Div> {
        let playing = self.current.as_ref().is_some_and(|c| c.id == video.id);
        let (resume, finished, watched_at) = (watch.position, watch.finished, watch.watched_at);
        let progress = match (resume, video.duration) {
            _ if finished => Some(1.),
            (p, Some(d)) if p > 0. && d > 0. => Some((p / d).min(1.) as f32),
            _ => None,
        };
        let compact = self.settings.compact_rows;
        let row_h = video_row_h(compact);
        let updating = playing
            && !finished
            && self
                .embed
                .as_ref()
                .is_some_and(|e| e.borrow().draws_in_gpui());
        let countdown = video
            .duration
            .filter(|d| updating && in_continue && *d > 0.);
        let remaining = (in_continue && countdown.is_none())
            .then(|| {
                video
                    .duration
                    .zip(Some(resume))
                    .map(|(d, p)| (d - p).max(0.))
            })
            .flatten()
            .filter(|r| *r > 0.5)
            .map(|r| format!("{} left", fmt_duration(r)));
        let action = {
            let v = video.clone();
            let (icon, tooltip) = if in_up_next { ("close", "Remove from Up next") } else { ("add", "Add to Up next") };
            div()
                .id("row-action")
                .flex_none()
                .p(px(6.))
                .rounded_md()
                .hover(|d| d.bg(themed(BORDER)))
                .child(svg().path(icons::path(icon)).size(px(14.)).text_color(themed(TEXT)))
                .tooltip(tip_above(tooltip))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if in_up_next { this.dequeue(&v.id, cx) } else { this.enqueue(v.clone(), cx) }
                }))
        };
        // Everywhere but Watch later itself (and a request needs your login or Local only): add to Watch later.
        let later = ((self.cfg.has_auth() || self.local_data()) && playlist.as_ref().is_none_or(|g| g.id != "WL")).then(|| {
            let v = video.clone();
            div()
                .id("row-later")
                .flex_none()
                .p(px(6.))
                .rounded_md()
                .hover(|d| d.bg(themed(BORDER)))
                .child(svg().path(icons::path("watch-later")).size(px(14.)).text_color(themed(TEXT)))
                .tooltip(tip_above("Add to Watch later"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.add_to_watch_later(v.clone(), cx);
                }))
        });
        let views = video.views.filter(|_| self.settings.show_views).map(|v| format!("{} {}", fmt_count(v), if video.live { "watching" } else { "views" }));
        // History entries carry an actual watched date; show it on the posted row.
        let watched_day = video.watched.as_deref().filter(|_| in_history).map(crate::backend::account::watched_day);
        let local_watched = (in_history && self.history_local())
            .then_some(watched_at)
            .filter(|t| *t > 0)
            .map(crate::backend::account::watched_at_label);
        let posted = self.posted.get(&video.id).cloned();
        if posted.is_none() {
            self.ensure_posted(video.id.clone(), cx);
        }
        let meta = [video.channel.clone(), views, remaining]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("  ·  ");
        // Live streams read "Streamed live on Dec 6, 2026"; ordinary uploads get the label.
        let posted = posted.map(|d| {
            if ["Streamed", "Premiered", "Scheduled", "Started"].iter().any(|p| d.starts_with(p)) {
                d
            } else {
                format!("Posted {d}")
            }
        });
        let dates = [watched_day.map(|d| format!("Watched {d}")).or_else(|| local_watched.map(|d| format!("Watched {d}"))), posted]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("  ·  ");
        let thumb = self.video_thumb(&video, THUMB_W, THUMB_H, px(THUMB_RADIUS), cx);
        let downloaded = self.is_downloaded(&video.id);
        let active_download = self.downloads.pending_job(&video.id, DownloadKind::Video).map(|j| {
            let label = match j.state {
                DownloadState::Queued => "QUEUED".to_string(),
                _ if j.cancel_requested => "CANCELLING".to_string(),
                _ => format!("{:.0}%", j.progress),
            };
            (label, j.status())
        });
        let download_badge = active_download;
        let (title, original) = self.shown_title(&video, cx);
        let title_tip = match &original {
            Some(o) => format!("{title}\n\nOriginal title: {o}"),
            None => title.clone(),
        };
        let menu_video = video.clone();
        let menu_queue = queue.clone();
        let hover_id = video.id.clone();
        let more_video = video.clone();
        let more_queue = queue.clone();
        let right_playlist = playlist.clone();
        let more_playlist = playlist.clone();
        let row_bg = if playing {
            PLAYING
        } else if selected {
            SELECTED
        } else {
            HOVER
        };
        div()
            .id(id)
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| this.prefetch_hover(&hover_id, *hovered, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, window, cx| {
                    this.open_row_video_menu(menu_video.clone(), menu_queue.clone(), ev.position, in_history, in_recs, right_playlist.clone(), window, cx)
                }),
            )
            .relative()
            .w_full()
            .overflow_hidden()
            .h(px(row_h))
            .px(px(ROW_PX))
            .flex()
            .items_center()
            .gap(px(ROW_GAP))
            .cursor_pointer()
            .group("video-row")
            .when(selected, |d| d.bg(themed(SELECTED)))
            .when(playing, |d| d.bg(themed(PLAYING)))
            // Hover only changes the background for ordinary rows; playing and selected keep their state.
            .when(!playing && !selected, |d| d.hover(|d| d.bg(themed(HOVER))))
            .when(playing, |d| {
                d.child(div().absolute().left_0().top_0().h_full().w(px(3.)).bg(themed(ACCENT_TEXT)))
            })
            .child(
                div()
                    .relative()
                    .child(
                        div()
                            .when(watched && !playing, |d| d.opacity(WATCHED_THUMB_OPACITY))
                            .group_hover("video-row", |s| s.opacity(1.))
                            .child(thumb),
                    )
                    .when_some(progress.filter(|_| !video.live), |d, p| {
                        if updating && let Some(duration) = video.duration.filter(|d| *d > 0.) {
                            return d.child(
                                super::video::progress_fill(resume, duration)
                                    .absolute()
                                    .bottom_0()
                                    .left_0()
                                    .h(px(3.))
                                    .w(px(THUMB_W)),
                            );
                        }
                        d.child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left_0()
                                .h(px(3.))
                                .w(px(THUMB_W * p))
                                .bg(themed(ACCENT_TEXT)),
                        )
                    })
                    .when_some(video.duration.filter(|_| !video.live), |d, secs| {
                        d.child(
                            div()
                                .absolute()
                                .bottom(px(5.))
                                .right(px(4.))
                                .px(px(4.))
                                .py(px(1.))
                                .rounded(px(3.))
                                .bg(gpui::black().opacity(0.78))
                                .text_size(px(10.))
                                .text_color(gpui::white())
                                .child(fmt_duration(secs)),
                        )
                    })
                    .when(video.live, |d| d.child(div().absolute().bottom(px(3.)).right(px(3.)).child(live_badge(false))))
                    .when(downloaded, |d| {
                        d.child(
                            div()
                                .id(ElementId::Name(format!("local-badge-{}", video.id).into()))
                                .absolute()
                                .bottom(px(5.))
                                .left(px(4.))
                                .flex()
                                .items_center()
                                .gap(px(3.))
                                .px(px(4.))
                                .py(px(1.))
                                .rounded(px(3.))
                                .bg(themed(PANEL))
                                .border_1()
                                .border_color(themed(BORDER))
                                .text_size(px(9.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(themed(TEXT))
                                .child(svg().path(icons::path("download")).size(px(9.)).text_color(themed(TEXT)))
                                .child("LOCAL")
                                .tooltip(tip("Stored locally — plays from your downloaded file")),
                        )
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(px(1.))
                    .line_height(relative(1.25))
                    // Titles are truncated; hovering shows the whole one (and YouTube's, for a
                    // DeArrow title).
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .min_w_0()
                            .child(
                                div()
                                    .id("title")
                                    .flex_1()
                                    .min_w_0()
                                    .when(compact, |d| d.truncate())
                                    .when(!compact, |d| d.whitespace_normal().line_clamp(2))
                                    .text_size(px(TEXT_BODY))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(themed(TEXT))
                                    .child(title)
                                    .tooltip(tip_left(title_tip)),
                            )
                            .when_some(download_badge, |d, (label, note)| {
                                let color = themed(ACCENT_TEXT);
                                d.child(
                                    div()
                                        .id(ElementId::Name(format!("download-badge-{}", video.id).into()))
                                        .flex_none()
                                        .flex()
                                        .items_center()
                                        .gap(px(3.))
                                        .px(px(5.))
                                        .py(px(1.))
                                        .rounded_full()
                                        .border_1()
                                        .border_color(color)
                                        .text_size(px(9.))
                                        .text_color(color)
                                        .child(svg().path(icons::path("download")).size(px(10.)).text_color(color))
                                        .child(label)
                                        .tooltip(tip(note)),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .min_w_0()
                            .when(playing, |d| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .child(svg().path(icons::path("speaker")).size(px(12.)).text_color(themed(ACCENT_TEXT)))
                                        .child(
                                            div()
                                                .text_size(px(TEXT_META))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(themed(ACCENT_TEXT))
                                                .child("Playing"),
                                        ),
                                )
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(TEXT_META))
                                    .text_color(themed(MUTED))
                                    .truncate()
                                    .child(meta),
                            )
                            .when_some(countdown, |d, duration| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .text_size(px(TEXT_META))
                                        .text_color(themed(MUTED))
                                        .child(super::video::playback_clock(
                                            resume,
                                            move |seconds| {
                                                format!("{} left", fmt_duration(duration - seconds))
                                            },
                                        )),
                                )
                            }),
                    )
                    .when(!dates.is_empty(), |d| d.child(div().text_size(px(TEXT_META)).text_color(themed(MUTED)).truncate().child(dates))),
            )
            // Hover quick actions overlay the title instead of reserving a hidden rail.
            .child(
                div()
                    .absolute()
                    .right(px(44.))
                    .top(px(((row_h - 26.) / 2.).max(0.)))
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .rounded_md()
                    .bg(themed(row_bg))
                    .opacity(0.)
                    .occlude()
                    .group_hover("video-row", |s| s.opacity(1.))
                    // Occluding blocks the row's hover hitbox once the pointer reaches these
                    // actions, so keep the overlay shown from its own hover state too.
                    .hover(|s| s.opacity(1.))
                    .children(later)
                    .child(action),
            )
            // Always-visible, focusable More target; secondary/destructive actions stay in the menu.
            .child(
                div()
                    .id("row-more")
                    .flex_none()
                    .occlude()
                    .size(px(32.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(|d| d.bg(themed(BORDER)))
                    .child(svg().path(icons::path("more")).size(px(16.)).text_color(themed(MUTED)))
                    .tooltip(tip_above("More actions"))
                    .on_click_hinted(&self.hint_reg(), cx, move |this, ev, window, cx| {
                        cx.stop_propagation();
                        let pos = if ev.is_keyboard() {
                            this.kb_focus.map(|b| b.center()).unwrap_or_else(|| ev.position())
                        } else {
                            ev.position()
                        };
                        this.open_row_video_menu(more_video.clone(), more_queue.clone(), pos, in_history, in_recs, more_playlist.clone(), window, cx);
                    }),
            )
            .on_click_hinted(&self.hint_reg(), cx, move |this, ev, window, cx| {
                let mods = ev.modifiers();
                if in_downloads && (mods.control || mods.platform) && download_kind.is_some() {
                    this.toggle_download_selection(&video.id, download_kind.unwrap(), cx);
                } else if in_downloads && !this.downloads_selected.is_empty() {
                    this.downloads_selected.clear();
                    this.play(video.clone(), Some(queue.clone()), cx);
                } else if mods.control || mods.platform {
                    this.open_video_in_new_tab(video.clone(), Some(queue.clone()), window, cx);
                } else {
                    this.play(video.clone(), Some(queue.clone()), cx);
                }
            })
    }

    /// Local watch state indexed by video id for the rows drawn this frame.
    fn history_watch_map(&self) -> Arc<HashMap<String, WatchState>> {
        Arc::new(self.history.items.iter().map(|w| {
            (w.video.id.clone(), WatchState {
                position: if w.video.live { 0.0 } else { w.position },
                finished: w.finished,
                watched_at: w.watched_at,
            })
        }).collect())
    }

    /// History, with a heading before each watched day. Headings are not selectable; `left` is
    /// still the video index the Vim selection starts at.
    pub(crate) fn render_history_list(&mut self, videos: Arc<[Video]>, left: Option<usize>, history_by_id: Arc<HashMap<String, WatchState>>, cx: &mut Context<Self>) -> AnyElement {
        let rows: Arc<[HistoryRow]> = history_rows(&videos).into();
        let old = self.history_list.item_count();
        // An empty list can already have a saved scroll target at index zero.
        // Splicing there would move that target past the whole first page.
        if old == 0 && !rows.is_empty() {
            self.history_list.reset(rows.len());
        } else if rows.len() > old {
            self.history_list.splice(old..old, rows.len() - old);
        } else if rows.len() < old {
            self.history_list.splice(rows.len()..old, 0);
        }
        let this = cx.entity().downgrade();
        self.history_list.set_scroll_handler(move |ev, _, cx| {
            this.update(cx, |this, cx| this.history_scrolled(ev.visible_range.end, ev.count, cx)).ok();
        });
        const HEADING: f32 = 36.;
        let row_h = video_row_h(self.settings.compact_rows);
        let mut starts = Vec::new();
        if self.settings.scrollbars != store::ScrollbarMode::Hidden {
            starts.reserve(rows.len() + 1);
            starts.push(0.);
            let mut y = 0.;
            for row in rows.iter() {
                y += match row { HistoryRow::Day(_) => HEADING, HistoryRow::Video(_) => row_h };
                starts.push(y);
            }
        }
        let queue = videos.clone();
        let history_by_id = history_by_id.clone();
        let list = list(self.history_list.clone(), cx.processor(move |this, ix, window, cx| {
            if ix + 1 == rows.len() {
                this.history_end_visible(window, cx);
            }
            match &rows[ix] {
                HistoryRow::Day(day) => div().h(px(HEADING))
                    .px_3()
                    .pt_3()
                    .pb_1()
                    .text_xs()
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(themed(MUTED))
                    .child(day.clone())
                    .into_any_element(),
                HistoryRow::Video(i) => {
                    let selected = left.is_some_and(|o| this.vim_selected(o + i));
                    let watch = history_by_id.get(&videos[*i].id).copied().unwrap_or_default();
                    this.video_row(("history", ix), videos[*i].clone(), queue.clone(), false, false, selected, false, None, None, true, false, false, watch, cx).into_any_element()
                }
            }
        })).flex_1();
        let list = history_scrollbar(list, self.settings.scrollbars, self.history_list.clone(), starts);
        // Keep the footer outside the virtual list so it stays visible at the old
        // scroll limit and never counts as a video or changes the row indices.
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(list)
            .when(!self.history_local() && self.history_more_requested && matches!(self.yt_history, Load::Loading(_)), |d| {
                d.child(Self::loading_more_footer("history-more-spin", "Loading older videos…"))
            })
            .into_any_element()
    }

    fn loading_more_footer(animation: &'static str, label: &'static str) -> gpui::AnyElement {
        div()
            .flex_none()
            .h(px(32.))
            .border_t_1()
            .border_color(themed(BORDER))
            .flex()
            .items_center()
            .justify_center()
            .gap_2()
            .text_xs()
            .text_color(themed(MUTED))
            .child(
                svg()
                    .path(icons::path("refresh"))
                    .size(px(14.))
                    .text_color(themed(MUTED))
                    .with_animation(animation, Animation::new(Duration::from_millis(900)).repeat(), |s, t| {
                        s.with_transformation(Transformation::rotate(radians(t * std::f32::consts::TAU)))
                    }),
            )
            .child(label)
            .into_any_element()
    }

    /// `left`: this is the left column's list, whose rows start at that index for Vim selection.
    pub(crate) fn video_list(
        &self,
        list_id: &'static str,
        videos: &[Video],
        left: Option<usize>,
        download_kinds: Option<&[DownloadKind]>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // With Shorts turned off, they're hidden from every list; hidden words from all but
        // your own lists (what you put there stays).
        let own = matches!(list_id, "history" | "up-next" | "watch-later" | "downloads") || (list_id == "group" && self.tab == Tab::Playlists);
        let words = if own { Vec::new() } else { self.hide_words() };
        let mut kept_videos = Vec::with_capacity(videos.len());
        let mut kept_kinds = Vec::new();
        for (i, v) in videos.iter().enumerate() {
            if (!self.settings.shorts && v.short) || (!words.is_empty() && says_any(&v.title, &words)) {
                continue;
            }
            kept_videos.push(v.clone());
            if let Some(kinds) = download_kinds {
                kept_kinds.push(kinds.get(i).copied().unwrap_or(DownloadKind::Video));
            }
        }
        let videos: Arc<[Video]> = kept_videos.into();
        let kinds: Option<Arc<[DownloadKind]>> = download_kinds.map(|_| kept_kinds.into());
        let in_up_next = list_id == "up-next";
        let in_history = list_id == "history";
        let in_recs = list_id == "recs";
        let in_downloads = list_id == "downloads";
        let row_count = videos.len();
        let playlist = if list_id == "group" && self.tab == Tab::Playlists {
            self.playlists.open.clone()
        } else if list_id == "watch-later" {
            Some(Self::watch_later_group())
        } else {
            None
        };
        // Watched: finished here, or in your YouTube history. Not dimmed in History itself.
        let watched = if in_history { HashSet::new() } else { self.watched_ids() };
        let seen: Vec<bool> = videos.iter().map(|v| watched.contains(v.id.as_str())).collect();
        let watch_by_id = self.history_watch_map();
        uniform_list(
            list_id,
            videos.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                if in_recs && !range.is_empty() && range.end >= row_count {
                    this.recs_end_visible(window, cx);
                }
                range
                    .map(|i| {
                        let seen = seen[i];
                        let kind = kinds.as_ref().map(|k| k[i]);
                        let selected = left.is_some_and(|o| this.vim_selected(o + i))
                            || (in_downloads
                                && kind.is_some_and(|kind| {
                                    this.downloads_selected.contains(&(videos[i].id.clone(), kind))
                                }));
                        let watch = watch_by_id.get(&videos[i].id).copied().unwrap_or_default();
                        this.video_row(i, videos[i].clone(), videos.clone(), seen, in_up_next, selected, in_downloads, kind, playlist.clone(), in_history, in_recs, false, watch, cx)
                    })
                    .collect()
            }),
        )
        .flex_1()
        .scrollbar(self.settings.scrollbars)
        .when(left.is_some(), |l| l.tracked(self.vim_scroll.clone()))
        .into_any_element()
    }

    pub(crate) fn status(&self, msg: impl Into<SharedString>) -> AnyElement {
        div().p_4().text_sm().text_color(themed(MUTED)).child(msg.into()).into_any_element()
    }

    pub(crate) fn status_with_action(
        &self,
        msg: impl Into<SharedString>,
        id: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let action = self
            .chip(id, label, false)
            .on_click_hinted(&self.hint_reg(), cx, move |this, _, window, cx| action(this, window, cx))
            .into_any_element();
        self.status_with_actions(msg, vec![action])
    }

    pub(crate) fn status_with_actions(
        &self,
        msg: impl Into<SharedString>,
        actions: Vec<AnyElement>,
    ) -> AnyElement {
        div()
            .p_4()
            .flex()
            .flex_col()
            .items_start()
            .gap_2()
            .text_sm()
            .text_color(themed(MUTED))
            .child(msg.into())
            .when(!actions.is_empty(), |d| d.child(div().flex().flex_wrap().gap_2().children(actions)))
            .into_any_element()
    }

    pub(crate) fn clear_filter_status(&self, msg: impl Into<SharedString>, cx: &mut Context<Self>) -> AnyElement {
        self.status_with_action(msg, "clear-list-filter", "Clear filter", cx, |this, _, cx| {
            this.list_filter.clear();
            this.vim_cursor = 0;
            cx.notify();
        })
    }

    fn history_no_shorts(&self, cx: &mut Context<Self>) -> AnyElement {
        self.status_with_action("No Shorts.", "history-videos", "Show Videos", cx, |this, _, cx| {
            this.history_view = ChannelView::Videos;
            cx.notify();
        })
    }

    pub(crate) fn failed_state(&mut self, e: &str, cx: &mut Context<Self>) -> AnyElement {
        self.failed_with(e, cx, Self::retry_current)
    }

    pub(crate) fn failed_with(
        &mut self,
        e: &str,
        cx: &mut Context<Self>,
        retry: fn(&mut Self, &mut Context<Self>),
    ) -> AnyElement {
        let local = self.local_data();
        let needs_connect = !local && (!self.cfg.has_auth() || looks_like_login_error(e));
        let message = if self.cfg.has_auth() && !local && looks_like_login_error(e) {
            format!("{}\n\nYour YouTube login isn't working. Settings → Account lets you try again or connect another browser.", session_hint(e.to_string()))
        } else if self.cfg.has_auth() || local {
            e.to_string()
        } else {
            format!("{e}\n\n{}", self.needs_login())
        };
        div()
            .p_4()
            .flex()
            .flex_col()
            .items_start()
            .gap_2()
            .text_sm()
            .text_color(themed(MUTED))
            .child(message)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        self.chip("retry-load", "Retry", true)
                            .on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| retry(this, cx)),
                    )
                    .when(needs_connect, |d| {
                        d.child(
                            self.chip("open-settings", "Open Settings", false)
                                .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.open_settings(SettingsSection::Account, cx)),
                        )
                    }),
            )
            .into_any_element()
    }

    /// The hint appended to any error while logged out, also shown on its own for a list
    /// that never loaded.
    pub(crate) fn needs_login(&self) -> &'static str {
        "This list needs your YouTube account.\nConnect it in Settings → Connect YouTube."
    }

    pub(crate) fn failed(&self, e: &str) -> AnyElement {
        let local = self.local_data();
        if self.cfg.has_auth() && !local && looks_like_login_error(e) {
            self.status(format!("{}\n\nYour YouTube login isn't working. Settings → Account lets you try again or connect another browser.", session_hint(e.to_string())))
        } else if self.cfg.has_auth() || local {
            self.status(e.to_string())
        } else {
            self.status(format!("{e}\n\n{}", self.needs_login()))
        }
    }

    /// What to show instead of a list that has no items (yet), or None if it has some.
    pub(crate) fn placeholder<T>(&self, load: &Load<T>, empty: &str, rows: Rows) -> Option<AnyElement> {
        match load {
            Load::Failed(e) => Some(self.failed(e)),
            // Never fetched (logged out): the connect hint instead of a skeleton.
            Load::Idle if !self.cfg.has_auth() && !self.local_data() => Some(self.status(self.needs_login().to_string())),
            Load::Ready(v) if v.is_empty() => Some(self.status(empty.to_string())),
            Load::Ready(_) => None,
            Load::Loading(v) if !v.is_empty() => None,
            _ => Some(skeleton(rows)),
        }
    }

    /// The anonymous video list: the left column's home and the Recommendations pane
    /// while logged out.
    pub(crate) fn render_anon(&mut self, id: &'static str, cx: &mut Context<Self>) -> AnyElement {
        match &self.anon {
            Load::Failed(e) => {
                let e = e.clone();
                return self.failed_with(&e, cx, Self::retry_anon);
            }
            Load::Ready(v) if v.is_empty() => {
                return self.status_with_action("No videos.", "retry-home", "Refresh", cx, |this, _, cx| this.retry_anon(cx));
            }
            // A refresh keeps the previous mix on screen until the new one arrives.
            Load::Ready(v) | Load::Loading(v) if !v.is_empty() => {}
            _ => return skeleton(Rows::Videos),
        }
        let base: Vec<Video> = self.anon.items().iter()
            .filter(|v| !self.recommendation_hidden(v))
            .cloned().collect();
        let videos: Vec<Video> = base.iter().filter(|v| self.video_matches(v)).cloned().collect();
        if videos.is_empty() && !self.list_filter.trim().is_empty() && !base.is_empty() {
            return self.clear_filter_status("No matches.", cx);
        }
        if videos.is_empty() && !self.anon.items().is_empty() {
            return self.status_with_action(
                "No recommendations shown.",
                "open-rec-settings",
                "Open Settings",
                cx,
                |this, _, cx| this.open_settings(SettingsSection::Recommendations, cx),
            );
        }
        self.video_list(id, &videos, Some(0), None, cx)
    }

    pub(crate) fn render_list(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        match self.tab {
            Tab::Recommended => return self.render_recs(window, cx),
            Tab::WatchLater => return self.render_watch_later(cx),
            Tab::UpNext => return self.render_up_next(window, cx),
            Tab::History => {
                let body = self.render_history(cx);
                return div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .when(self.settings.shorts, |d| {
                        let shorts = self.history_shorts();
                        d.child(
                            div()
                                .flex()
                                .px_2()
                                .border_b_1()
                                .border_color(themed(BORDER))
                                .child(tab_button("Videos", !shorts).on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                                    this.history_view = ChannelView::Videos;
                                    cx.notify();
                                }))
                                .child(tab_button("Shorts", shorts).on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                                    this.history_view = ChannelView::Shorts;
                                    cx.notify();
                                })),
                        )
                    })
                    .child(self.filter_bar("Filter history", window, cx))
                    .child(div().flex().flex_col().flex_1().min_h_0().child(body))
                    .into_any_element();
            }
            Tab::Settings => return self.render_settings(window, cx),
            Tab::Downloads => return self.render_downloads(window, cx),
            Tab::Search if self.query.trim().is_empty() || matches!(self.search, Load::Idle) => {
                return self.render_recent_searches(cx);
            }
            Tab::Search => {
                let failed = match &self.search {
                    Load::Failed(e) => Some(e.clone()),
                    _ => None,
                };
                if let Some(e) = failed {
                    return self.failed_state(&e, cx);
                }
                if matches!(&self.search, Load::Ready(v) if v.is_empty()) {
                    return self.status_with_action("No results.", "clear-search", "Clear search", cx, |this, window, cx| {
                        this.query.clear();
                        this.search = Load::Idle;
                        this.open_search(window, cx);
                    });
                }
                return match self.placeholder(&self.search, "No results.", Rows::Videos) {
                    Some(p) => p,
                    None => self.video_list("search", &self.search.items().to_vec(), Some(0), None, cx),
                };
            }
            // Logged out: an open channel still shows through render_browser; anything
            // else shares the anonymous home.
            tab if !self.cfg.has_auth() && !self.local_data() => match tab {
                Tab::Subscriptions | Tab::Playlists if self.browser_ref(tab).open.is_some() => {
                    self.render_browser(tab, window, cx)
                }
                _ => self.render_anon("home", cx),
            },
            tab => self.render_browser(tab, window, cx),
        }
    }

    pub(crate) fn render_history(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if self.history_local() && !self.startup_history_loaded {
            return self
                .placeholder(&Load::<Video>::Loading(Vec::new()), "No history yet.", Rows::Videos)
                .unwrap_or_else(|| skeleton(Rows::Videos));
        }
        let continuing_count = self.continuing().count();
        let collapsed = self.settings.continue_collapsed;
        let partial: Vec<_> = if collapsed { Vec::new() } else { self.continuing().cloned().collect() };
        let videos: Arc<[Video]> = self.history_videos().cloned().collect();
        if videos.is_empty() && !self.list_filter.trim().is_empty() {
            return self.clear_filter_status("No matches.", cx);
        }
        if videos.is_empty() {
            if self.history_local() {
                return if self.history_shorts() {
                    self.history_no_shorts(cx)
                } else {
                    self.status("No history yet. Watch something and it appears here.")
                };
            }
            let failed = match &self.yt_history {
                Load::Failed(e) => Some(e.clone()),
                _ => None,
            };
            if let Some(e) = failed {
                return self.failed_with(&e, cx, Self::retry_yt_history);
            }
            if matches!(&self.yt_history, Load::Ready(v) if v.is_empty()) {
                if self.history_shorts() {
                    return self.history_no_shorts(cx);
                }
                return self.status_with_action("Nothing here.", "refresh-history", "Refresh", cx, |this, _, cx| this.retry_yt_history(cx));
            }
            if let Some(p) = self.placeholder(&self.yt_history, "Nothing here.", Rows::Videos) {
                return p;
            }
            if self.history_shorts() {
                return self.history_no_shorts(cx);
            }
        }
        if continuing_count == 0 {
            let history_by_id = self.history_watch_map();
            return self.render_history_list(videos, Some(0), history_by_id, cx);
        }
        let row_h = video_row_h(self.settings.compact_rows);
        let label = |text: &'static str| div().px_3().pt_3().pb_1().text_xs().text_color(themed(MUTED)).child(text);
        let queue: Arc<[Video]> = partial.into();
        let history_by_id = self.history_watch_map();
        let offset = if collapsed { 0 } else { queue.len() };
        let heading = div()
            .flex()
            .items_center()
            .px_3()
            .pt_3()
            .pb_1()
            .child(div().flex_1().text_xs().text_color(themed(MUTED)).child(format!("CONTINUE WATCHING ({continuing_count})")))
            .child(
                div()
                    .id("continue-toggle")
                    .px_1()
                    .rounded(px(3.))
                    .text_xs()
                    .text_color(themed(MUTED))
                    .cursor_pointer()
                    .hover(|d| d.text_color(themed(TEXT)).bg(themed(HOVER)))
                    .child(if collapsed { "Show" } else { "Hide" })
                    .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                        this.settings.continue_collapsed = !this.settings.continue_collapsed;
                        this.settings.save();
                        cx.notify();
                    }),
            );
        let continue_rows = (!collapsed).then(|| {
            let queue = queue.clone();
            let history_by_id = history_by_id.clone();
            let h = self.settings.continue_height.min(offset as f32 * row_h).max(row_h);
            let scrollbars = self.settings.scrollbars;
            div()
                .child(
                    uniform_list(
                        "continue",
                        queue.len(),
                        cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                            range
                                .map(|i| {
                                    let selected = this.vim_selected(i);
                                    let watch = history_by_id.get(&queue[i].id).copied().unwrap_or_default();
                                    this.video_row(("continue", i), queue[i].clone(), queue.clone(), false, false, selected, false, None, None, true, false, true, watch, cx)
                                })
                                .collect()
                        }),
                    )
                    .h(px(h))
                    .scrollbar(scrollbars)
                    .tracked(self.continue_scroll.clone()),
                )
                .child(div().pt_2().child(divider("split-continue", Split::Continue, cx)))
        });
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(heading)
            .children(continue_rows)
            .child(label("HISTORY"))
            .child(div().flex().flex_col().flex_1().min_h_0().child(self.render_history_list(videos, Some(offset), history_by_id, cx)))
            .into_any_element()
    }

    pub(crate) fn render_browser(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (back, list_id) = match tab {
            Tab::Subscriptions => ("← Subscriptions", "subs"),
            _ => ("← Playlists", "playlists"),
        };
        if let Some(open) = self.browser_ref(tab).open.clone() {
            // A channel opened from a video's channel link may not be a subscription.
            let subscribed = self.channel_subscribed(&open);
            let back = if tab == Tab::Subscriptions && !subscribed { "← Back" } else { back };
            // Subscribe / unsubscribe: locally in Local only mode, else for a real channel when logged in.
            let sub_button = (tab == Tab::Subscriptions
                && open.id != FEED_ID
                && (self.local_data() || (self.cfg.has_auth() && open.id.starts_with("UC"))))
                .then(|| {
                let confirming = self.confirm_unsub.as_deref() == Some(open.id.as_str());
                let g = open.clone();
                let button = if confirming {
                    // The confirm step stays spelled out.
                    self.chip("channel-sub", "Unsubscribe?", true).ml_1()
                } else if subscribed {
                    self.icon_chip("channel-sub", "subscribed", false, "Subscribed — click twice to unsubscribe")
                } else {
                    self.icon_chip("channel-sub", "subscribe", true, "Subscribe")
                };
                button
                    .on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| {
                        // The header row itself means "back"; don't trigger it.
                        cx.stop_propagation();
                        this.toggle_channel_sub(g.clone(), subscribed, cx);
                    })
            });
            let is_channel = tab == Tab::Subscriptions && open.id != FEED_ID;
            let view = self.browser_ref(tab).view;
            let groups_button = is_channel.then(|| {
                let in_groups: Vec<&str> = self.groups.iter().filter(|g| g.channels.contains(&open.id)).map(|g| g.name.as_str()).collect();
                let tooltip =
                    if in_groups.is_empty() { "Add this channel to groups".to_string() } else { format!("In: {} (click to change)", in_groups.join(", ")) };
                let count = in_groups.len();
                self.icon_chip("channel-groups", "folder", self.editing_groups, tooltip)
                    .when(count > 0, |d| {
                        // A count badge, so you can tell the channel is in a group without opening the editor.
                        d.relative().child(
                            div()
                                .absolute()
                                .top(px(-4.))
                                .right(px(-4.))
                                .min_w(px(14.))
                                .h(px(14.))
                                .px(px(3.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .bg(themed(ACCENT))
                                .border_1()
                                .border_color(themed(BORDER))
                                .text_size(px(9.))
                                .text_color(themed(ON_ACCENT))
                                .child(count.to_string()),
                        )
                    })
                    .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                        cx.stop_propagation();
                        this.editing_groups = !this.editing_groups;
                        cx.notify();
                    })
            });
            let flag_chips = is_channel.then(|| {
                let (notify, muted) = (self.flags.notify.contains(&open.id), self.flags.muted.contains(&open.id));
                let (a, b) = (open.id.clone(), open.id.clone());
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .child(
                        self.icon_chip(
                            "channel-notify",
                            "bell",
                            notify,
                            if notify { "Notifications on (click to turn off)" } else { "Notify me about new uploads" },
                        )
                        .on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.toggle_flag(true, &a, cx);
                            }),
                    )
                    .child(
                        self.icon_chip(
                            "channel-mute",
                            "muted",
                            muted,
                            if muted { "Muted: hidden from New uploads (click to unmute)" } else { "Hide this channel's uploads from New uploads" },
                        )
                        .on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.toggle_flag(false, &b, cx);
                            }),
                    )
            });
            let can_download_all = self.settings.download_button
                && (tab == Tab::Playlists || (tab == Tab::Subscriptions && open.id != FEED_ID))
                && (!is_channel || view.is_video());
            let download_button = can_download_all.then(|| {
                self.icon_chip("download-all", "download", false, "Download all videos in this list").on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.download_all(tab, DownloadKind::Video, cx);
                })
            });
            let download_audio_button = can_download_all.then(|| {
                self.icon_chip("download-all-audio", "music", false, "Download audio only for this list").on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.download_all(tab, DownloadKind::Audio, cx);
                })
            });
            let queue_button = (tab == Tab::Playlists).then(|| {
                self.icon_chip("queue-all", "save", false, "Add all to Up next").on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.enqueue_all(tab, cx);
                })
            });
            let play_button = (tab == Tab::Playlists).then(|| {
                self.icon_chip("play-all", "play", false, "Play the whole playlist").on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| {
                    cx.stop_propagation();
                    let videos = this.visible(&this.browser_videos(tab));
                    let label = this.browser_ref(tab).open.as_ref().map_or_else(|| "this list".to_string(), |g| g.title.clone());
                    this.play_all(videos, label, cx);
                })
            });
            let cast_button = (tab == Tab::Playlists && self.cast_available()).then(|| {
                self.icon_chip("cast-all", "cast", false, "Cast the whole playlist").on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| {
                    cx.stop_propagation();
                    let videos = this.visible(&this.browser_videos(tab));
                    this.cast_list(None, videos, cx);
                })
            });
            let group_editor = (is_channel && self.editing_groups).then(|| self.render_group_editor(&open.id, window, cx));

            // Channels (not the New uploads feed or playlists) get Videos | Shorts | Live |
            // Playlists | About tabs.
            let channel_tabs = tab == Tab::Subscriptions && open.id != FEED_ID;
            let shorts_tab = self.settings.shorts;
            let body = if channel_tabs && view == ChannelView::Playlists {
                self.render_channel_playlists(cx)
            } else if channel_tabs && view == ChannelView::About {
                self.render_channel_about(cx)
            } else {
                let videos = &self.browser_ref(tab).videos;
                let empty = match view {
                    ChannelView::Shorts => "No Shorts.",
                    ChannelView::Live => "No live streams.",
                    ChannelView::Videos => "No videos.",
                    ChannelView::Playlists | ChannelView::About => "Nothing here.",
                };
                let videos_failed = match videos {
                    Load::Failed(e) => Some(e.clone()),
                    _ => None,
                };
                let shown = self.browser_videos(tab);
                if let Some(e) = videos_failed {
                    self.failed_state(&e, cx)
                } else {
                    match self.placeholder(videos, empty, Rows::Videos) {
                        Some(p) => p,
                        None if shown.is_empty() && !self.list_filter.trim().is_empty() => self.clear_filter_status("No matches.", cx),
                        None => self.video_list("group", &shown, Some(0), None, cx),
                    }
                }
            };
            let filter_bar = (tab != Tab::Subscriptions || view != ChannelView::About).then(|| {
                if channel_tabs && view == ChannelView::Playlists {
                    self.filter_bar("Filter playlists", window, cx)
                } else {
                    self.filter_bar("Filter videos", window, cx)
                }
            });
            return div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(
                    div()
                        .id("back")
                        .px_3()
                        .py_2()
                        .flex()
                        .text_sm()
                        .cursor_pointer()
                        .border_b_1()
                        .border_color(themed(BORDER))
                        .hover(|d| d.bg(themed(HOVER)))
                        .child(svg().path(icons::path("arrow-left")).size(px(16.)).mr_3().flex_none().text_color(themed(MUTED)))
                        .tooltip(tip_right(back.trim_start_matches("← ").to_string()))
                        .items_center()
                        .child(div().flex_1().min_w_0().text_color(themed(TEXT)).truncate().child(open.title.clone()))
                        .children(flag_chips)
                        .children(groups_button)
                        .children(sub_button)
                        .children(download_audio_button)
                        .children(download_button)
                        .children(queue_button)
                        .children(play_button)
                        .children(cast_button)
                        .on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| {
                            this.close_open(tab, cx);
                            cx.notify();
                        }),
                )
                .children(group_editor)
                .when(channel_tabs, |d| {
                    d.child(
                        div()
                            .flex()
                            .px_2()
                            .border_b_1()
                            .border_color(themed(BORDER))
                            .child(
                                tab_button_id("channel-tab-videos", "Videos", view == ChannelView::Videos)
                                    .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.set_channel_view(ChannelView::Videos, cx)),
                            )
                            .when(shorts_tab, |d| {
                                d.child(
                                    tab_button_id("channel-tab-shorts", "Shorts", view == ChannelView::Shorts)
                                        .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.set_channel_view(ChannelView::Shorts, cx)),
                                )
                            })
                            .child(
                                tab_button_id("channel-tab-live", "Live", view == ChannelView::Live)
                                    .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.set_channel_view(ChannelView::Live, cx)),
                            )
                            .child(
                                tab_button_id("channel-tab-playlists", "Playlists", view == ChannelView::Playlists)
                                    .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.set_channel_view(ChannelView::Playlists, cx)),
                            )
                            .child(
                                tab_button_id("channel-tab-about", "About", view == ChannelView::About)
                                    .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.set_channel_view(ChannelView::About, cx)),
                            ),
                    )
                })
                .children(filter_bar)
                .child(body)
                .into_any_element();
        }
        let groups_failed = match &self.browser_ref(tab).groups {
            Load::Failed(e) => Some(e.clone()),
            _ => None,
        };
        if let Some(e) = groups_failed {
            return self.failed_state(&e, cx);
        }
        let groups = &self.browser_ref(tab).groups;
        if !self.list_filter.trim().is_empty()
            && matches!(groups, Load::Ready(v) if self.group_items(tab, &HashMap::new()).is_empty())
        {
            return self.clear_filter_status("No matches.", cx);
        }
        if let Some(p) = self.placeholder(groups, "Nothing here.", Rows::Groups) {
            return p;
        }
        let bar = if tab == Tab::Subscriptions {
            self.render_group_bar(window, cx)
        } else {
            let panel = div().flex().flex_wrap().gap_1().when(self.cfg.has_auth() || self.local_data(), |d| {
                if self.local_data() {
                    d.child(self.playlist_name_chip("+ Playlist", false, window, cx))
                } else {
                    d.child(self.owner_chip("Mine", Owner::Mine, cx))
                        .child(self.owner_chip("Saved", Owner::Saved, cx))
                        .child(self.playlist_name_chip("+ Playlist", false, window, cx))
                }
            });
            self.tab_panel_bar("Filter playlists", "filter", "Playlist options", self.playlist_owner.is_some(), window, cx, panel, |this, _| {
                this.active_group = None;
                this.playlist_owner = None;
            })
        };
        // Subscriptions: the channel list, or what is live now (one click from the top).
        if tab == Tab::Subscriptions {
            let live_count = self.live_streams().count();
            let tabs = div()
                .flex()
                .px_2()
                .border_b_1()
                .border_color(themed(BORDER))
                .child(
                    tab_button("Channels", !self.subs_live)
                        .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.set_subs_live(false, cx)),
                )
                .child(
                    tab_button(if live_count > 0 { format!("Live ({live_count})") } else { "Live".to_string() }, self.subs_live)
                        .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.set_subs_live(true, cx)),
                );
            let body = if self.subs_live {
                let live = self.live_videos();
                let live_failed = match &self.live {
                    Load::Failed(e) => Some(e.clone()),
                    _ => None,
                };
                if let Some(e) = live_failed {
                    self.failed_with(&e, cx, Self::retry_live)
                } else {
                    match self.placeholder(&self.live, "No live streams right now.", Rows::Videos) {
                        Some(p) => p,
                        None if live.is_empty() && !self.list_filter.trim().is_empty() => self.clear_filter_status("No matches.", cx),
                        None if live.is_empty() => self.status_with_action("No live streams right now.", "retry-live", "Refresh", cx, |this, _, cx| this.retry_live(cx)),
                        None => self.video_list("live", &live, Some(0), None, cx),
                    }
                }
            } else {
                self.channel_or_playlist_list(tab, list_id, cx)
            };
            return div().flex().flex_col().flex_1().min_h_0().child(tabs).child(bar).child(body).into_any_element();
        }
        div().flex().flex_col().flex_1().min_h_0().child(bar).child(self.channel_or_playlist_list(tab, list_id, cx)).into_any_element()
    }

    fn render_channel_playlists(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let failed = match &self.subs.channel_playlists {
            Load::Failed(e) => Some(e.clone()),
            _ => None,
        };
        if let Some(e) = failed {
            return self.failed_state(&e, cx);
        }
        if let Some(p) = self.placeholder(&self.subs.channel_playlists, "No playlists.", Rows::Groups) {
            return p;
        }
        let rows = self.channel_playlist_items();
        if rows.is_empty() {
            return self.clear_filter_status("No matches.", cx);
        }
        let rows: Arc<[Group]> = rows.into();
        uniform_list(
            "channel-playlists",
            rows.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                range
                    .map(|i| {
                        let group = rows[i].clone();
                        let menu_group = group.clone();
                        let click_group = group.clone();
                        let selected = this.vim_selected(i);
                        let avatar = this.thumb_el(&group.id, group.thumb.clone(), 28., 28., px(14.), cx);
                        div()
                            .id(("channel-playlist", i))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                    this.open_playlist_menu(menu_group.clone(), ev.position);
                                    cx.notify();
                                }),
                            )
                            .when(selected, |d| d.bg(themed(SELECTED)))
                            .w_full()
                            .h(px(44.))
                            .px_3()
                            .flex()
                            .items_center()
                            .gap_3()
                            .text_sm()
                            .text_color(themed(TEXT))
                            .cursor_pointer()
                            .hover(|d| d.bg(themed(HOVER)))
                            .child(avatar)
                            .child(
                                div()
                                    .id(("channel-playlist-title", i))
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(group.title.clone())
                                    .tooltip(tip_right(group.title.clone())),
                            )
                            .on_click_hinted(&this.hint_reg(), cx, move |this, _, _, cx| this.open_playlist(click_group.clone(), cx))
                    })
                    .collect()
            }),
        )
        .flex_1()
        .scrollbar(self.settings.scrollbars)
        .tracked(self.vim_scroll.clone())
        .into_any_element()
    }

    fn render_channel_about(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let failed = match &self.subs.channel_about {
            Load::Failed(e) => Some(e.clone()),
            _ => None,
        };
        if let Some(e) = failed {
            return self.failed_state(&e, cx);
        }
        if let Some(p) = self.placeholder(&self.subs.channel_about, "No channel information.", Rows::Comments) {
            return p;
        }
        let Some(info) = self.subs.channel_about.items().first().cloned() else {
            return self.status("No channel information.");
        };
        let group = self.subs.open.clone();
        let channel_id = group.as_ref().map(|g| g.id.clone()).unwrap_or_default();
        let title = group.as_ref().map(|g| g.title.clone()).unwrap_or_default();
        let mut stats = Vec::new();
        if let Some(n) = info.subscribers {
            stats.push(format!("{} subscribers", fmt_count(n)));
        }
        if let Some(n) = info.videos {
            stats.push(format!("{} videos", fmt_count(n)));
        }
        if let Some(n) = info.views {
            stats.push(format!("{} views", fmt_count(n)));
        }
        if let Some(joined) = info.joined.as_deref().map(str::trim).filter(|j| !j.is_empty()) {
            stats.push(format!("Joined {joined}"));
        }
        let description = info.description.trim().to_string();
        let handle = info.handle.clone().filter(|h| !h.trim().is_empty());
        let links = info.links;
        let avatar_url = info.avatar.clone().or_else(|| group.as_ref().and_then(|g| g.thumb.clone()));
        let has_profile = !title.is_empty() || handle.is_some() || avatar_url.is_some() || info.banner.is_some();
        if !has_profile && stats.is_empty() && description.is_empty() && links.is_empty() {
            return self.status("No channel information.");
        }
        let section = |title: &'static str| {
            div().text_xs().font_weight(gpui::FontWeight::SEMIBOLD).text_color(themed(MUTED)).child(title)
        };
        let banner = info.banner.clone().and_then(|url| {
            let key = about_asset_key("channel-banner", &channel_id);
            match self.thumb(&key, Some(url), cx) {
                Thumb::Ready(path) => Some(
                    div()
                        .w_full()
                        .h(px(112.))
                        .flex_none()
                        .rounded_md()
                        .overflow_hidden()
                        .bg(themed(HOVER))
                        .child(img(path).size_full().object_fit(ObjectFit::Cover))
                        .into_any_element(),
                ),
                Thumb::Pending => Some(pulse(
                    "channel-about-banner",
                    div().w_full().h(px(112.)).flex_none().rounded_md().bg(themed(HOVER)),
                )),
                Thumb::Missing => None,
            }
        });
        let initial = title.chars().find(|c| c.is_alphanumeric()).unwrap_or('?').to_uppercase().next().unwrap_or('?');
        let monogram = || {
            div()
                .size(px(64.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(themed(HOVER))
                .text_xl()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(themed(TEXT))
                .child(initial.to_string())
                .into_any_element()
        };
        let avatar_key = if channel_id.is_empty() {
            about_asset_key("channel-avatar", &title)
        } else {
            channel_id.clone()
        };
        let avatar = match avatar_url {
            Some(url) => match self.thumb(&avatar_key, Some(url), cx) {
                Thumb::Ready(path) => div()
                    .size(px(64.))
                    .flex_none()
                    .rounded_full()
                    .overflow_hidden()
                    .bg(themed(HOVER))
                    .child(img(path).size_full().rounded_full().object_fit(ObjectFit::Cover))
                    .into_any_element(),
                Thumb::Pending => pulse(
                    "channel-about-avatar",
                    div().size(px(64.)).flex_none().rounded_full().bg(themed(HOVER)),
                ),
                Thumb::Missing => monogram(),
            },
            None => monogram(),
        };
        let mut identity = div().flex().flex_col().flex_1().min_w_0().gap_1();
        if !title.is_empty() {
            identity = identity.child(
                div()
                    .text_lg()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(themed(TEXT))
                    .truncate()
                    .child(title),
            );
        }
        if let Some(handle) = handle {
            identity = identity.child(div().text_sm().text_color(themed(MUTED)).truncate().child(handle));
        }
        if !stats.is_empty() {
            identity = identity.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_x_3()
                    .gap_y_1()
                    .text_xs()
                    .text_color(themed(MUTED))
                    .children(stats),
            );
        }
        let mut content = div()
            .id("channel-about")
            .flex()
            .flex_col()
            .flex_1()
            .w_full()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .px_3()
            .py_2()
            .gap_3()
            .when_some(banner, |d, b| d.child(b));
        if has_profile {
            content = content.child(div().flex().items_start().gap_3().child(avatar).child(identity));
        }
        if !description.is_empty() {
            let desc = div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_2()
                .child(section("DESCRIPTION"))
                .children(
                    description
                        .split("\n\n")
                        .map(str::trim)
                        .filter(|p| !p.is_empty())
                        .enumerate()
                        .map(|(i, paragraph)| {
                            div()
                                .w_full()
                                .min_w_0()
                                .text_sm()
                                .text_color(themed(TEXT))
                                .child(self.linked_text(format!("channel-about-description-{i}"), paragraph.to_string(), cx))
                        }),
                );
            content = content.child(desc);
        }
        if !links.is_empty() {
            let link_rows = links.into_iter().enumerate().map(|(i, link)| {
                let title = link.title;
                let secondary = if link.label.is_empty() { link.url.clone() } else { link.label };
                let secondary = (secondary != title).then_some(secondary);
                let url = link.url;
                let click_url = url.clone();
                div()
                    .id(("channel-about-link", i))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(|d| d.bg(themed(HOVER)))
                    .child(svg().path(icons::path("link")).size(px(12.)).flex_none().text_color(themed(MUTED)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().text_sm().text_color(themed(TEXT)).truncate().child(title))
                            .when_some(secondary, |d, text| d.child(div().text_xs().text_color(themed(MUTED)).truncate().child(text))),
                    )
                    .tooltip(tip_right(url))
                    .on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| this.open_url(&click_url, cx))
            });
            content = content.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(section("LINKS"))
                    .children(link_rows),
            );
        }
        content.scrollbar(self.settings.scrollbars).into_any_element()
    }

    fn channel_or_playlist_list(&self, tab: Tab, list_id: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let counts = Arc::new(if tab == Tab::Subscriptions { self.unseen_counts() } else { HashMap::new() });
        let g: Arc<[Group]> = self.group_items(tab, &counts).into();
        uniform_list(
            list_id,
            g.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                range
                    .map(|i| {
                        let group = g[i].clone();
                        let avatar = if group.id == FEED_ID {
                            div()
                                .size(px(28.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .bg(themed(ACCENT))
                                .child(svg().path(icons::path("new")).size(px(14.)).text_color(themed(ON_ACCENT)))
                                .into_any_element()
                        } else {
                            this.thumb_el(&group.id, group.thumb.clone(), 28., 28., px(14.), cx)
                        };
                        let new = counts.get(&group.id).copied().unwrap_or(0);
                        let selected = this.vim_selected(i);
                        let muted = this.flags.muted.contains(&group.id);
                        let bell = this.flags.notify.contains(&group.id);
                        let in_groups: Vec<String> =
                            this.groups.iter().filter(|g| g.channels.contains(&group.id)).map(|g| g.name.clone()).collect();
                        // Right-click a subscribed channel (not "New uploads") for its menu.
                        let menu_group = (tab == Tab::Subscriptions
                            && group.id != FEED_ID
                            && (this.local_data() || (this.cfg.has_auth() && group.id.starts_with("UC"))))
                            .then(|| group.clone());
                        // Right-click a playlist: cast it without opening it.
                        let menu_playlist = (tab == Tab::Playlists).then(|| group.clone());
                        div()
                            .id(i)
                            .when_some(menu_playlist, |d, g| {
                                d.on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                        this.open_playlist_menu(g.clone(), ev.position);
                                        cx.notify();
                                    }),
                                )
                            })
                            .when_some(menu_group, |d, g| {
                                d.on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                        this.open_channel_menu(g.clone(), ev.position);
                                        cx.notify();
                                    }),
                                )
                            })
                            .when(selected, |d| d.bg(themed(SELECTED)))
                            .w_full()
                            .h(px(44.))
                            .px_3()
                            .flex()
                            .items_center()
                            .gap_3()
                            .text_sm()
                            .text_color(themed(TEXT))
                            .cursor_pointer()
                            .hover(|d| d.bg(themed(HOVER)))
                            .child(avatar)
                            .child(
                                div()
                                    .id("name")
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .when(muted, |d| d.text_color(themed(MUTED)))
                                    .child(group.title.clone())
                                    .tooltip(tip_right(group.title.clone())),
                            )
                            .when_some(group.privacy.clone(), |d, p| {
                                let icon = match p.as_str() { "Private" => "lock", "Unlisted" => "link", _ => "globe" };
                                d.child(div().id(("privacy", i)).flex_none().child(svg().path(icons::path(icon)).size(px(12.)).text_color(themed(MUTED))).tooltip(tip_left(p)))
                            })
                            .when_some(group.subscribers.filter(|_| this.settings.show_subs), |d, n| {
                                d.child(div().flex_none().text_xs().text_color(themed(MUTED)).child(fmt_count(n)))
                            })
                            .when(!in_groups.is_empty(), |d| {
                                d.child(
                                    div()
                                        .id(("in-groups", i))
                                        .flex_none()
                                        .child(svg().path(icons::path("folder")).size(px(12.)).text_color(themed(MUTED)))
                                        .tooltip(tip_left(format!("In: {}", in_groups.join(", ")))),
                                )
                            })
                            .when(bell, |d| d.child(svg().path(icons::path("bell")).size(px(12.)).flex_none().text_color(themed(MUTED))))
                            .when(muted, |d| d.child(svg().path(icons::path("muted")).size(px(13.)).flex_none().text_color(themed(MUTED))))
                            .when(new > 0, |d| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .min_w(px(20.))
                                        .px(px(6.))
                                        .flex()
                                        .justify_center()
                                        .whitespace_nowrap()
                                        .rounded_full()
                                        .bg(themed(ACCENT))
                                        .text_xs()
                                        .text_color(themed(ON_ACCENT))
                                        .child(new.to_string()),
                                )
.tooltip(tip_left(format!("{new} new video{}", if new == 1 { "" } else { "s" })))
                            })
                            .on_click_hinted(&this.hint_reg(), cx, move |this, _, _, cx| this.open_group(tab, group.clone(), cx))
                    })
                    .collect()
            }),
        )
        .flex_1()
        .scrollbar(self.settings.scrollbars).tracked(self.vim_scroll.clone())
        .into_any_element()
    }

    pub(crate) fn render_recs(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let has_chips = !self.rec_chips.is_empty() && self.cfg.has_auth() && !self.settings.custom_recs;
        let bar = if has_chips {
            let panel = self.render_rec_chips(cx);
            let reset = self.recs_has_active_chip();
            self.tab_panel_bar("Filter recommended", "filter", "Recommended filters", reset, window, cx, panel, |this, cx| {
                this.reset_rec_chip(cx)
            })
        } else {
            self.filter_bar("Filter recommended", window, cx)
        };
        let body = self.render_recs_body(cx);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(bar)
            .child(div().flex().flex_col().flex_1().min_h_0().child(body))
            .into_any_element()
    }

    /// YouTube's filter chips for Recommended (signed-in home feed), in the order it sent.
    fn render_rec_chips(&self, cx: &mut Context<Self>) -> gpui::Div {
        let reg = self.hint_reg();
        div()
            .flex()
            .flex_wrap()
            .gap_1()
            .children(self.rec_chips.iter().enumerate().map(|(i, chip)| {
                self.chip(("rec-chip", i), chip.label.clone(), self.rec_chip == Some(i))
                    .on_click_hinted(&reg, cx, move |this, _, _, cx| this.select_rec_chip(i, cx))
            }))
    }

    fn render_recs_body(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if !self.settings.custom_recs && !self.cfg.has_auth() && self.recs.items().is_empty() {
            return self.render_anon("recs", cx);
        }
        if self.settings.custom_recs && self.settings.rec_topics.trim_matches(|c: char| c == ',' || c.is_whitespace()).is_empty() {
            return self.status_with_action("No topics selected.", "open-rec-settings", "Open Settings", cx, |this, _, cx| this.open_settings(SettingsSection::Recommendations, cx));
        }
        let recs_failed = match &self.recs {
            Load::Failed(e) => Some(e.clone()),
            _ => None,
        };
        if let Some(e) = recs_failed {
            return self.failed_with(&e, cx, Self::retry_recs);
        }
        if let Some(p) = self.placeholder(&self.recs, "No recommendations.", Rows::Videos) {
            return p;
        }
        let current = self.current.as_ref().map(|c| c.id.clone());
        let watched = (self.settings.custom_recs && self.settings.hide_watched_recs).then(|| self.watched_ids());
        let base: Vec<Video> = self.recs.items().iter()
            .filter(|r| Some(&r.id) != current.as_ref())
            .filter(|r| !watched.as_ref().is_some_and(|ids| ids.contains(r.id.as_str())))
            .filter(|r| !self.recommendation_hidden(r))
            .cloned().collect();
        let v: Vec<Video> = base.iter().filter(|r| self.video_matches(r)).cloned().collect();
        if v.is_empty() && !self.list_filter.trim().is_empty() && !base.is_empty() {
            return self.clear_filter_status("No matches.", cx);
        }
        if v.is_empty() {
            if matches!(self.recs, Load::Loading(_)) {
                return Self::loading_more_footer("recs-more-spin", "Loading more recommendations…");
            }
            // The current video is excluded before applying the watched and curation filters.
            let had_other_videos = self.recs.items().iter().any(|r| Some(&r.id) != current.as_ref());
            let had_hidden = self.recs.items().iter().any(|r| Some(&r.id) != current.as_ref() && self.recommendation_hidden(r));
            let mut actions = Vec::new();
            if self.recs_next.is_some() && !self.settings.custom_recs && self.cfg.has_auth() {
                actions.push(
                    self.chip("recs-load-more", "Load more", true)
                        .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.load_more_recs(cx))
                        .into_any_element(),
                );
            }
            if had_hidden {
                actions.push(
                    self.chip("open-rec-settings", "Open Settings", false)
                        .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                            this.open_settings(SettingsSection::Recommendations, cx)
                        })
                        .into_any_element(),
                );
            }
            let message = if had_hidden {
                "No recommendations shown."
            } else if had_other_videos {
                "No unwatched recommendations."
            } else {
                "No recommendations."
            };
            return if actions.is_empty() {
                self.status(message)
            } else {
                self.status_with_actions(message, actions)
            };
        }
        let list = self.video_list("recs", &v, Some(0), None, cx);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(list)
            .when(
                self.recs_more_requested && matches!(self.recs, Load::Loading(_)),
                |d| d.child(Self::loading_more_footer("recs-more-spin", "Loading more recommendations…")),
            )
            .into_any_element()
    }
}
