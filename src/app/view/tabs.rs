use super::*;

impl GpuTube {
    /// A single default-top tab needs no chrome; other placements opt in, Hidden opts out.
    pub(crate) fn workspace_tabs_visible(&self) -> bool {
        if self.settings.tab_position == store::TabPosition::Hidden {
            return false;
        }
        self.tabs_chrome || self.tabs.len() > 1 || self.settings.tab_position != store::TabPosition::Top
    }

    fn vertical_tab_width_target(&self) -> f32 {
        use store::VerticalTabStyle::*;
        match self.settings.vertical_tabs {
            Expanded => 228.,
            Compact => 52.,
            Hover if self.tabs_hovered => 228.,
            Hover => 12.,
        }
    }

    fn vertical_tab_strip_width(&self) -> f32 {
        self.tabs_anim
            .as_ref()
            .map_or_else(|| self.vertical_tab_width_target(), |a| a.value(Instant::now()))
    }

    fn set_vertical_tabs_hovered(&mut self, hovered: bool) {
        if self.settings.vertical_tabs != store::VerticalTabStyle::Hover || self.tabs_hovered == hovered {
            return;
        }
        let from = self.vertical_tab_strip_width();
        self.tabs_hovered = hovered;
        let to = self.vertical_tab_width_target();
        self.tabs_anim = (self.settings.animations && !self.settings.reduce_motion && (from - to).abs() > 0.5)
            .then(|| TabStripAnim::new(from, to));
    }

    pub(crate) fn step_vertical_tabs_anim(&mut self, window: &Window) {
        if self.settings.vertical_tabs != store::VerticalTabStyle::Hover
            || !self.settings.tab_position.vertical()
            || !self.workspace_tabs_visible()
        {
            self.tabs_anim = None;
            return;
        }
        let now = Instant::now();
        if let Some(anim) = &self.tabs_anim {
            if anim.done(now) {
                self.tabs_anim = None;
                // One settled frame releases the transition clip on the native video window.
                window.request_animation_frame();
            } else {
                window.request_animation_frame();
            }
        }
    }

    fn horizontal_tab_strip_height(&self) -> f32 {
        38.
    }

    /// The rectangle occupied by the main panes, excluding the workspace tab strip.
    pub(crate) fn workspace_content_bounds(&self, window: &Window) -> (f32, f32, f32, f32) {
        use store::TabPosition::*;
        let size = window.viewport_size();
        let (w, h) = (f32::from(size.width), f32::from(size.height));
        if !self.workspace_tabs_visible() {
            return (0., 0., w, h);
        }
        if self.settings.tab_position.vertical() {
            let sw = self.vertical_tab_strip_width().min(w);
            match self.settings.tab_position {
                Left => (sw, 0., (w - sw).max(0.), h),
                Right => (0., 0., (w - sw).max(0.), h),
                _ => (0., 0., w, h),
            }
        } else {
            let sh = self.horizontal_tab_strip_height().min(h);
            match self.settings.tab_position {
                Top => (0., sh, w, (h - sh).max(0.)),
                Bottom => (0., 0., w, (h - sh).max(0.)),
                _ => (0., 0., w, h),
            }
        }
    }

    pub(crate) fn workspace_tab_strip(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        if self.settings.tab_position.vertical() {
            self.render_vertical_workspace_tabs(cx)
        } else {
            self.render_horizontal_workspace_tabs(cx)
        }
    }

    fn tab_strip_entries(&self) -> Vec<(u64, String, bool)> {
        (0..self.tabs.len())
            .map(|i| (self.tabs[i].id, self.workspace_tab_title(i), i == self.active_tab))
            .collect()
    }

