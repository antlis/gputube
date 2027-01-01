use super::*;

type SettingsRow = (Option<String>, AnyElement);

fn keyed_setting_row(key: String, row: impl IntoElement) -> SettingsRow {
    (Some(key), row.into_any_element())
}

fn plain_setting_row(row: impl IntoElement) -> SettingsRow {
    (None, row.into_any_element())
}

fn mark_settings_row(key: &str, row: AnyElement, highlight: &Option<String>) -> AnyElement {
    let selected = highlight.as_deref() == Some(key);
    div()
        .id(SharedString::from(format!("settings-row-{key}")))
        .relative()
        .w_full()
        .when(selected, |d| {
            d.bg(themed(SELECTED)).child(
                div()
                    .absolute()
                    .left_0()
                    .top_1()
                    .bottom_1()
                    .w(px(3.))
                    .rounded_full()
                    .bg(themed(ACCENT)),
            )
        })
        .child(row)
        .into_any_element()
}

impl GpuTube {
    /// Static text that can be dragged over and copied with Ctrl+C.
    fn selectable(&self, key: impl Into<String>, text: impl Into<String>, cx: &mut Context<Self>) -> gpui::Div {
        textsel::text(key.into(), text.into(), Vec::new(), Vec::new(), self.text_sel.as_ref(), |_, _| {}, cx).cursor_text()
    }