    fn workspace_tab_main(
        &self,
        cx: &mut Context<Self>,
        index: usize,
        id: u64,
        title: String,
        active: bool,
        compact: bool,
    ) -> Stateful<gpui::Div> {
        let initial = Self::workspace_tab_initial(&title);
        let tooltip = if compact {
            format!("{title} — middle-click to close")
        } else {
            format!("{title} — middle-click to close, or click ×")
        };
        let badge = || div()
            .flex_none()
            .size(px(24.))
            .rounded_md()
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(11.))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .bg(if active { themed(ACCENT) } else { themed(HOVER) })
            .text_color(if active { themed(ON_ACCENT) } else { themed(MUTED) })
            .child(initial.clone());
        let mut main = div()
            .id(("workspace-tab-main", id as usize))
            .flex_1()
            .min_w_0()
            .h_full()
            .px(px(if compact { 4. } else { 8. }))
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .tooltip(tip(tooltip));
        main = if compact {
            main.justify_center().child(badge())
        } else {
            main.child(badge())
                .child(div().flex_1().min_w_0().truncate().text_sm().text_color(if active { themed(TEXT) } else { themed(MUTED) }).child(title))
        };
        main
            .on_mouse_down(MouseButton::Middle, cx.listener(move |this, _, window, cx| {
                this.close_workspace_tab(index, window, cx);
                cx.stop_propagation();
            }))
            .on_click_hinted(&self.hint_reg(), cx, move |this, _, window, cx| {
                if !active {
                    this.switch_workspace_tab(index, window, cx);
                }
            })
    }

    fn workspace_tab_close(&self, cx: &mut Context<Self>, index: usize, id: u64) -> Stateful<gpui::Div> {
        div()
            .id(("workspace-tab-close", id as usize))
            .flex_none()
            .size(px(20.))
            .mr_1()
            .rounded_sm()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|d| d.bg(themed(BORDER)))
            .child(svg().path(icons::path("close")).size(px(12.)).text_color(themed(MUTED)))
            .tooltip(tip("Close tab"))
            .on_click_hinted(&self.hint_reg(), cx, move |this, _, window, cx| {
                cx.stop_propagation();
                this.close_workspace_tab(index, window, cx);
            })
    }

    fn render_horizontal_workspace_tabs(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        use store::TabPosition::*;
        let position = self.settings.tab_position;
        let entries = self.tab_strip_entries();
        let reg = self.hint_reg();
        let tabs: Vec<_> = entries.into_iter().enumerate().map(|(index, (id, title, active))| {
            div()
                .id(("workspace-tab", id as usize))
                .flex()
                .items_center()
                .h(px(30.))
                .w(px(176.))
                .flex_none()
                .rounded_md()
                .when(active, |d| d.bg(themed(HOVER)))
                .border_b_2()
                .border_color(if active { themed(ACCENT).into() } else { Hsla::transparent_black() })
                .child(self.workspace_tab_main(cx, index, id, title, active, false))
                .child(self.workspace_tab_close(cx, index, id))
        }).collect();
        let plus = div()
            .id("workspace-new-tab")
            .flex_none()
            .size(px(30.))
            .rounded_md()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|d| d.bg(themed(HOVER)))
            .child(svg().path(icons::path("add")).size(px(14.)).text_color(themed(MUTED)))
            .tooltip(tip_left("New tab (Ctrl+T)"))
            .on_click_hinted(&reg, cx, |this, _, window, cx| this.new_workspace_tab(window, cx));
        let strip = div()
            .id("workspace-tabs")
            .flex_none()
            .flex()
            .items_center()
            .w_full()
            .h(px(self.horizontal_tab_strip_height()))
            .px_2()
            .gap_1()
            .bg(themed(PANEL))
            .border_color(themed(BORDER))
            .when(position == Top, |d| d.border_b_1())
            .when(position == Bottom, |d| d.border_t_1())
            .child(
                div()
                    .id("workspace-tabs-row")
                    .flex()
                    .items_center()
                    .gap_1()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_x_scroll()
                    .children(tabs),
            )
            .when(self.tabs.len() > 1, |d| {
                d.child(
                    div()
                        .id("workspace-tabs-all")
                        .flex_none()
                        .size(px(30.))
                        .rounded_md()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|d| d.bg(themed(HOVER)))
                        .child(svg().path(icons::path("more")).size(px(14.)).text_color(themed(MUTED)))
                        .tooltip(tip_left("All tabs"))
                        .on_click_hinted(&reg, cx, |this, _, window, cx| this.open_workspace_tabs_menu(window, cx)),
                )
            })
            .child(plus);
        strip.into_any_element()
    }

    /// Popover listing every open workspace tab, so many horizontal tabs stay reachable.
    pub(crate) fn render_workspace_tabs_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if !self.workspace_tabs_menu {
            return None;
        }
        let win = window.viewport_size();
        let (w, h) = (f32::from(win.width), f32::from(win.height));
        let entries = self.tab_strip_entries();
        let row_h = 36.;
        let panel_w = 344f32.min((w - 16.).max(1.));
        let panel_h = (row_h * entries.len() as f32 + 70.).min((h - 16.).max(1.));
        let left = (w - panel_w - 8.).max(8.).min((w - panel_w).max(0.));
        let top = if self.settings.tab_position == store::TabPosition::Bottom {
            (h - panel_h - 46.).max(8.)
        } else {
            (self.workspace_content_bounds(window).1 + 6.).max(8.)
        };
        let top = top.min((h - panel_h - 8.).max(8.));
        let reg = self.hint_reg();
        let rows: Vec<_> = entries.into_iter().enumerate().map(|(index, (id, title, active))| {
            let initial = Self::workspace_tab_initial(&title);
            div()
                .id(("workspace-tabs-menu-row", id as usize))
                .flex()
                .items_center()
                .gap_2()
                .h(px(row_h))
                .px_3()
                .rounded_md()
                .cursor_pointer()
                .when(active, |d| d.bg(themed(HOVER)))
                .hover(|d| d.bg(themed(HOVER)))
                .child(
                    div()
                        .flex_none()
                        .size(px(22.))
                        .rounded_md()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(10.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .bg(if active { themed(ACCENT) } else { themed(HOVER) })
                        .text_color(if active { themed(ON_ACCENT) } else { themed(MUTED) })
                        .child(initial),
                )
                .child(div().flex_1().min_w_0().truncate().text_sm().text_color(if active { themed(TEXT) } else { themed(MUTED) }).child(title))
                .when(active, |d| d.child(div().flex_none().text_xs().text_color(themed(ACCENT_TEXT)).child("Current")))
                .on_click_hinted(&reg, cx, move |this, _, window, cx| {
                    this.close_workspace_tabs_menu(window, cx);
                    this.switch_workspace_tab(index, window, cx);
                })
        }).collect();
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .child(
                    div()
                        .id("workspace-tabs-menu-backdrop")
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .occlude()
                        .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                            this.close_workspace_tabs_menu(window, cx);
                        })),
                )
                .child(fade_in(
                    "workspace-tabs-menu-fade",
                    self.settings.reduce_motion,
                    div()
                        .id("workspace-tabs-menu")
                        .absolute()
                        .left(px(left))
                        .top(px(top))
                        .w(px(panel_w))
                        .h(px(panel_h))
                        .rounded_md()
                        .bg(themed(PANEL))
                        .border_1()
                        .border_color(themed(BORDER))
                        .shadow_lg()
                        .occlude()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .px_3()
                                .h(px(34.))
                                .border_b_1()
                                .border_color(themed(BORDER))
                                .child(div().flex_1().text_xs().text_color(themed(MUTED)).child(format!("OPEN TABS ({})", self.tabs.len())))
                                .child(
                                    div()
                                        .id("workspace-tabs-menu-close")
                                        .size(px(22.))
                                        .rounded_sm()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|d| d.bg(themed(HOVER)))
                                        .child(svg().path(icons::path("close")).size(px(12.)).text_color(themed(MUTED)))
                                        .tooltip(tip("Close (Esc)"))
                                        .on_click_hinted(&reg, cx, |this, _, window, cx| this.close_workspace_tabs_menu(window, cx)),
                                ),
                        )
                        .child(
                            div()
                                .id("workspace-tabs-menu-list")
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_h_0()
                                .gap_1()
                                .p_1()
                                .overflow_y_scroll()
                                .children(rows)
                                .scrollbar(self.settings.scrollbars),
                        )
                        .child(div().flex_none().px_3().py_1().text_xs().text_color(themed(MUTED)).child("Ctrl+Tab switches · Ctrl+Shift+T reopens")),
                ))
                .into_any_element(),
        )
    }

    fn render_vertical_workspace_tabs(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        use store::TabPosition::*;
        use store::VerticalTabStyle::*;
        let position = self.settings.tab_position;
        let style = self.settings.vertical_tabs;
        let width = self.vertical_tab_strip_width();
        let full_width = match style {
            Expanded | Hover => 228.,
            Compact => 52.,
        };
        // Keep the full layout while collapsing so the strip clips smoothly instead of
        // snapping to the collapsed chevron at the start of the transition.
        let expanded = match style {
            Expanded => true,
            Compact => false,
            Hover => self.tabs_hovered || self.tabs_anim.is_some(),
        };
        let entries = self.tab_strip_entries();
        let reg = self.hint_reg();
        let plus = |cx: &mut Context<Self>| {
            div()
                .id("workspace-new-tab-vertical")
                .flex_none()
                .size(px(28.))
                .rounded_md()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|d| d.bg(themed(HOVER)))
                .child(svg().path(icons::path("add")).size(px(14.)).text_color(themed(MUTED)))
                .tooltip(tip_left("New tab (Ctrl+T)"))
                .on_click_hinted(&reg, cx, |this, _, window, cx| this.new_workspace_tab(window, cx))
        };
        let collapsed_hover = style == Hover && !expanded;
        let content_width = if collapsed_hover { width } else { full_width };
        let inner = if collapsed_hover {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(svg().path(icons::path(if position == Left { "chevron-right" } else { "chevron-left" })).size(px(12.)).text_color(themed(MUTED)))
                .into_any_element()
        } else {
            let header = if expanded {
                div()
                    .flex_none()
                    .h(px(36.))
                    .px_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .border_b_1()
                    .border_color(themed(BORDER))
                    .child(div().flex_1().text_xs().font_weight(gpui::FontWeight::MEDIUM).text_color(themed(MUTED)).child("TABS"))
                    .child(plus(cx))
                    .into_any_element()
            } else {
                div()
                    .flex_none()
                    .h(px(36.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .border_b_1()
                    .border_color(themed(BORDER))
                    .child(plus(cx))
                    .into_any_element()
            };
            let tabs = entries.into_iter().enumerate().map(|(index, (id, title, active))| {
                let close = expanded.then(|| self.workspace_tab_close(cx, index, id));
                div()
                    .id(("workspace-tab-v", id as usize))
                    .flex()
                    .items_center()
                    .h(px(36.))
                    .w_full()
                    .rounded_md()
                    .when(active && expanded, |d| d.bg(themed(HOVER)))
                    .when(active, |d| d.border_l_2().border_color(themed(ACCENT)))
                    .child(self.workspace_tab_main(cx, index, id, title, active, !expanded))
                    .children(close)
            });
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(header)
                .child(
                    div()
                        .id("workspace-tabs-list")
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .gap_1()
                        .px_1()
                        .py_1()
                        .overflow_y_scroll()
                        .children(tabs)
                        .scrollbar(self.settings.scrollbars),
                )
                .into_any_element()
        };
        div()
            .id("workspace-tabs")
            .flex_none()
            .w(px(width))
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(themed(PANEL))
            .border_color(themed(BORDER))
            .when(position == Left, |d| d.border_r_1().items_start())
            .when(position == Right, |d| d.border_l_1().items_end())
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if this.settings.vertical_tabs == store::VerticalTabStyle::Hover && this.tabs_hovered != *hovered {
                    this.set_vertical_tabs_hovered(*hovered);
                    this.sync_embed();
                    cx.notify();
                }
            }))
            .child(
                div()
                    .flex_none()
                    .w(px(content_width))
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(inner),
            )
            .into_any_element()
    }
}