    /// Settings → Appearance: accent color presets as labelled, keyboard-focusable swatches.
    pub(crate) fn accent_row(&self, window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        use crate::backend::store::AccentColor;
        let light = self.settings.light_theme;
        let current = self.settings.accent_color;
        div()
            .w_full()
            .px_4()
            .py_3()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_sm().text_color(themed(TEXT)).child(self.selectable("settings-accent-label", ACCENT_LABEL, cx)))
                    .child(div().text_xs().text_color(themed(MUTED)).child(self.selectable(
                        "settings-accent-hint",
                        "Switches, highlights, progress and the seek bar",
                        cx,
                    ))),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_start()
                    .gap_2()
                    .children(ACCENTS.iter().enumerate().map(|(i, &(color, name, _))| {
                        let active = color == current;
                        let focused = self.accent_focus[i].is_focused(window);
                        let focus = self.accent_focus[i].clone();
                        let fill = rgb(accent_fill(color, light));
                        let on = rgb(accent_on(color, light));
                        div()
                            .id(("accent-swatch", i))
                            .track_focus(&focus)
                            .flex()
                            .flex_none()
                            .flex_col()
                            .items_center()
                            .gap_1()
                            .px_1()
                            .py_1()
                            .rounded_md()
                            .border_1()
                            .border_color(if focused { themed(FOCUS).into() } else { Hsla::transparent_black() })
                            .cursor_pointer()
                            .hover(|d| d.opacity(0.85))
                            .tooltip(tip(name))
                            .child(
                                div()
                                    .size(px(26.))
                                    .rounded_full()
                                    .border_2()
                                    .border_color(if active { themed(TEXT) } else { themed(BORDER) })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        div()
                                            .size(px(18.))
                                            .rounded_full()
                                            .bg(fill)
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .when(active, |d| d.child(svg().path(icons::path("check")).size(px(11.)).text_color(on))),
                                    ),
                            )
                            .child(div().text_xs().text_color(if active { themed(TEXT) } else { themed(MUTED) }).child(name))
                            .on_click_hinted(&self.hint_reg(), cx, move |this, _, window, cx| {
                                window.focus(&focus);
                                this.set_accent_color(color, cx);
                                cx.notify();
                            })
                            .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, _, cx| {
                                if matches!(ev.keystroke.key.as_str(), "enter" | "space") {
                                    this.set_accent_color(color, cx);
                                    cx.stop_propagation();
                                }
                            }))
                    })),
            )
    }

    /// Which SponsorBlock categories to skip (multi-select).
    pub(crate) fn segment_chips(&self, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .px_4()
            .pb_3()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().text_xs().text_color(themed(MUTED)).child(self.selectable("settings-segments", "Skip these segments:", cx)))
            .child(div().flex().flex_wrap().gap_1().children(SEGMENTS.iter().enumerate().map(|(i, &(label, name))| {
                let on = self.settings.skip_segments.iter().any(|s| s == name);
                div()
                    .id(("segment", i))
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .text_xs()
                    .bg(if on { themed(ACCENT) } else { themed(HOVER) })
                    .text_color(if on { themed(ON_ACCENT) } else { themed(TEXT) })
                    .cursor_pointer()
                    .hover(|d| d.opacity(0.85))
                    .child(label)
                    .on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| {
                        let list = &mut this.settings.skip_segments;
                        match list.iter().position(|s| s == name) {
                            Some(i) => {
                                list.remove(i);
                            }
                            None => list.push(name.to_string()),
                        }
                        this.settings.save();
                        this.apply_player_settings(cx);
                    })
            })))
    }

    /// A label with a row of mutually exclusive options; `set` applies the picked index.
    pub(crate) fn choice_row(
        &self,
        label: &'static str,
        options: Vec<(String, bool)>,
        set: fn(&mut Settings, usize),
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        div()
            .px_4()
            .py_3()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_y_1()
            .child(div().flex_1().text_sm().text_color(themed(TEXT)).child(self.selectable(format!("settings-choice-{label}"), label, cx)))
            .children(options.into_iter().enumerate().map(|(i, (text, on))| {
                div()
                    .id((label, i))
                    .ml_1()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .text_xs()
                    .bg(if on { themed(ACCENT) } else { themed(HOVER) })
                    .text_color(if on { themed(ON_ACCENT) } else { themed(TEXT) })
                    .cursor_pointer()
                    .hover(|d| d.opacity(0.85))
                    .child(text)
                    // Keep the Topics field focused until the click applies the new source.
                    .when(label == "Source" && self.topics_changed, |d| {
                        d.on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    })
                    .on_click_hinted(&self.hint_reg(), cx, move |this, _, window, cx| {
                        let editing_topics = label == "Source" && this.topics_changed;
                        let recs = (this.settings.recommendations, this.settings.custom_recs);
                        let previous = this.settings.native_sabr;
                        let rendering = this.settings.video_rendering;
                        let scrollbars = this.settings.scrollbars;
                        let tab_position = this.settings.tab_position;
                        let tabs = (this.settings.tab_position, this.settings.vertical_tabs);
                        let column_layout = this.settings.column_layout;
                        set(&mut this.settings, i);
                        this.settings.save();
                        if column_layout != this.settings.column_layout {
                            this.layout_anim = None;
                            this.sync_embed();
                            cx.notify();
                            return;
                        }
                        if rendering != this.settings.video_rendering {
                            this.change_renderer(cx);
                            return;
                        }
                        if editing_topics || recs != (this.settings.recommendations, this.settings.custom_recs) {
                            this.reset_recs(cx);
                            if editing_topics {
                                window.blur();
                            }
                        } else if scrollbars != this.settings.scrollbars {
                            cx.notify();
                        } else if tabs != (this.settings.tab_position, this.settings.vertical_tabs) {
                            this.tabs_hovered = false;
                            this.tabs_anim = None;
                            if tab_position != this.settings.tab_position {
                                this.tabs_chrome = true;
                            }
                            this.sync_embed();
                            cx.notify();
                        } else {
                            this.apply_player_settings_with_source(previous != this.settings.native_sabr, cx);
                        }
                    })
            }))
    }

    /// Settings → Network: the connection, then the bypass method or the proxy's address, presets
    /// and a test.
    pub(crate) fn network_rows(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) -> Vec<SettingsRow> {
        let matches = |label: &str, hint: &str| query.is_empty() || format!("{label} {hint}").to_lowercase().contains(query);
        let mut rows = Vec::new();
        if !matches("Connection", "network proxy bypass blocked slowdown russia tor byedpi vpn") {
            return rows;
        }
        let conn = self.settings.connection.clone();
        rows.push(keyed_setting_row(
            choice_setting_key("Connection"),
            self.choice_row("Connection", CONNECTIONS.iter().map(|(l, v)| (l.to_string(), *v == conn)).collect(), |s, i| s.connection = CONNECTIONS[i].1.into(), cx),
        ));
        let hint = |text: &'static str, cx: &mut Context<Self>| {
            plain_setting_row(div()
                .px_4()
                .pb_2()
                .text_xs()
                .text_color(themed(MUTED))
                .child(self.selectable(format!("settings-network-hint-{:x}", text.len()), text, cx)))
        };
        match conn.as_str() {
            "bypass" => {
                rows.push(hint(
                    "For where YouTube is slowed down or filtered (Russia, for one): the first packet of each connection goes out split, so the filter doesn't see it's YouTube. Nothing to install; no other server involved. Doesn't help where YouTube's addresses are blocked outright: use a proxy then. If videos stay slow, try another method.",
                    cx,
                ));
                let method = self.settings.bypass_method.clone();
                rows.push(keyed_setting_row(
                    choice_setting_key("Method"),
                    self.choice_row("Method", BYPASS_METHODS.iter().map(|(l, v)| (l.to_string(), *v == method)).collect(), |s, i| s.bypass_method = BYPASS_METHODS[i].1.into(), cx),
                ));
            }
            "proxy" => {
                rows.push(hint(
                    "Everything goes through a proxy running on your computer or elsewhere: Tor, ByeDPI, a V2Ray/Xray/sing-box or VPN client's local port, a server of your own. The program itself has to be running.",
                    cx,
                ));
                let current = self.settings.proxy.trim().to_string();
                rows.push(keyed_setting_row(
                    choice_setting_key("Preset"),
                    self.choice_row("Preset", PROXY_PRESETS.iter().map(|(l, v)| (l.to_string(), *v == current)).collect(), |s, i| s.proxy = PROXY_PRESETS[i].1.into(), cx),
                ));
                let field = TEXT_FIELDS.iter().position(|(l, _, _)| *l == "Proxy address").unwrap();
                rows.push(keyed_setting_row(
                    text_setting_key("Proxy address"),
                    self.text_field(field, window, cx),
                ));
            }
            _ => {}
        }
        if conn != "direct" {
            let result = self.net_test.clone();
            rows.push(keyed_setting_row(
                "action:network-test".into(),
                div()
                    .px_4()
                    .pb_3()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(self.chip("net-test", "Test connection", false).on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.test_connection(cx)))
                    .when_some(result, |d, r| d.child(div().text_xs().text_color(themed(MUTED)).child(self.selectable(format!("settings-net-test-{}", r.len()), r, cx)))),
            ));
        }
        rows
    }

    /// One of TEXT_FIELDS: click to focus, type, Enter/Esc to finish. Saved on every change.
    pub(crate) fn text_field(&mut self, i: usize, window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        let (label, hint, field) = TEXT_FIELDS[i];
        let focus = self.field_focus[i].clone();
        let focused = focus.is_focused(window);
        let value = field(&mut self.settings).clone();
        div()
            .px_4()
            .py_3()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().text_sm().text_color(themed(TEXT)).child(self.selectable(format!("settings-field-{label}"), label, cx)))
            .child(
                div()
                    .id(("field", i))
                    .track_focus(&focus)
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(themed(HOVER))
                    .border_1()
                    .border_color(if focused { themed(MUTED) } else { themed(BORDER) })
                    .text_sm()
                    .cursor_text()
                    .map(|d| match (value.is_empty(), focused) {
                        (true, false) => d.text_color(themed(MUTED)).child(hint),
                        (_, true) => d.text_color(themed(TEXT)).child(self.caret_text(label, &value, hint)),
                        _ => d.text_color(themed(TEXT)).child(value.clone()),
                    })
                    .on_click_hinted(&self.hint_reg(), cx, move |_, _, window, cx| {
                        window.focus(&focus);
                        cx.notify();
                    })
                    .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                        match edit_text(&mut this.caret, label, field(&mut this.settings), ev, cx) {
                            Edit::Submit | Edit::Cancel if label == "Topics" => {
                                if this.topics_changed {
                                    this.reset_recs(cx);
                                }
                                window.blur();
                            }
                            Edit::Submit | Edit::Cancel => {
                                window.blur();
                                // Apply once editing is done, not on every keystroke.
                                this.apply_player_settings(cx);
                            }
                            Edit::Changed => {
                                this.settings.save();
                                if label == "Topics" {
                                    this.topics_changed = true;
                                }
                            }
                            Edit::Moved => {}
                            Edit::Ignored => {
                cx.stop_propagation();
                return;
            }
                        }
                        cx.stop_propagation();
                        cx.notify();
                    })),
            )
            .when(label == "Cast command", |d| {
                d.child(div().text_xs().text_color(themed(MUTED)).child(self.selectable(
                    "settings-cast-command-hint",
                    "Casts the video with this command (T or the Cast row in the video's right-click menu) and replaces the [cast] targets in config.toml; empty uses those. \
                     {url} is the video's link; {start} (seconds), {id} and {title} work too. Quote arguments that contain spaces. \
                     It is not run through a shell, and it only sends the video: control of the receiver needs a target in config.toml.",
                    cx,
                )))
            })
    }

    fn account_avatar_key(acc: &oauth::AccountInfo) -> String {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (acc.name.as_str(), acc.handle.as_deref(), acc.avatar.as_deref()).hash(&mut h);
        format!("account-{:016x}", h.finish())
    }

    fn account_avatar(&mut self, acc: &oauth::AccountInfo, size: f32, cx: &mut Context<Self>) -> AnyElement {
        let key = Self::account_avatar_key(acc);
        if let Some(url) = acc.avatar.clone().filter(|_| !self.thumbs_failed.contains(&key)) {
            return self.thumb_el(&key, Some(url), size, size, px(size / 2.), cx);
        }
        let initial = acc
            .name
            .trim()
            .chars()
            .find(|c| !c.is_whitespace())
            .or_else(|| acc.handle.as_deref().and_then(|h| h.trim_start_matches('@').chars().next()))
            .unwrap_or('?')
            .to_uppercase()
            .to_string();
        div()
            .size(px(size))
            .flex_none()
            .rounded_full()
            .bg(themed(HOVER))
            .flex()
            .items_center()
            .justify_center()
            .text_sm()
            .text_color(themed(TEXT))
            .child(initial)
            .into_any_element()
    }

    fn account_chip(&mut self, acc: oauth::AccountInfo, active: bool, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let name = if acc.name.trim().is_empty() { "YouTube account".to_string() } else { acc.name.trim().to_string() };
        let avatar = self.account_avatar(&acc, 36., cx);
        let ring = div()
            .p(px(2.))
            .rounded_full()
            .border_2()
            .border_color(if active { themed(ACCENT) } else { themed(BORDER) })
            .child(avatar);
        let label = div().w_full().flex().justify_center().child(
            div()
                .max_w(px(84.))
                .truncate()
                .text_xs()
                .text_color(if active { themed(ACCENT_TEXT) } else { themed(MUTED) })
                .child(self.selectable(format!("settings-account-name-{index}"), name.clone(), cx)),
        );
        let mut chip = div()
            .id(("switch-account", index))
            .w(px(92.))
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .gap_1()
            .child(ring)
            .child(label)
            .tooltip(tip(if active { "Active account".to_string() } else { format!("Switch to {name}") }));
        if !active {
            chip = chip.cursor_pointer().hover(|d| d.opacity(0.85)).on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| {
                if this.text_sel.as_ref().is_some_and(|s| !s.range().is_empty()) {
                    return;
                }
                this.switch_account(index, cx);
            });
        }
        chip.into_any_element()
    }

    /// The saved Google accounts as avatar circles, the active one highlighted.
    fn account_switcher(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let active = oauth::account();
        let others = oauth::other_accounts();
        if active.is_none() || others.is_empty() {
            return None;
        }
        let mut items: Vec<AnyElement> = Vec::new();
        if let Some(acc) = active {
            items.push(self.account_chip(acc, true, usize::MAX, cx));
        }
        for (i, acc) in others.into_iter().enumerate() {
            items.push(self.account_chip(acc, false, i, cx));
        }
        Some(div().px_4().pb_2().flex().flex_wrap().items_start().gap_3().children(items).into_any_element())
    }

    /// A button in the Connect panel: accent when `primary`, neutral otherwise.
    pub(crate) fn cta(&self, id: impl Into<ElementId>, label: impl Into<SharedString>, primary: bool) -> Stateful<gpui::Div> {
        div()
            .id(id)
            .flex_none()
            .px_3()
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(if primary { themed(ACCENT) } else { themed(BORDER) })
            .bg(if primary { themed(ACCENT) } else { themed(HOVER) })
            .text_sm()
            .text_color(if primary { themed(ON_ACCENT) } else { themed(TEXT) })
            .cursor_pointer()
            .hover(|d| d.opacity(0.85))
            .child(label.into())
    }

    /// The cookies.txt path field and its Import button (Settings and the welcome modal).
    pub(crate) fn cookies_file_row(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
        field_id: &'static str,
        button_id: &'static str,
    ) -> gpui::Div {
        let focused = self.import_focus.is_focused(window);
        div()
            .px_4()
            .py_2()
            .flex()
            .gap_2()
            .child(
                div()
                    .id(field_id)
                    .track_focus(&self.import_focus)
                    .flex_1()
                    .min_w_0()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(themed(HOVER))
                    .border_1()
                    .border_color(if focused { themed(MUTED) } else { themed(BORDER) })
                    .text_sm()
                    .cursor_text()
                    .map(|d| match (self.import_path.is_empty(), focused) {
                        (true, false) => d.text_color(themed(MUTED)).child("~/cookies.txt"),
                        (_, true) => d.text_color(themed(TEXT)).child(self.caret_text("import", &self.import_path, "~/cookies.txt")),
                        _ => d.text_color(themed(TEXT)).child(self.import_path.clone()),
                    })
                    .on_click_hinted(&self.hint_reg(), cx, |this, _, window, cx| {
                        window.focus(&this.import_focus);
                        cx.notify();
                    })
                    .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                        match edit_text(&mut this.caret, "import", &mut this.import_path, ev, cx) {
                            Edit::Submit => {
                                this.import_cookies(cx);
                                window.blur();
                            }
                            Edit::Cancel => window.blur(),
                            Edit::Changed | Edit::Moved => {}
                            Edit::Ignored => {
                                cx.stop_propagation();
                                return;
                            }
                        }
                        cx.stop_propagation();
                        cx.notify();
                    })),
            )
            .child(self.cta(button_id, "Import", false).on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                this.import_cookies(cx);
            }))
    }

    /// Data export path, Preview, summary and Import (Settings and the welcome modal).
    pub(crate) fn data_import_panel(&self, window: &Window, cx: &mut Context<Self>, scope: &'static str) -> gpui::Div {
        let focused = self.data_import_focus.is_focused(window);
        let loading = matches!(self.data_import, DataImportState::Loading);
        let mut d = div()
            .px_4()
            .py_2()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .id((scope, 0usize))
                            .track_focus(&self.data_import_focus)
                            .flex_1()
                            .min_w_0()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .bg(themed(HOVER))
                            .border_1()
                            .border_color(if focused { themed(MUTED) } else { themed(BORDER) })
                            .text_sm()
                            .cursor_text()
                            .map(|d| match (self.data_import_path.is_empty(), focused) {
                                (true, false) => d.text_color(themed(MUTED)).child("Path to export file (~/Downloads/…)"),
                                (_, true) => d.text_color(themed(TEXT)).child(self.caret_text("data-import", &self.data_import_path, "~/Downloads/…")),
                                _ => d.text_color(themed(TEXT)).child(self.data_import_path.clone()),
                            })
                            .on_click_hinted(&self.hint_reg(), cx, |this, _, window, cx| {
                                window.focus(&this.data_import_focus);
                                cx.notify();
                            })
                            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                                match edit_text(&mut this.caret, "data-import", &mut this.data_import_path, ev, cx) {
                                    Edit::Submit => {
                                        window.blur();
                                        this.preview_data_import(cx);
                                    }
                                    Edit::Cancel => window.blur(),
                                    Edit::Changed => this.clear_data_import(cx),
                                    Edit::Moved | Edit::Ignored => {}
                                }
                                cx.stop_propagation();
                                cx.notify();
                            })),
                    )
                    .child({
                        let preview = self.cta((scope, 1usize), if loading { "Reading…" } else { "Preview" }, false);
                        if loading {
                            preview
                        } else {
                            preview.on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.preview_data_import(cx))
                        }
                    }),
            )
            .child(div().text_xs().text_color(themed(MUTED)).child(self.selectable(
                "data-import-formats",
                "FreeTube .db, YouTube Takeout subscriptions.csv / watch-history.json / OPML, or NewPipe JSON. ~/ works.",
                cx,
            )));
        match &self.data_import {
            DataImportState::Idle => {}
            DataImportState::Loading => {
                d = d.child(div().text_sm().text_color(themed(MUTED)).child(self.selectable("data-import-reading", "Reading the file…", cx)));
            }
            DataImportState::Failed(error) => {
                d = d.child(div().text_sm().text_color(themed(ERROR)).child(self.selectable("data-import-error", format!("✕ {error}"), cx)));
            }
            DataImportState::Preview { parsed, summary } => {
                let skipped = if summary.skipped > 0 {
                    format!(" · {} skipped", summary.skipped)
                } else {
                    String::new()
                };
                d = d
                    .child(div().text_sm().text_color(themed(TEXT)).child(self.selectable("data-import-detected", format!("Detected: {}", parsed.source), cx)))
                    .child(div().text_xs().text_color(themed(MUTED)).child(self.selectable("data-import-new", format!("New: {}{skipped}", summary.describe_new()), cx)));
                if summary.total_new() > 0 {
                    d = d.child(
                        self.cta((scope, 2usize), "Import into local data", true)
                            .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.confirm_data_import(cx)),
                    );
                } else {
                    d = d.child(div().text_sm().text_color(themed(MUTED)).child(self.selectable(
                        "data-import-nothing-new",
                        "Nothing new to import — everything in this file is already in your local data.",
                        cx,
                    )));
                }
            }
            DataImportState::Done(summary) => {
                d = d.child(div().text_sm().text_color(themed(MUTED)).child(self.selectable("data-import-done", format!("✓ Imported {}", summary.describe_new()), cx)));
            }
        }
        d
    }

    fn welcome_choices(&self, cx: &mut Context<Self>) -> gpui::Div {
        let text = |title: &'static str, desc: &'static str, cx: &mut Context<Self>| {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_1()
                .child(div().text_sm().text_color(themed(TEXT)).child(self.selectable(format!("welcome-{title}-title"), title, cx)))
                .child(div().text_xs().text_color(themed(MUTED)).child(self.selectable(format!("welcome-{title}-desc"), desc, cx)))
        };
        let card = || div().p_4().rounded_lg().border_1().border_color(themed(BORDER)).bg(themed(HOVER)).flex().items_center().gap_3();
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(div().text_sm().text_color(themed(MUTED)).child(self.selectable(
                "welcome-intro",
                "Choose how to bring your YouTube subscriptions, playlists and history into GPUTube. No password is ever asked.",
                cx,
            )))
            .child(
                card()
                    .child(text(
                        "Sign in with Google (InnerTube)",
                        "TV device-code sign-in: approve a short code at youtube.com/activate in any browser, no password asked.",
                        cx,
                    ))
                    .child(
                        self.cta("welcome-google", "Sign in with Google", true)
                            .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.welcome_google(cx)),
                    ),
            )
            .child(
                card()
                    .child(text(
                        "Use browser cookies",
                        "Read a signed-in browser's YouTube session, or import a Netscape cookies.txt.",
                        cx,
                    ))
                    .child(self.cta("welcome-cookies", "Browser cookies", false).on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                        this.welcome_panel = WelcomePanel::Cookies;
                        cx.notify();
                    })),
            )
            .child(
                card()
                    .child(text(
                        "Import data",
                        "Bring subscriptions, playlists and history from FreeTube, YouTube Takeout or NewPipe. No account needed.",
                        cx,
                    ))
                    .child(self.cta("welcome-import", "Import data", false).on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                        this.welcome_panel = WelcomePanel::Import;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .pt_2()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        self.cta("welcome-skip", "Continue without account", false)
                            .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.finish_welcome(cx)),
                    )
                    .child(div().text_xs().text_color(themed(MUTED)).child(self.selectable("welcome-esc", "Esc continues without an account.", cx))),
            )
    }

    fn welcome_cookies(&self, window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        let detected: Vec<&str> = BROWSERS.iter().filter(|(_, spec, _)| Auth::installed(spec)).map(|(name, ..)| *name).collect();
        let mut d = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().text_lg().text_color(themed(TEXT)).child(self.selectable("welcome-cookies-title", "Use browser cookies", cx)))
                    .child(div().flex_1())
                    .child(
                        self.cta("welcome-cookies-back", "Back", false)
                            .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                                this.welcome_panel = WelcomePanel::Choices;
                                cx.notify();
                            }),
                    ),
            )
            .child(div().text_sm().text_color(themed(MUTED)).child(self.selectable(
                "welcome-cookies-intro",
                "Reads youtube.com's session from a browser you are signed in to. No password is ever asked. You can also import a cookies.txt below.",
                cx,
            )))
            .child(div().pt_2().flex().flex_wrap().gap_1().children(BROWSERS.iter().enumerate().map(|(i, (name, spec, _))| {
                self.chip(("welcome-browser", i), *name, self.connect_browser == *spec)
                    .on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| {
                        this.touch_startup_store(STARTUP_BROWSER);
                        this.connect_browser = (*spec).to_string();
                        cx.notify();
                    })
            })))
            .child(div().text_xs().text_color(themed(MUTED)).child(self.selectable(
                "welcome-browsers-detected",
                if detected.is_empty() {
                    "No supported browser found in PATH — importing a cookies.txt below still works.".to_string()
                } else {
                    format!("Detected: {}", detected.join(", "))
                },
                cx,
            )))
            .child(
                div()
                    .pt_1()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        self.cta("welcome-connect-browser", "Connect browser", true)
                            .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.start_connect(cx)),
                    )
                    .child(div().text_xs().text_color(themed(MUTED)).child(self.selectable("welcome-cookies-hint", "Keeps a private copy of the session and refreshes it.", cx))),
            )
            .child(div().pt_3().text_xs().text_color(themed(MUTED)).child(self.selectable("welcome-or-import", "OR IMPORT COOKIES.TXT", cx)))
            .child(self.cookies_file_row(window, cx, "welcome-import-field", "welcome-import-go"))
            .child(div().text_xs().text_color(themed(MUTED)).child(self.selectable(
                "welcome-cookies-private",
                "A Netscape cookies.txt exported from a browser. It contains your YouTube session, so keep it private.",
                cx,
            )));
        if let Some((ok, msg)) = &self.import_msg {
            d = d.child(
                div()
                    .text_xs()
                    .text_color(if *ok { themed(MUTED) } else { themed(ERROR) })
                    .child(self.selectable("welcome-import-status", format!("{} {msg}", if *ok { "✓" } else { "✕" }), cx)),
            );
        }
        d
    }

    fn welcome_import(&self, window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().text_lg().text_color(themed(TEXT)).child(self.selectable("welcome-import-title", "Import data", cx)))
                    .child(div().flex_1())
                    .child(
                        self.cta("welcome-import-back", "Back", false)
                            .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                                this.welcome_panel = WelcomePanel::Choices;
                                cx.notify();
                            }),
                    ),
            )
            .child(div().text_sm().text_color(themed(MUTED)).child(self.selectable(
                "welcome-import-intro",
                "Bring subscriptions, playlists and history from FreeTube, YouTube Takeout or NewPipe. Files stay on this device and no account is needed; importing turns Local only on.",
                cx,
            )))
            .child(self.data_import_panel(window, cx, "welcome-data-import"))
    }

    /// The ACCOUNT section: the Connect YouTube panel (browser, cookies.txt, config.toml),
    /// the three-step check, and cookies.txt import under Advanced.
    pub(crate) fn connect_section(&mut self, window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        let from_toml = self.cfg.cookies_file.is_some() || self.cfg.cookies_from_browser.is_some();
        let is_device = matches!(self.cfg.auth, Auth::Device);
        let source = self.cfg.auth.source_label().unwrap_or_default();
        let config_toml = store::config_dir().join("config.toml");
        let connect = self.connect.clone();
        let detected: Vec<&str> = BROWSERS.iter().filter(|(_, spec, _)| Auth::installed(spec)).map(|(name, ..)| *name).collect();
        let dot_line = |glyph: &'static str, text: String, color: u32, cx: &mut Context<Self>| {
            let key = format!("settings-dot-{glyph}-{}", text.len());
            div()
                .px_4()
                .pb_2()
                .flex()
                .items_center()
                .gap_2()
                .text_sm()
                .child(div().text_color(themed(color)).child(glyph))
                .child(div().text_color(themed(color)).child(self.selectable(key, text, cx)))
        };
        let mut header = div().px_4().pt_4().pb_2().flex().items_center().gap_2().text_xs().text_color(themed(MUTED))
            .child(self.selectable("settings-account-header", "ACCOUNT", cx));
        if let Some(kind) = self.cfg.auth.login_kind() {
            header = header.child(
                div().id("settings-auth-kind").ml_auto().px_2().py(px(1.)).rounded_md()
                    .bg(themed(HOVER)).text_xs().text_color(themed(TEXT)).child(kind),
            );
        }
        let mut d = div().flex().flex_col().child(header);
        if self.device_login_active() {
            let device = self.device_login.clone();
            d = d
                .child(div().px_4().text_sm().text_color(themed(TEXT)).child(self.selectable("settings-device-sign-in", "Sign in with Google", cx)))
                .child(div().px_4().pt_1().text_xs().text_color(themed(MUTED)).child(self.selectable(
                    "settings-device-sign-in-hint",
                    "No password is asked. The app shows a code; open youtube.com/activate in any browser, choose your account and approve it.",
                    cx,
                )));
            if device.starting {
                d = d
                    .child(div().px_4().pt_3().text_sm().text_color(themed(MUTED)).child(self.selectable("settings-requesting-code", "Requesting a sign-in code…", cx)))
                    .child(div().px_4().pt_2().child(self.cta("device-cancel", "Cancel", false).on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                        this.cancel_device_login(cx);
                    })));
            } else if let Some(code) = device.code.clone() {
                let code_text = code.user_code.clone();
                let code_url = code.sign_in_url();
                d = d
                    .child(div().px_4().pt_3().text_sm().text_color(themed(TEXT)).child(self.selectable("settings-activate-hint", "Go to youtube.com/activate and enter this code:", cx)))
                    .child(div().px_4().py_2().text_2xl().text_color(themed(TEXT)).child(self.selectable("settings-device-code", code_text.clone(), cx)))
                    .child(
                        div().px_4().py_1().flex().flex_wrap().gap_2()
                            .child(self.cta("device-copy", "Copy code", false).on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(code_text.clone()));
                                this.notice = Some("Sign-in code copied".into());
                                cx.notify();
                            }))
                            .child(self.cta("device-open", "Open youtube.com/activate", true).on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| {
                                this.open_url(&code_url, cx);
                            }))
                            .child(self.cta("device-cancel", "Cancel", false).on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                                this.cancel_device_login(cx);
                            })),
                    )
                    .child(div().px_4().pt_1().text_xs().text_color(themed(MUTED)).child(self.selectable("settings-waiting-code", "Waiting for you to approve the code…", cx)));
                if let Some(err) = &device.error {
                    d = d.child(div().px_4().pt_1().text_xs().text_color(themed(ERROR)).child(self.selectable("settings-device-error", err.clone(), cx)));
                }
            } else if let Some(err) = &device.error {
                d = d
                    .child(div().px_4().pt_3().text_sm().text_color(themed(ERROR)).child(self.selectable("settings-sign-in-error", format!("✕ {err}"), cx)))
                    .child(
                        div().px_4().pt_2().flex().gap_2()
                            .child(self.cta("device-retry", "Try again", true).on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                                this.start_device_login(cx);
                            }))
                            .child(self.cta("device-cancel", "Cancel", false).on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                                this.cancel_device_login(cx);
                            })),
                    );
            }
            return d;
        }
        match &connect {
            Connect::Idle if !self.cfg.has_auth() => {
                d = d
                    .child(div().px_4().text_sm().text_color(themed(TEXT)).child(self.selectable("settings-sign-in-google", "Sign in with Google", cx)))
                    .child(div().px_4().pt_1().text_xs().text_color(themed(MUTED)).child(self.selectable(
                        "settings-google-hint",
                        "See your subscriptions, playlists and history. No password is asked: approve a short code at youtube.com/activate in any browser.",
                        cx,
                    )))
                    .child(div().px_4().pt_3().child(self.cta("device-go", "Sign in with Google", true).on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                        this.start_device_login(cx);
                    })))
                    .child(div().px_4().pt_4().pb_1().text_xs().text_color(themed(MUTED)).child(self.selectable("settings-or-cookies", "OR USE BROWSER COOKIES", cx)))
                    .child(div().px_4().text_sm().text_color(themed(TEXT)).child(self.selectable("settings-cookies-instead", "Use browser cookies instead", cx)))
                    .child(div().px_4().pt_1().text_xs().text_color(themed(MUTED)).child(self.selectable(
                        "settings-cookies-hint",
                        "Reads youtube.com's session from a browser you are signed in to. No password is ever asked.",
                        cx,
                    )))
                    .child(
                        div().px_4().py_3().flex().flex_wrap().gap_1().children(BROWSERS.iter().enumerate().map(|(i, (name, spec, _))| {
                            self.chip(("browser", i), *name, self.connect_browser == *spec)
                                .on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| {
                                    this.touch_startup_store(STARTUP_BROWSER);
                                    this.connect_browser = (*spec).to_string();
                                    cx.notify();
                                })
                        })),
                    )
                    .child(div().px_4().text_xs().text_color(themed(MUTED)).child(self.selectable(
                        "settings-browsers-detected",
                        if detected.is_empty() {
                            "No supported browser found in PATH — importing a cookies.txt below still works.".to_string()
                        } else {
                            format!("Detected: {}", detected.join(", "))
                        },
                        cx,
                    )))
                    .child(div().px_4().pt_3().child(self.cta("connect-go", "Connect browser", false).on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                        this.start_connect(cx);
                    })))
                    .child(div().px_4().pt_4().pb_1().text_xs().text_color(themed(MUTED)).child(self.selectable("settings-advanced", "ADVANCED", cx)));
                d = d
                    .child(self.cookies_file_row(window, cx, "import-field", "import-go"))
                    .child(div().px_4().pt_1().text_xs().text_color(themed(MUTED)).child(self.selectable(
                        "settings-cookies-private",
                        "A Netscape cookies.txt exported from a browser. It contains your YouTube session, so keep it private.",
                        cx,
                    )));
            }
            Connect::Idle if is_device => {
                let info = oauth::account().unwrap_or_default();
                d = d.child(dot_line("●", format!("Signed in with Google as {}", info.name), TEXT, cx));
                let avatar = info.avatar.clone().map(|url| self.thumb_el("connect-avatar", Some(url), 20., 20., px(10.), cx));
                if info.handle.is_some() || avatar.is_some() {
                    let word = info.handle.as_ref().map(|h| format!("Connected as {h}")).unwrap_or_default();
                    d = d.child(div().px_4().pb_1().flex().items_center().gap_2().text_sm().text_color(themed(MUTED)).children(avatar).child(self.selectable("settings-connected-as", word, cx)));
                }
                d = d.child(
                    div().px_4().py_2().flex().flex_wrap().gap_2()
                        .child(self.cta("connect-test", "Test connection", false).on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                            this.connect = Connect::Running(1);
                            this.run_probe(false, cx);
                        }))
                        .child(self.cta("device-add", "Add account", false).on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                            this.start_device_login(cx);
                        }))
                        .child(self.cta("connect-drop", "Sign out", false).on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                            this.logout(cx);
                        })),
                );
                if let Some(switcher) = self.account_switcher(cx) {
                    d = d.child(div().px_4().pt_2().pb_1().text_xs().text_color(themed(MUTED)).child(self.selectable("settings-switch-account-1", "SWITCH ACCOUNT", cx)));
                    d = d.child(switcher);
                }
            }
            Connect::Idle => {
                d = d.child(dot_line("●", format!("Connected via {source}"), TEXT, cx));
                d = d.child(
                    div().px_4().py_2().flex().flex_wrap().gap_2()
                        .child(self.cta("connect-test", "Test connection", false).on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                            this.connect = Connect::Running(1);
                            this.run_probe(false, cx);
                        }))
                        .child(self.cta("device-go", "Sign in with Google instead", false).on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                            this.start_device_login(cx);
                        }))
                        .child(self.cta("connect-drop", "Log out", false).on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                            this.logout(cx);
                        })),
                );
            }
            Connect::Running(_) => {
                d = d
                    .child(dot_line("●", "Checking your connection…".into(), TEXT, cx))
                    .children(connect.steps(is_device))
                    .child(div().px_4().pt_2().text_xs().text_color(themed(MUTED)).child(self.selectable("settings-switch-note", "This can take up to half a minute.", cx)));
            }
            Connect::Failed { error, .. } => {
                d = d
                    .child(dot_line("✕", "Connection problem".into(), ERROR, cx))
                    .children(connect.steps(is_device))
                    .child(div().px_4().pt_2().text_sm().text_color(themed(MUTED)).child(self.selectable("settings-connect-error", error.clone(), cx)))
                    .child(
                        div().px_4().py_2().flex().gap_2()
                            .child(self.cta("connect-retry", "Try again", false).on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                                // A failed first connect dropped its login again: save it anew.
                                if this.cfg.has_auth() {
                                    this.connect = Connect::Running(1);
                                    this.run_probe(false, cx);
                                } else {
                                    this.start_connect(cx);
                                }
                            }))
                            .child(self.cta("connect-signin", "Sign in again", false).on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| {
                                if is_device {
                                    this.start_device_login(cx);
                                } else {
                                    this.sign_in_again(cx);
                                }
                            }))
                            .when(!from_toml && !is_device, |d| {
                                d.child(self.cta("connect-other", "Choose another browser", false).on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                                    this.choose_another_browser(cx);
                                }))
                            })
                            .when(from_toml || is_device, |d| {
                                d.child(self.cta("connect-drop", "Log out", false).on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                                    this.logout(cx);
                                }))
                            }),
                    )
                    .when(!is_device, |d| {
                        d.child(
                            div().px_4().pb_2().text_xs().text_color(themed(MUTED)).child(self.selectable(
                                "settings-sign-in-trouble",
                                "Signing in keeps failing, or the browser says you are signed out? Close the browser fully and open it again, then press Try again: a browser left running can keep its newest cookies in memory only. If that doesn't help, clear the cookies of youtube.com and google.com in the browser (its Settings → Privacy → Cookies and site data), then sign in again. The app can't clear a browser's cookies for you.",
                                cx,
                            )),
                        )
                    });
            }
            Connect::Done { me } => {
                let connected = if is_device {
                    format!("Signed in with Google as {}", me.name.clone().unwrap_or_else(|| "YouTube account".into()))
                } else {
                    format!("Connected via {source}")
                };
                d = d.child(dot_line("●", connected, TEXT, cx));
                let avatar = me.avatar.clone().map(|url| self.thumb_el("connect-avatar", Some(url), 20., 20., px(10.), cx));
                let word = match (&me.name, &me.handle) {
                    (Some(name), Some(handle)) if !name.is_empty() => format!("{name} · {handle}"),
                    (Some(name), _) if !name.is_empty() => name.clone(),
                    (_, Some(handle)) => format!("Signed in as {handle}"),
                    _ => "Everything checks out.".to_string(),
                };
                d = d.child(div().px_4().pb_1().flex().items_center().gap_2().text_sm().text_color(themed(MUTED)).children(avatar).child(self.selectable("settings-connected-who", word, cx)));
                d = d.children(connect.steps(is_device));
                d = d.child(
                    div().px_4().py_2().flex().flex_wrap().gap_2()
                        .child(self.cta("connect-test", "Test connection", false).on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                            this.connect = Connect::Running(1);
                            this.run_probe(false, cx);
                        }))
                        .when(is_device, |d| d.child(self.cta("device-add", "Add account", false).on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                            this.start_device_login(cx);
                        })))
                        .child(self.cta("connect-drop", "Log out", false).on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                            this.logout(cx);
                        })),
                );
                if is_device {
                    if let Some(switcher) = self.account_switcher(cx) {
                        d = d.child(div().px_4().pt_2().pb_1().text_xs().text_color(themed(MUTED)).child(self.selectable("settings-switch-account-2", "SWITCH ACCOUNT", cx)));
                        d = d.child(switcher);
                    }
                }
            }
        }
        if from_toml {
            d = d.child(div().px_4().pb_2().text_xs().text_color(themed(MUTED)).child(self.selectable("settings-config-path", format!("Edit {} to change", config_toml.display()), cx)));
        }
        if let Some((ok, msg)) = &self.import_msg {
            d = d.child(
                div()
                    .px_4()
                    .pb_2()
                    .text_xs()
                    .text_color(if *ok { themed(MUTED) } else { themed(ERROR) })
                    .child(self.selectable("settings-import-status", format!("{} {msg}", if *ok { "✓" } else { "✕" }), cx)),
            );
        }
        d
    }

    /// The first-run/login modal: InnerTube sign-in, browser cookies, import data, or skip (Esc).
    pub(crate) fn render_welcome(&self, window: &Window, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        let body = match self.welcome_panel {
            WelcomePanel::Choices => self.welcome_choices(cx),
            WelcomePanel::Cookies => self.welcome_cookies(window, cx),
            WelcomePanel::Import => self.welcome_import(window, cx),
        };
        div()
            .id("welcome")
            .occlude()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(themed(BG))
            .child(
                div()
                    .id("welcome-card")
                    .w(px(640.))
                    .max_w(relative(0.92))
                    .max_h(relative(0.92))
                    .overflow_y_scroll()
                    .p_8()
                    .rounded_xl()
                    .bg(themed(PANEL))
                    .border_1()
                    .border_color(themed(BORDER))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(div().text_2xl().text_color(themed(TEXT)).child(self.selectable("welcome-title", "GPUTube", cx)))
                    .child(body)
                    .scrollbar(self.settings.scrollbars),
            )
    }

    /// Searchable Settings rows for the local recommendation filters, with Restore/Unblock actions.
    fn recommendation_filter_rows(&self, cx: &mut Context<Self>) -> Vec<SettingsRow> {
        let hidden = self.rec_filters.hidden_videos.clone();
        let blocked = self.rec_filters.blocked_channels.clone();
        let section = |title: &'static str, id: &'static str, cx: &mut Context<Self>| {
            div()
                .px_4()
                .pt_4()
                .pb_2()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .text_color(themed(MUTED))
                        .child(self.selectable(id, title, cx)),
                )
        };
        let mut rows = Vec::new();
        rows.push(plain_setting_row(
            section("REMOVED FROM RECOMMENDED", "settings-removed-recs", cx)
                .when(!hidden.is_empty(), |d| {
                    d.child(
                        self.chip("restore-all-recommended", "Restore all", false)
                            .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.restore_all_hidden_recommendations(cx)),
                    )
                }),
        ));
        if hidden.is_empty() {
            rows.push(plain_setting_row(
                div().px_4().pb_2().text_xs().text_color(themed(MUTED)).child("No removed recommended videos."),
            ));
        } else {
            for (i, rec) in hidden.into_iter().enumerate() {
                let id = rec.id.clone();
                let mut detail = div().flex().flex_col().gap(px(2.)).flex_1().min_w_0()
                    .child(div().text_sm().text_color(themed(TEXT)).line_clamp(2).child(rec.title));
                if let Some(channel) = rec.channel.filter(|c| !c.trim().is_empty()) {
                    detail = detail.child(div().text_xs().text_color(themed(MUTED)).truncate().child(channel));
                }
                rows.push(keyed_setting_row(
                    format!("rec-removed-{}", rec.id),
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .px_4()
                        .py_2()
                        .child(detail)
                        .child(
                            self.chip(("restore-recommended", i), "Restore", false)
                                .on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| {
                                    this.restore_hidden_recommendation(&id, cx);
                                }),
                        ),
                ));
            }
        }
        rows.push(plain_setting_row(
            section("BLOCKED RECOMMENDATION CHANNELS", "settings-blocked-rec-channels", cx)
                .when(!blocked.is_empty(), |d| {
                    d.child(
                        self.chip("unblock-all-recommended", "Unblock all", false)
                            .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.unblock_all_recommendation_channels(cx)),
                    )
                }),
        ));
        if blocked.is_empty() {
            rows.push(plain_setting_row(
                div().px_4().pb_2().text_xs().text_color(themed(MUTED)).child("No blocked recommendation channels."),
            ));
        } else {
            for (i, channel) in blocked.into_iter().enumerate() {
                let record = channel.clone();
                let detail = div().flex().flex_col().gap(px(2.)).flex_1().min_w_0()
                    .child(div().text_sm().text_color(themed(TEXT)).truncate().child(channel.name))
                    .child(div().text_xs().text_color(themed(MUTED)).truncate().child(
                        channel.url.unwrap_or_else(|| "Blocked from Recommended".into()),
                    ));
                rows.push(keyed_setting_row(
                    format!("rec-blocked-{i}"),
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .px_4()
                        .py_2()
                        .child(detail)
                        .child(
                            self.chip(("unblock-recommended", i), "Unblock", false)
                                .on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| {
                                    this.unblock_recommendation_channel(&record, cx);
                                }),
                        ),
                ));
            }
        }
        rows
    }

    pub(crate) fn render_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        use SettingsSection::*;
        let query = self.settings_filter.to_lowercase();
        let searching = !query.is_empty();
        let text_matches = |label: &str, hint: &str| {
            query.is_empty() || label.to_lowercase().contains(&query) || hint.to_lowercase().contains(&query)
        };
        let section = self.settings_section;
        let show = |label: &str, hint: &str, page: SettingsSection| {
            text_matches(label, hint) && (searching || section == page)
        };
        let heading = |base: &'static str| -> &'static str {
            if searching {
                return base;
            }
            match (section, base) {
                (General, "SHOW") => "GENERAL",
                (Appearance, "SHOW") => "APPEARANCE",
                (Browsing, "SHOW") => "BROWSING",
                (Downloads, "SHOW" | "PLAYER") => "DOWNLOADS",
                (Shortcuts, "SHOW") => "SHORTCUTS",
                (Advanced, "SHOW" | "PLAYER") => "ADVANCED",
                (Playback, "PLAYER") => "PLAYBACK",
                (Controls, "PLAYER BUTTONS" | "PLAYER") => "PLAYER BUTTONS",
                _ => base,
            }
        };
        let local = self.local_data();
        let has_account = self.cfg.has_auth() || local;
        let custom = self.settings.recommendations && self.settings.custom_recs;
        let show_recs = show(
            "Recommendations",
            "source youtube home feed under the player custom topics interests disabled mix evenly hide watched videos removed hidden blocked channels restore unblock",
            Recommendations,
        );
        let mut toggle_row = |i: usize, table: &str, &(label, hint, field): &Toggle, cx: &mut Context<Self>| {
            let editing_topics = label == "Mix topics evenly" && self.topics_changed;
            let on = *field(&mut self.settings);
            let switch = div()
                .w(px(34.))
                .h(px(18.))
                .p(px(2.))
                .rounded_full()
                .flex()
                .when(on, |d| d.justify_end())
                .bg(if on { themed(ACCENT) } else { themed(BORDER) })
                .child(div().size(px(14.)).rounded_full().bg(themed(ON_ACCENT)));
            div()
                .id(("toggle", i))
                .w_full()
                .px_4()
                .py_3()
                .flex()
                .items_center()
                .cursor_pointer()
                .hover(|d| d.bg(themed(HOVER)))
                .child(
                    // min_w_0 lets a long hint wrap instead of pushing the switch out of view.
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(div().text_sm().text_color(themed(TEXT)).child(self.selectable(format!("settings-toggle-label-{i}"), label, cx)))
                        .child(div().text_xs().text_color(themed(MUTED)).child(self.selectable(format!("settings-toggle-hint-{i}"), hint, cx))),
                )
                .child(switch.flex_none().ml_3())
                .when(editing_topics, |d| {
                    d.on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                })
                .on_click_hinted(&self.hint_reg(), cx, move |this, _, window, cx| {
                    if this.text_sel.as_ref().is_some_and(|s| !s.range().is_empty()) {
                        return;
                    }
                    this.toggle(field, cx);
                    if editing_topics {
                        window.blur();
                    }
                })
                .into_any_element()
        };
        // Each section: header and its matching rows (hidden when none match).
        let mut sections: Vec<(&str, Vec<SettingsRow>)> = Vec::new();
        let mut offset = 0;
        for (title, toggles) in [
            ("SHOW", &TOGGLES[..]),
            ("QUICK JUMP", &QUICK_JUMP_TOGGLES[..]),
            ("PLAYER BUTTONS", &BUTTON_TOGGLES[..]),
            ("PLAYER", &PLAYER_TOGGLES[..]),
            ("SUBTITLES", &SUB_TOGGLES[..]),
            ("NOTIFICATIONS", &NOTIFY_TOGGLES[..]),
            ("VIDEO INFO", &INFO_TOGGLES[..]),
            ("DEARROW", &DEARROW_TOGGLES[..]),
        ] {
            let rows = toggles
                .iter()
                .enumerate()
                .filter(|(_, t)| {
                    option_page(title, t.0).is_some_and(|page| show(t.0, t.1, page))
                        && (has_account || !ACCOUNT_ONLY.contains(&t.0))
                        && !(local && matches!(t.0, "Like" | "Dislike"))
                })
                .map(|(i, t)| (Some(toggle_setting_key(title, t.0)), toggle_row(offset + i, title, t, cx)))
                .collect();
            offset += toggles.len();
            sections.push((heading(title), rows));
        }
        let mut rec_rows: Vec<SettingsRow> = Vec::new();
        if show_recs && custom {
            rec_rows.extend(REC_TOGGLES.iter().enumerate().map(|(i, t)| {
                (Some(toggle_setting_key("RECOMMENDATIONS", t.0)), toggle_row(offset + i, "RECOMMENDATIONS", t, cx))
            }));
        }
        if show_recs {
            let enabled = self.settings.recommendations;
            if custom {
                let field = TEXT_FIELDS.iter().position(|t| t.0 == "Topics").unwrap();
                rec_rows.insert(0, keyed_setting_row(
                    text_setting_key("Topics"),
                    self.text_field(field, window, cx),
                ));
                rec_rows.insert(1, plain_setting_row(div().px_4().text_xs().text_color(themed(MUTED))
                    .child("Separate topics with commas. Each refresh searches YouTube for up to five topics.")));
            }
            rec_rows.insert(0, keyed_setting_row(
                choice_setting_key("Source"),
                self.choice_row(
                    "Source",
                    vec![((if self.cfg.has_auth() { "YouTube" } else { "Default" }).into(), enabled && !custom),
                         ("Custom topics".into(), custom), ("Disabled".into(), !enabled)],
                    |s, i| {
                        s.recommendations = i != 2;
                        s.custom_recs = i == 1;
                    }, cx,
                ),
            ));
            rec_rows.extend(self.recommendation_filter_rows(cx));
        }
        if show(ACCENT_LABEL, ACCENT_HINT, Appearance) {
            sections[0].1.insert(0, keyed_setting_row(
                choice_setting_key(ACCENT_LABEL),
                self.accent_row(window, cx),
            ));
        }
        if show("Scrollbars", "hidden on hover always visible", Appearance) {
            use store::ScrollbarMode::*;
            const MODES: [(&str, store::ScrollbarMode); 3] = [("Hidden", Hidden), ("On hover", OnHover), ("Always visible", Always)];
            sections[0].1.insert(0, keyed_setting_row(
                choice_setting_key("Scrollbars"),
                self.choice_row(
                    "Scrollbars",
                    MODES.iter().map(|(label, mode)| (label.to_string(), self.settings.scrollbars == *mode)).collect(),
                    |s, i| s.scrollbars = MODES[i].1,
                    cx,
                ),
            ));
        }
        if show("Vertical tabs", "sidebar rail icons expanded reveal on hover", Appearance) {
            use store::VerticalTabStyle::*;
            const STYLES: [(&str, store::VerticalTabStyle); 3] = [("Icons", Compact), ("Expanded", Expanded), ("Reveal on hover", Hover)];
            sections[0].1.insert(0, keyed_setting_row(
                choice_setting_key("Vertical tabs"),
                self.choice_row(
                    "Vertical tabs",
                    STYLES.iter().map(|(label, style)| (label.to_string(), self.settings.vertical_tabs == *style)).collect(),
                    |s, i| s.vertical_tabs = STYLES[i].1,
                    cx,
                ),
            ));
        }
        if show("Tab position", "tabs strip horizontal vertical top bottom left right sidebar hidden hide off", Appearance) {
            use store::TabPosition::*;
            const POSITIONS: [(&str, store::TabPosition); 5] = [("Top", Top), ("Bottom", Bottom), ("Left", Left), ("Right", Right), ("Hidden", Hidden)];
            sections[0].1.insert(0, keyed_setting_row(
                choice_setting_key("Tab position"),
                self.choice_row(
                    "Tab position",
                    POSITIONS.iter().map(|(label, position)| (label.to_string(), self.settings.tab_position == *position)).collect(),
                    |s, i| s.tab_position = POSITIONS[i].1,
                    cx,
                ),
            ));
        }
        if show("Column layout", "column layout columns position swap left right video player menu tabs list order", Appearance) {
            use store::ColumnLayout::*;
            const LAYOUTS: [(&str, store::ColumnLayout); 2] = [("Video left", VideoLeft), ("Video right", VideoRight)];
            sections[0].1.insert(0, keyed_setting_row(
                choice_setting_key("Column layout"),
                self.choice_row(
                    "Column layout",
                    LAYOUTS.iter().map(|(label, layout)| (label.to_string(), self.settings.column_layout == *layout)).collect(),
                    |s, i| s.column_layout = LAYOUTS[i].1,
                    cx,
                ),
            ));
        }
        if show("Startup tab", "startup default tab left menu first tab launch open recommended subscriptions playlists history downloads watch later up next", General) {
            use store::StartupTab;
            const TABS: [(&str, StartupTab); 7] = [
                ("Recommended", StartupTab::Recommended), ("Subscriptions", StartupTab::Subscriptions),
                ("Playlists", StartupTab::Playlists), ("History", StartupTab::History),
                ("Downloads", StartupTab::Downloads), ("Watch later", StartupTab::WatchLater),
                ("Up next", StartupTab::UpNext),
            ];
            sections[0].1.insert(0, keyed_setting_row(
                choice_setting_key("Startup tab"),
                self.choice_row(
                    "Startup tab",
                    TABS.iter().map(|(label, tab)| (label.to_string(), self.settings.startup_tab == *tab)).collect(),
                    |s, i| s.startup_tab = TABS[i].1,
                    cx,
                ),
            ));
            sections[0].1.insert(1, plain_setting_row(div().px_4().pb_3().text_xs().text_color(themed(MUTED))
                .child("A hidden or unavailable tab falls back to the first visible tab.")));
        }
        let mut source_rows: Vec<SettingsRow> = Vec::new();
        if show("mpv source", "player direct native sabr streaming experimental", Playback) {
            let hint = {
                use crate::backend::native_sabr;
                let native = native_sabr::enabled(&self.settings);
                source_rows.push(keyed_setting_row(
                    choice_setting_key("mpv source"),
                    self.choice_row(
                        "mpv source",
                        vec![("Direct".into(), !native), ("Native SABR (experimental)".into(), native)],
                        |s, i| s.native_sabr = Some(i == 1),
                        cx,
                    ),
                ));
                if native_sabr::helper().is_none() {
                    "Native SABR helper missing. Install sabr-probe beside GPUTube or rebuild with cargo build. Using Direct."
                } else if self.cfg.has_auth() || !crate::backend::proxy::is_direct() {
                    "Native SABR needs a signed-out session and a Direct network connection. Using Direct playback."
                } else {
                    "Native SABR uses mpv without a WebView. Public videos may fail to start. Unsupported videos and failed sessions use Direct playback."
                }
            };
            source_rows.push(plain_setting_row(div().px_4().pb_3().text_xs().text_color(themed(MUTED))
                .child(self.selectable("settings-mpv-source-hint", hint, cx))));
        }
        if show("Video rendering", video_rendering::SEARCH, Playback) {
            use store::VideoRendering;
            let selected = self.settings.video_rendering;
            source_rows.push(keyed_setting_row(
                choice_setting_key("Video rendering"),
                self.choice_row(
                    "Video rendering",
                    VideoRendering::MODES.iter()
                        .map(|&mode| (mode.label().to_owned(), mode == selected))
                        .collect(),
                    |s, i| s.video_rendering = VideoRendering::MODES[i],
                    cx,
                ),
            ));
            source_rows.push(plain_setting_row(
                div()
                    .px_4()
                    .pb_3()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .text_xs()
                    .text_color(themed(MUTED))
                    .child(selected.description())
                    .child(self.selectable("settings-video-status", self.renderer_status(), cx)),
            ));
        }
        sections[3].1.splice(0..0, source_rows);
        let player = &mut sections[3].1;
        if self.settings.sponsorblock && show("SponsorBlock segments", "sponsor ads skip", Playback) {
            player.push(keyed_setting_row(
                segment_setting_key("SponsorBlock segments"),
                self.segment_chips(cx),
            ));
        }
        if show("Max quality", "resolution 1080p", Playback) {
            player.push(keyed_setting_row(
                choice_setting_key("Max quality"),
                self.choice_row(
                    "Max quality",
                    QUALITIES.iter().map(|q| (format!("{q}p"), *q == self.settings.max_quality)).collect(),
                    |s, i| s.max_quality = QUALITIES[i],
                    cx,
                ),
            ));
        }
        if show("Default speed", "playback speed", Playback) {
            player.push(keyed_setting_row(
                choice_setting_key("Default speed"),
                self.choice_row(
                    "Default speed",
                    SPEEDS.iter().map(|v| (format!("{v}×"), *v == self.settings.speed)).collect(),
                    |s, i| s.speed = SPEEDS[i],
                    cx,
                ),
            ));
        }
        let mut sub_rows: Vec<SettingsRow> = Vec::new();
        for (i, (label, hint, _)) in TEXT_FIELDS.iter().enumerate() {
            // The proxy's address goes with the rest of Network.
            if let Some(page) = text_page(label) && show(label, hint, page) && !matches!(*label, "Proxy address" | "Topics") {
                let row = keyed_setting_row(text_setting_key(label), self.text_field(i, window, cx));
                if *label == "Subtitle language" { sub_rows.push(row) } else { player.push(row) }
            }
        }
        if show("Subtitle size", "subtitles captions text size", Playback) {
            sub_rows.push(keyed_setting_row(
                choice_setting_key("Subtitle size"),
                self.choice_row(
                    "Subtitle size",
                    SUB_SCALES.iter().map(|(name, v)| (name.to_string(), *v == self.settings.sub_scale)).collect(),
                    |s, i| s.sub_scale = SUB_SCALES[i].1,
                    cx,
                ),
            ));
        }
        sections[4].1.extend(sub_rows);
        if self.settings.notifications && show("Check every", "notifications minutes interval", Notifications) {
            let row = self.choice_row(
                "Check every",
                NOTIFY_MINUTES.iter().map(|m| (format!("{m} min"), *m == self.settings.notify_minutes)).collect(),
                |s, i| s.notify_minutes = NOTIFY_MINUTES[i],
                cx,
            );
            sections[5].1.push(keyed_setting_row(choice_setting_key("Check every"), row));
        }
        sections.insert(1, ("RECOMMENDATIONS", rec_rows));
        let net = if searching || section == Advanced { self.network_rows(&query, window, cx) } else { Vec::new() };
        sections.push(("NETWORK", net));
        let show_import = show(
            "Import data",
            "Import subscriptions playlists history FreeTube YouTube Takeout NewPipe OPML local",
            Account,
        );
        let show_connect = show(
            "Connect YouTube",
            "account login logged in sign in with google tv device code switch account add account browser connect cookies cookies.txt",
            Account,
        );
        let shortcut_match = |k: &str, what: &str| {
            if searching {
                text_matches(k, what) || text_matches("Keyboard shortcuts", "keys")
            } else {
                section == Shortcuts
            }
        };
        let show_shortcuts = show("Keyboard shortcuts", "keys", Shortcuts);
        let shortcuts_match_any = self.shortcuts().iter().any(|(k, what)| shortcut_match(k, what));
        let nothing = sections.iter().all(|(_, rows)| rows.is_empty())
            && !show_connect
            && !show_import
            && !show_shortcuts
            && !shortcuts_match_any;
        let focused = self.settings_focus.is_focused(window);
        let search = div()
            .id("settings-search")
            .track_focus(&self.settings_focus)
            .mx_4()
            .my_2()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(themed(HOVER))
            .border_1()
            .border_color(if focused { themed(MUTED) } else { themed(BORDER) })
            .text_sm()
            .cursor_text()
            .flex()
            .items_center()
            .gap_2()
            .map(|d| {
                let text = match (self.settings_filter.is_empty(), focused) {
                    (true, false) => div().text_color(themed(MUTED)).child("Search settings").into_any_element(),
                    (_, true) => div().text_color(themed(TEXT)).child(self.caret_text("settings", &self.settings_filter, "Search settings")).into_any_element(),
                    _ => div().text_color(themed(TEXT)).child(self.settings_filter.clone()).into_any_element(),
                };
                d.child(div().flex_1().min_w_0().truncate().child(text))
            })
            .when(!self.settings_filter.is_empty(), |d| {
                d.child(
                    div()
                        .id("settings-search-clear")
                        .size(px(18.))
                        .flex_none()
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|d| d.bg(themed(BORDER)))
                        .child(svg().path(icons::path("close")).size(px(12.)).text_color(themed(MUTED)))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.settings_filter.clear();
                            this.settings_highlight = None;
                            this.settings_jump = None;
                            window.focus(&this.settings_focus);
                            cx.stop_propagation();
                            cx.notify();
                        })),
                )
            })
            .on_click_hinted(&self.hint_reg(), cx, |this, _, window, cx| {
                window.focus(&this.settings_focus);
                cx.notify();
            })
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                match edit_text(&mut this.caret, "settings", &mut this.settings_filter, ev, cx) {
                    Edit::Submit => window.blur(),
                    Edit::Cancel => {
                        this.settings_filter.clear();
                        this.settings_highlight = None;
                        this.settings_jump = None;
                        window.blur();
                    }
                    Edit::Changed => {
                        this.settings_highlight = None;
                        this.settings_jump = None;
                    }
                    Edit::Moved => {}
                    Edit::Ignored => {
                cx.stop_propagation();
                return;
            }
                }
                cx.stop_propagation();
                cx.notify();
            }));
        let nav = div()
            .flex()
            .flex_wrap()
            .gap_1()
            .px_4()
            .pb_2()
            .children(SettingsSection::ALL.into_iter().map(|page| {
                let active = !searching && section == page;
                div()
                    .id(("settings-section", page as usize))
                    .px_2()
                    .py(px(3.))
                    .rounded_full()
                    .text_xs()
                    .bg(if active { themed(ACCENT) } else { themed(HOVER) })
                    .text_color(if active { themed(ON_ACCENT) } else { themed(TEXT) })
                    .cursor_pointer()
                    .hover(|d| d.opacity(0.85))
                    .child(page.label())
                    .on_click_hinted(&self.hint_reg(), cx, move |this, _, window, cx| {
                        this.settings_section = page;
                        this.settings_filter.clear();
                        this.settings_highlight = None;
                        this.settings_jump = None;
                        window.focus(&this.root_focus);
                        cx.notify();
                    })
            }));
        let page_note = (!searching).then(|| match section {
            Appearance => "Appearance changes apply immediately; no restart is needed.",
            QuickJump => "Quick jump changes apply the next time the palette opens; no restart is needed.",
            Playback => "Playback changes apply immediately; changing the source or player options restarts the current video in place, not the app.",
            Controls => "Player-button changes apply to the menu and player controls immediately; no restart is needed.",
            Downloads => "Download changes apply immediately; no restart is needed.",
            Notifications => "Notification changes apply to the next background check immediately; no restart is needed.",
            Account => "Account and import changes apply immediately; no restart is needed.",
            Recommendations => "Removed recommended videos and blocked channels are saved locally and can be restored below; no restart is needed.",
            Advanced => "Advanced changes apply immediately; the Network connection applies to new requests; no app restart is needed.",
            _ => "",
        }).filter(|note| !note.is_empty());
        let mut merged: Vec<(&'static str, Vec<SettingsRow>)> = Vec::new();
        for (title, rows) in sections.into_iter().filter(|(_, rows)| !rows.is_empty()) {
            if let Some((last_title, last_rows)) = merged.last_mut() && *last_title == title {
                last_rows.extend(rows);
            } else {
                merged.push((title, rows));
            }
        }
        let mut pre_rows: Vec<SettingsRow> = Vec::new();
        if show_connect {
            pre_rows.push(keyed_setting_row("action:connect-youtube".into(), self.connect_section(window, cx)));
        }
        if show_import {
            pre_rows.push(keyed_setting_row(
                "action:import-data".into(),
                div()
                    .flex()
                    .flex_col()
                    .child(div().px_4().pt_4().pb_2().text_xs().text_color(themed(MUTED)).child(self.selectable("settings-import-header", "IMPORT DATA", cx)))
                    .child(div().px_4().text_sm().text_color(themed(TEXT)).child(self.selectable("settings-import-title", "Import subscriptions, playlists and history", cx)))
                    .child(div().px_4().pt_1().text_xs().text_color(themed(MUTED)).child(self.selectable(
                        "settings-import-hint",
                        "Read a FreeTube .db, YouTube Takeout subscriptions.csv / watch-history.json / OPML, or NewPipe JSON file into the local stores. After importing, Local only turns on.",
                        cx,
                    )))
                    .child(self.data_import_panel(window, cx, "settings-data-import")),
            ));
        }
        let mut flat: Vec<SettingsRow> = Vec::new();
        flat.push(plain_setting_row(search));
        flat.push(plain_setting_row(nav));
        if let Some(note) = page_note {
            flat.push(plain_setting_row(
                div()
                    .px_4()
                    .pb_2()
                    .text_xs()
                    .text_color(themed(MUTED))
                    .child(self.selectable("settings-page-note", note, cx)),
            ));
        }
        flat.extend(pre_rows);
        if nothing {
            flat.push(plain_setting_row(self.status("No settings match.")));
        }
        for (title, rows) in merged {
            flat.push(plain_setting_row(
                div()
                    .px_4()
                    .pt_4()
                    .pb_2()
                    .text_xs()
                    .text_color(themed(MUTED))
                    .child(self.selectable(format!("settings-section-title-{title}"), title, cx)),
            ));
            flat.extend(rows);
        }
        if query.is_empty() || text_matches("Changes apply", "player") {
            flat.push(plain_setting_row(
                div()
                    .px_4()
                    .pt_2()
                    .text_xs()
                    .text_color(themed(MUTED))
                    .child(self.selectable("settings-apply-note", "Changes apply right away; no app restart is needed (text fields: after Enter).", cx)),
            ));
        }
        if self.settings.sponsorblock && player::sponsorblock_script().is_none() {
            flat.push(plain_setting_row(
                div()
                    .px_4()
                    .pt_1()
                    .text_xs()
                    .text_color(themed(ERROR))
                    .child(self.selectable("settings-sponsorblock-missing", "SponsorBlock script not found: set GPUTUBE_SPONSORBLOCK to sponsorblock_minimal.lua.", cx)),
            ));
        }
        if self.shortcuts().iter().any(|(k, what)| shortcut_match(k, what)) || show_shortcuts {
            flat.push(plain_setting_row(
                div()
                    .px_4()
                    .pt_4()
                    .pb_2()
                    .text_xs()
                    .text_color(themed(MUTED))
                    .child(self.selectable("settings-shortcuts-header", "KEYBOARD SHORTCUTS", cx)),
            ));
            flat.extend(self.shortcuts().iter().filter(|(k, what)| shortcut_match(k, what)).enumerate().map(|(i, (k, what))| {
                plain_setting_row(
                    div()
                        .px_4()
                        .py_1()
                        .flex()
                        .text_sm()
                        .child(div().w(px(190.)).flex_none().text_color(themed(TEXT)).child(self.selectable(format!("settings-key-{i}"), *k, cx)))
                        .child(div().text_color(themed(MUTED)).child(self.selectable(format!("settings-key-what-{i}"), *what, cx))),
                )
            }));
        }
        flat.push(plain_setting_row(
            div()
                .px_4()
                .pt_4()
                .pb_4()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .id("about-github")
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py(px(7.))
                        .rounded_md()
                        .bg(themed(HOVER))
                        .cursor_pointer()
                        .hover(|d| d.bg(themed(BORDER)))
                        .tooltip(tip(REPO_URL))
                        .child(svg().path(icons::path("github")).size(px(16.)).text_color(themed(TEXT)))
                        .child(div().text_sm().text_color(themed(TEXT)).child("GitHub"))
                        .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.open_url(REPO_URL, cx)),
                )
                .child(div().text_xs().text_color(themed(MUTED)).child(self.selectable("settings-version", format!("GPUTube {}", env!("CARGO_PKG_VERSION")), cx))),
        ));
        let highlight = self.settings_highlight.clone();
        let jump = self.settings_jump.clone();
        let scroll_handle = self.settings_scroll.clone();
        let mut jump_index = None;
        let mut rendered: Vec<AnyElement> = Vec::with_capacity(flat.len());
        for (index, (key, row)) in flat.into_iter().enumerate() {
            match key {
                Some(key) => {
                    if jump.as_deref() == Some(key.as_str()) {
                        jump_index = Some(index);
                    }
                    rendered.push(mark_settings_row(&key, row, &highlight));
                }
                None => rendered.push(row),
            }
        }
        if let Some(index) = jump_index && scroll_handle.bounds().size.height > px(0.) {
            scroll_handle.scroll_to_item(index);
            self.settings_jump = None;
        }
        div()
            .id(("settings-page", if searching { SettingsSection::ALL.len() } else { section as usize }))
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .py_2()
            .children(rendered)
            .scrollbar(self.settings.scrollbars)
            .tracked_pane(scroll_handle)
            .into_any_element()
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use SettingsSection::*;

    #[test]
    fn every_settings_toggle_and_text_field_has_an_explicit_page() {
        for (table, toggles) in [
            ("SHOW", &TOGGLES[..]),
            ("QUICK JUMP", &QUICK_JUMP_TOGGLES[..]),
            ("PLAYER BUTTONS", &BUTTON_TOGGLES[..]),
            ("PLAYER", &PLAYER_TOGGLES[..]),
            ("SUBTITLES", &SUB_TOGGLES[..]),
            ("NOTIFICATIONS", &NOTIFY_TOGGLES[..]),
            ("VIDEO INFO", &INFO_TOGGLES[..]),
            ("DEARROW", &DEARROW_TOGGLES[..]),
            ("RECOMMENDATIONS", REC_TOGGLES),
        ] {
            for (label, _, _) in toggles {
                assert!(option_page(table, label).is_some(), "unmapped settings toggle {table}/{label}");
            }
        }
        for (label, _, _) in &TEXT_FIELDS {
            assert!(text_page(label).is_some(), "unmapped settings text field {label}");
        }
    }

    #[test]
    fn settings_pages_match_their_labels() {
        let mut show = vec![
            ("Subscriptions", General), ("Playlists", General), ("History", General),
            ("Tab counters", General), ("Shorts", General), ("Local only", Advanced),
            ("Hide videos with words", Advanced), ("Chapters", Browsing), ("Description", Browsing),
            ("Transcript", Browsing), ("Comments", Browsing), ("Watch later tab", Browsing),
            ("Downloads tab", Downloads), ("Compact video rows", Appearance),
            ("Light theme", Appearance), ("Animations", Appearance), ("Reduce motion", Appearance), ("Vim mode", Shortcuts),
        ];
        #[cfg(not(windows))]
        show.push(("Window buttons", Appearance));
        for (label, page) in show {
            assert_eq!(option_page("SHOW", label), Some(page), "{label}");
        }
        assert_eq!(option_page("SHOW", "Startup tab"), Some(General));
        assert_eq!(option_page("SHOW", "Accent color"), Some(Appearance));
        assert_eq!(option_page("SHOW", "Scrollbars"), Some(Appearance));
        assert_eq!(option_page("SHOW", "Tab position"), Some(Appearance));
        assert_eq!(option_page("SHOW", "Vertical tabs"), Some(Appearance));
        assert_eq!(option_page("SHOW", "Column layout"), Some(Appearance));
        assert_eq!(option_page("SHOW", "Recommendations"), Some(Recommendations));
        for (label, _, _) in &QUICK_JUMP_TOGGLES {
            assert_eq!(option_page("QUICK JUMP", label), Some(QuickJump), "{label}");
        }
        assert_eq!(text_page("Topics"), Some(Recommendations));
        assert_eq!(text_page("Cast command"), Some(Controls));
        assert_eq!(text_page("Subtitle language"), Some(Playback));
        assert_eq!(text_page("Extra mpv options"), Some(Playback));
        assert_eq!(text_page("Download folder"), Some(Downloads));
        assert_eq!(text_page("Hide videos with words"), Some(Advanced));
        assert_eq!(text_page("Proxy address"), Some(Advanced));
        assert!(option_page("SHOW", "Unknown setting").is_none());
        assert!(text_page("Unknown field").is_none());
    }
}
