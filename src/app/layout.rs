use super::*;

/// Left-column tabs in the order shown. Account lists only appear when the account or
/// Local only can fill them; Up next is always there.
fn tab_list_for(st: &Settings, local_only: bool, has_auth: bool, downloads: bool) -> Vec<Tab> {
    let account = has_auth || local_only;
    let mut tabs = Vec::new();
    if st.recommendations {
        tabs.push(Tab::Recommended);
    }
    let lists = if account {
        [
            (st.subscriptions, Tab::Subscriptions),
            (st.playlists, Tab::Playlists),
            (st.history, Tab::History),
            (downloads, Tab::Downloads),
            (st.watch_later_tab, Tab::WatchLater),
        ]
    } else {
        [
            (false, Tab::Subscriptions),
            (false, Tab::Playlists),
            (st.history, Tab::History),
            (downloads, Tab::Downloads),
            (false, Tab::WatchLater),
        ]
    };
    tabs.extend(lists.into_iter().filter_map(|(on, tab)| on.then_some(tab)));
    tabs.push(Tab::UpNext);
    tabs.push(Tab::Settings);
    tabs
}

/// First header tab shown at startup: the chosen default when it is visible, else the first visible tab.
pub(crate) fn startup_tab(st: &Settings, local_only: bool, has_auth: bool, downloads: bool) -> Tab {
    let wanted = match st.startup_tab {
        StartupTab::Recommended => Tab::Recommended,
        StartupTab::Subscriptions => Tab::Subscriptions,
        StartupTab::Playlists => Tab::Playlists,
        StartupTab::History => Tab::History,
        StartupTab::Downloads => Tab::Downloads,
        StartupTab::WatchLater => Tab::WatchLater,
        StartupTab::UpNext => Tab::UpNext,
    };
    let tabs = tab_list_for(st, local_only, has_auth, downloads);
    tabs.iter().copied().find(|tab| *tab == wanted).unwrap_or_else(|| tabs.first().copied().unwrap_or(Tab::Settings))
}

const CINEMATIC_SPLIT: f32 = 0.28;
const CINEMATIC_PLAYER: f32 = 0.58;
const LAYOUT_ANIM_MS: u64 = 180;
const COLLAPSED_RAIL_W: f32 = 24.;
const SIDE_PICKER_MIN_W: f32 = 720.;

/// Pane widths in logical pixels for one rendered frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct LayoutMetrics {
    pub(crate) content_w: f32,
    pub(crate) menu_w: f32,
    pub(crate) player_w: f32,
    pub(crate) divider_w: f32,
}

impl LayoutMetrics {
    fn interpolate(self, other: Self, t: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * t;
        Self {
            content_w: other.content_w,
            menu_w: mix(self.menu_w, other.menu_w),
            divider_w: mix(self.divider_w, other.divider_w),
            player_w: mix(self.player_w, other.player_w),
        }
    }
}

/// Width transition from the previous settled layout to a new one.
pub(crate) struct LayoutAnim {
    from: LayoutMetrics,
    to: LayoutMetrics,
    start: Instant,
}

impl LayoutAnim {
    fn visual(&self, now: Instant) -> LayoutMetrics {
        let t = (now.saturating_duration_since(self.start).as_secs_f32() / (LAYOUT_ANIM_MS as f32 / 1000.)).clamp(0., 1.);
        self.from.interpolate(self.to, 1. - (1. - t).powi(3))
    }
}

/// Width transition for the vertical workspace tab strip expanding/collapsing on hover.
pub(crate) struct TabStripAnim {
    from: f32,
    to: f32,
    start: Instant,
}

impl TabStripAnim {
    pub(crate) fn new(from: f32, to: f32) -> Self {
        Self { from, to, start: Instant::now() }
    }

    fn t(&self, now: Instant) -> f32 {
        (now.saturating_duration_since(self.start).as_secs_f32() / (LAYOUT_ANIM_MS as f32 / 1000.)).clamp(0., 1.)
    }

    pub(crate) fn value(&self, now: Instant) -> f32 {
        let t = self.t(now);
        self.from + (self.to - self.from) * (1. - (1. - t).powi(3))
    }

    pub(crate) fn done(&self, now: Instant) -> bool {
        self.t(now) >= 1.
    }
}

/// Rough header tab width: body text plus horizontal padding, rounded to leave breathing room.
fn header_tab_width(label: &str) -> f32 {
    (label.chars().count() as f32 * 7.4 + 24.).max(42.)
}

/// Pick the lower tab to show among `tabs`: the current one when still shown, else the first.
fn shown_lower(current: Lower, tabs: &[Lower]) -> Lower {
    if tabs.contains(&current) { current } else { tabs.first().copied().unwrap_or(Lower::Description) }
}

/// Pane widths for the content area, independent of which physical side each pane takes.
fn target_metrics(content_w: f32, menu_fraction: f32, menu_collapsed: bool, player_collapsed: bool, side_picker: bool) -> LayoutMetrics {
    // A side picker takes the menu column's place at the same width, so the player never shifts.
    if side_picker {
        let menu_w = content_w * menu_fraction;
        let divider_w = 5_f32.min((content_w - menu_w).max(0.));
        return LayoutMetrics {
            content_w,
            menu_w,
            divider_w,
            player_w: (content_w - menu_w - divider_w).max(0.),
        };
    }
    if menu_collapsed && player_collapsed {
        let menu_w = COLLAPSED_RAIL_W.min(content_w);
        let player_w = COLLAPSED_RAIL_W.min((content_w - menu_w).max(0.));
        return LayoutMetrics { content_w, menu_w, player_w, divider_w: 0. };
    }
    if menu_collapsed {
        let menu_w = COLLAPSED_RAIL_W.min(content_w);
        return LayoutMetrics { content_w, menu_w, player_w: (content_w - menu_w).max(0.), divider_w: 0. };
    }
    if player_collapsed {
        let player_w = COLLAPSED_RAIL_W.min(content_w);
        return LayoutMetrics { content_w, menu_w: (content_w - player_w).max(0.), player_w, divider_w: 0. };
    }
    let menu_w = content_w * menu_fraction;
    let divider_w = 5_f32.min((content_w - menu_w).max(0.));
    LayoutMetrics {
        content_w,
        menu_w,
        divider_w,
        player_w: (content_w - menu_w - divider_w).max(0.),
    }
}

impl GpuTube {
    pub(crate) fn side_picker_fits(content_w: f32) -> bool {
        content_w >= SIDE_PICKER_MIN_W
    }

    pub(crate) fn target_layout_metrics(&self, content_w: f32, side_picker: bool) -> LayoutMetrics {
        target_metrics(content_w, self.menu_fraction(), self.menu_collapsed, self.player_collapsed, side_picker)
    }

    /// Whether the menu/list column is on the physical left (the Video right layout).
    pub(crate) fn menu_is_left(&self) -> bool {
        self.settings.column_layout.menu_left()
    }

    /// Whether the physical left column is currently collapsed.
    pub(crate) fn physical_left_collapsed(&self) -> bool {
        if self.menu_is_left() { self.menu_collapsed } else { self.player_collapsed }
    }

    /// Whether the physical right column is currently collapsed.
    pub(crate) fn physical_right_collapsed(&self) -> bool {
        if self.menu_is_left() { self.player_collapsed } else { self.menu_collapsed }
    }

    /// Horizontal span `(left, right)` of the menu/list column inside the content area.
    pub(crate) fn menu_column_span(&self, content_x: f32, content_w: f32) -> (f32, f32) {
        if self.menu_collapsed || self.player_collapsed || self.picker_side {
            return (content_x, content_x + content_w);
        }
        let menu_w = content_w * self.menu_fraction();
        if self.menu_is_left() {
            (content_x, content_x + menu_w)
        } else {
            (content_x + content_w - menu_w, content_x + content_w)
        }
    }

    /// X coordinate of the physical column divider, or the window edge when a column is hidden.
    pub(crate) fn column_divider_x(&self, content_x: f32, content_w: f32) -> f32 {
        if self.physical_left_collapsed() {
            return content_x;
        }
        if self.physical_right_collapsed() {
            return content_x + content_w;
        }
        if self.menu_is_left() {
            content_x + content_w * self.menu_fraction()
        } else {
            content_x + content_w * (1. - self.menu_fraction())
        }
    }

    pub(crate) fn animate_layout_metrics(&mut self, window: &Window, target: LayoutMetrics) -> LayoutMetrics {
        if !self.settings.animations || self.settings.reduce_motion || self.dragging.is_some() {
            let was_animating = self.layout_anim.take().is_some();
            self.last_layout = target;
            if was_animating {
                window.request_animation_frame();
            }
            return target;
        }
        let resized = self.last_layout.content_w > 0. && (self.last_layout.content_w - target.content_w).abs() > 0.5;
        if self.last_layout.content_w <= 0. || resized {
            let was_animating = self.layout_anim.take().is_some();
            self.last_layout = target;
            if was_animating {
                window.request_animation_frame();
            }
            return target;
        }
        let now = Instant::now();
        if self.layout_anim.as_ref().is_none_or(|a| a.to != target) {
            let from = self.layout_anim.as_ref().map_or(self.last_layout, |a| a.visual(now));
            self.layout_anim = (from != target).then_some(LayoutAnim { from, to: target, start: now });
        }
        self.last_layout = target;
        let Some(anim) = &self.layout_anim else { return target };
        if now.saturating_duration_since(anim.start).as_secs_f32() >= LAYOUT_ANIM_MS as f32 / 1000. {
            self.layout_anim = None;
            // One settled frame releases the transition clip on the native video window.
            window.request_animation_frame();
            return target;
        }
        window.request_animation_frame();
        anim.visual(now)
    }

    /// Menu/list column width fraction currently in effect (Cinematic keeps the user's saved split untouched).
    pub(crate) fn menu_fraction(&self) -> f32 {
        if self.cinematic { CINEMATIC_SPLIT } else { self.settings.split }
    }

    /// Player share of the player column when the lower pane is expanded.
    pub(crate) fn player_fraction(&self) -> f32 {
        if self.cinematic { CINEMATIC_PLAYER } else { self.settings.player }
    }

    /// Put back the split, tab, focus ring and list scrolls saved when Cinematic was entered.
    fn restore_cinematic_saved(&mut self) {
        let Some(saved) = self.cinematic_saved.take() else { return };
        self.settings.split = saved.split;
        self.settings.player = saved.player;
        self.lower_full = saved.lower_full;
        self.player_full = saved.player_full;
        self.menu_collapsed = saved.menu_collapsed;
        self.player_collapsed = saved.player_collapsed;
        self.tab = saved.tab;
        self.lower = saved.lower;
        self.kb_focus = saved.kb_focus;
        self.focus_return = saved.focus_return;
        self.vim_cursor = saved.vim_cursor;
        self.vim_list = saved.vim_list;
        self.vim_scroll.scroll_to_item(saved.vim_top, ScrollStrategy::Top);
        self.history_list.scroll_to(gpui::ListOffset {
            item_ix: saved.history_top.0,
            offset_in_item: px(saved.history_top.1),
        });
    }

    /// Toggle the reversible Cinematic viewing mode. It never changes playback or saved settings;
    /// leaving restores the previous split, tab, focus ring and list scroll positions.
    pub(crate) fn toggle_cinematic_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cinematic {
            self.cinematic = false;
            self.cinematic_queue_open = false;
            self.restore_cinematic_saved();
            self.tab_overflow = false;
            self.tab_overflow_return = None;
            self.kb_hold = self.kb_focus.is_some();
            self.notice = Some("Restored layout".into());
        } else {
            self.close_tab_overflow();
            let row_h = video_row_h(self.settings.compact_rows);
            let vim_top = scroll_window(&self.vim_scroll, row_h, 600.).0;
            let history_top = self.history_list.logical_scroll_top();
            self.cinematic_saved = Some(CinematicSaved {
                split: self.settings.split,
                player: self.settings.player,
                lower_full: self.lower_full,
                player_full: self.player_full,
                menu_collapsed: self.menu_collapsed,
                player_collapsed: self.player_collapsed,
                tab: self.tab,
                lower: self.lower,
                kb_focus: self.kb_focus,
                focus_return: self.focus_return,
                vim_cursor: self.vim_cursor,
                vim_list: self.vim_list.clone(),
                vim_top,
                history_top: (history_top.item_ix, f32::from(history_top.offset_in_item)),
            });
            self.cinematic = true;
            self.cinematic_queue_open = false;
            self.menu_collapsed = false;
            self.player_collapsed = false;
            self.lower_full = false;
            self.player_full = false;
            self.notice = Some("Cinematic mode — z or Restore layout returns".into());
        }
        self.sync_embed();
        cx.notify();
        // Follow the focus ring once more after the new layout has registered its targets.
        cx.on_next_frame(window, |this, _, cx| {
            if this.kb_focus.is_some() {
                cx.notify();
            }
        });
    }

    pub(crate) fn toggle_cinematic_queue(&mut self, cx: &mut Context<Self>) {
        if self.cinematic && !self.lower_tabs().is_empty() {
            self.cinematic_queue_open = !self.cinematic_queue_open;
            self.sync_embed();
            cx.notify();
        }
    }

    /// Header tabs split into the ones that fit and the overflow chooser's entries.
    pub(crate) fn header_tabs_layout(&self, menu_px: f32) -> (Vec<(String, Tab)>, Vec<(String, Tab)>, bool) {
        let st = &self.settings;
        let auth = self.cfg.has_auth();
        let narrow = menu_px < 340.;
        let compact_labels = menu_px < 430.;
        let all: Vec<(String, Tab)> = self
            .tab_list()
            .into_iter()
            .filter(|tab| !auth || *tab != Tab::Settings)
            .map(|tab| {
                let (n, more) = match tab {
                    Tab::Recommended => {
                        let recs = if !self.settings.custom_recs && !auth && self.recs.items().is_empty() {
                            self.anon.items()
                        } else {
                            self.recs.items()
                        };
                        (recs.iter().filter(|v| !self.recommendation_hidden(v)).count(), false)
                    }
                    Tab::Subscriptions if auth || self.local_data() => (self.subs.groups.items().len(), false),
                    Tab::Playlists if auth || self.local_data() => (self.playlists.groups.items().len(), false),
                    Tab::History if self.history_local() => (self.history.items.len(), false),
                    Tab::History => (self.yt_history.items().len(), self.yt_history_next.is_some()),
                    Tab::Downloads => (self.downloads.pending_count(), false),
                    Tab::WatchLater => (self.watch_later.items().len(), false),
                    Tab::UpNext => (self.up_next.len(), false),
                    _ => (0, false),
                };
                let label = match (tab, auth) {
                    (Tab::Recommended, _) => "Recommended".to_string(),
                    (Tab::Settings, false) if !self.local_data() => "Sign in".to_string(),
                    (Tab::Subscriptions, _) => "Subscriptions".to_string(),
                    (Tab::Settings, _) => "Settings".to_string(),
                    (Tab::Playlists, _) => "Playlists".to_string(),
                    (Tab::History, _) => "History".to_string(),
                    (Tab::Downloads, _) => "Downloads".to_string(),
                    (Tab::WatchLater, _) => "Watch later".to_string(),
                    (Tab::UpNext, _) => "Up next".to_string(),
                    (Tab::Search, _) => "Search".to_string(),
                };
                let label = if tab == Tab::Downloads && n > 0 {
                    format!("{label} ({n})")
                } else if n == 0 || !st.tab_counts || compact_labels {
                    label
                } else {
                    format!("{label} ({n}{})", if more { "+" } else { "" })
                };
                (label, tab)
            })
            .collect();
        // With the menu column on the right, window controls share the header row.
        let controls_space = if st.window_buttons && !cfg!(windows) && !self.menu_is_left() { 3. * 30. } else { 0. };
        let icon_space = if narrow { 3. * 30. + 22. } else { 4. * 30. + 34. } + controls_space;
        let avail = (menu_px - icon_space).max(48.);
        let total: f32 = all.iter().map(|(label, _)| header_tab_width(label)).sum();
        if total <= avail {
            return (all, Vec::new(), narrow);
        }
        let budget = (avail - 34.).max(40.);
        let mut chosen = vec![false; all.len()];
        if let Some(active) = all.iter().position(|(_, tab)| *tab == self.tab) {
            chosen[active] = true;
            let mut left = budget - header_tab_width(&all[active].0);
            for (i, (label, _)) in all.iter().enumerate() {
                if chosen[i] {
                    continue;
                }
                let w = header_tab_width(label);
                if w <= left {
                    chosen[i] = true;
                    left -= w;
                }
            }
        } else {
            let mut left = budget;
            for (i, (label, _)) in all.iter().enumerate() {
                let w = header_tab_width(label);
                if w <= left {
                    chosen[i] = true;
                    left -= w;
                }
            }
        }
        let visible: Vec<_> = all.iter().enumerate().filter(|(i, _)| chosen[*i]).map(|(_, item)| item.clone()).collect();
        let hidden: Vec<_> = all.into_iter().enumerate().filter(|(i, _)| !chosen[*i]).map(|(_, item)| item).collect();
        (visible, hidden, narrow)
    }

    /// Folded lower-pane strip shown in Cinematic while the lower pane is collapsed.
    pub(crate) fn render_cinematic_strip(&self, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        let tabs = self.lower_tabs();
        let label = match self.shown_lower(&tabs) {
            Lower::Description => "Description",
            Lower::Comments => "Comments",
        };
        let title = if tabs.is_empty() { "CINEMATIC".to_string() } else { format!("CINEMATIC · {label}") };
        div()
            .id("cinematic-strip")
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .h(px(40.))
            .px_3()
            .border_t_1()
            .border_color(themed(BORDER))
            .child(div().text_xs().text_color(themed(MUTED)).child(title))
            .child(div().flex_1())
            .when(!tabs.is_empty(), |d| {
                d.child(
                    self.chip("cinematic-expand", "Expand panel", false)
                        .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.toggle_cinematic_queue(cx)),
                )
            })
            .child(
                self.chip("cinematic-restore", "Restore layout", true)
                    .on_click_hinted(&self.hint_reg(), cx, |this, _, window, cx| this.toggle_cinematic_mode(window, cx)),
            )
    }

    /// Hide or show whichever column sits physically on the left.
    pub(crate) fn toggle_left_collapsed(&mut self, cx: &mut Context<Self>) {
        if self.menu_is_left() { self.toggle_menu_collapsed(cx); } else { self.toggle_player_collapsed(cx); }
    }

    /// Hide or show whichever column sits physically on the right.
    pub(crate) fn toggle_right_collapsed(&mut self, cx: &mut Context<Self>) {
        if self.menu_is_left() { self.toggle_player_collapsed(cx); } else { self.toggle_menu_collapsed(cx); }
    }

    /// At most one column is hidden: hiding one brings the other back.
    pub(crate) fn toggle_menu_collapsed(&mut self, cx: &mut Context<Self>) {
        self.menu_collapsed = !self.menu_collapsed;
        self.player_collapsed = false;
        self.sync_embed();
        cx.notify();
    }

    pub(crate) fn toggle_player_collapsed(&mut self, cx: &mut Context<Self>) {
        self.player_collapsed = !self.player_collapsed;
        self.menu_collapsed = false;
        self.sync_embed();
        cx.notify();
    }

    /// Give the lower pane the whole player column, or take it back. Nothing to do without a lower pane.
    pub(crate) fn toggle_lower_full(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = window;
        if self.cinematic {
            self.toggle_cinematic_queue(cx);
            return;
        }
        if self.lower_full || self.description_on() || self.comments_on() {
            self.lower_full = !self.lower_full;
            self.player_full = false;
            self.sync_embed();
            cx.notify();
        }
    }

    /// Hide the lower pane so the player takes the whole player column, or bring it back.
    pub(crate) fn toggle_player_full(&mut self, cx: &mut Context<Self>) {
        if self.cinematic {
            self.toggle_cinematic_queue(cx);
            return;
        }
        self.player_full = !self.player_full;
        self.lower_full = false;
        self.sync_embed();
        cx.notify();
    }

    /// The lower pane's tabs as shown, in the order its tab bar draws them.
    pub(crate) fn lower_tabs(&self) -> Vec<Lower> {
        let mut tabs = Vec::new();
        if self.description_on() {
            tabs.push(Lower::Description);
        }
        if self.comments_on() {
            tabs.push(Lower::Comments);
        }
        tabs
    }

    /// The lower pane tab shown now (see the lower pane in `render`).
    pub(crate) fn shown_lower(&self, tabs: &[Lower]) -> Lower {
        shown_lower(self.lower, tabs)
    }

    /// `[` / `]`: go to the previous (-1) or next (1) tab, through the header tabs and then the
    /// lower pane's, wrapping around: the same tabs as the number keys.
    pub(crate) fn cycle_tabs(&mut self, step: isize, cx: &mut Context<Self>) {
        let header = self.tab_list();
        let lower = self.lower_tabs();
        let at = if self.cycle_lower {
            header.len() + lower.iter().position(|t| *t == self.shown_lower(&lower)).unwrap_or(0)
        } else {
            header.iter().position(|t| *t == self.tab).unwrap_or(0)
        };
        let next = (at as isize + step).rem_euclid((header.len() + lower.len()) as isize) as usize;
        if next < header.len() {
            self.select_tab(header[next], cx);
        } else {
            self.show_lower(lower[next - header.len()], cx);
        }
    }

    pub(crate) fn show_lower(&mut self, tab: Lower, cx: &mut Context<Self>) {
        self.lower = tab;
        self.cycle_lower = true;
        self.player_full = false;
        self.player_collapsed = false;
        cx.notify();
    }

    /// Jump to a tab by number, in the order shown: the header row first, then the lower
    /// pane's. Nothing if there are fewer.
    pub(crate) fn tab_number(&mut self, n: usize, cx: &mut Context<Self>) {
        let header = self.tab_list();
        if n <= header.len() {
            self.select_tab(header[n - 1], cx);
        } else if let Some(tab) = self.lower_tabs().get(n - header.len() - 1).copied() {
            self.show_lower(tab, cx);
        }
    }

    /// Header tabs in order, as shown.
    pub(crate) fn tab_list(&self) -> Vec<Tab> {
        let mut tabs = tab_list_for(&self.settings, self.local_data(), self.cfg.has_auth(), self.downloads_on());
        // A channel opened from a video while signed out lives in the Subscriptions page.
        if !self.cfg.has_auth() && !self.local_data() && self.subs.open.is_some() && !tabs.contains(&Tab::Subscriptions) {
            let after_recs = usize::from(tabs.first() == Some(&Tab::Recommended));
            tabs.insert(after_recs, Tab::Subscriptions);
        }
        tabs
    }

    /// Resize a layout split by `delta` and persist.
    pub(crate) fn resize_split(&mut self, split: Split, delta: f32, cx: &mut Context<Self>) {
        if self.cinematic && !matches!(split, Split::Continue | Split::Downloads) {
            return;
        }
        match split {
            Split::Columns => {
                self.menu_collapsed = false;
                self.player_collapsed = false;
                // `delta` grows the physical left column; `split` is the menu column's fraction.
                let delta_menu = if self.menu_is_left() { delta } else { -delta };
                self.settings.split = (self.settings.split + delta_menu).clamp(0.2, 0.8);
                self.sync_embed();
            }
            Split::Player => {
                self.player_full = false;
                self.lower_full = false;
                self.settings.player = (self.settings.player + delta).clamp(0.02, 0.9);
            }
            Split::Continue | Split::Downloads => {}
        }
        self.settings.save();
        cx.notify();
    }

    pub(crate) fn reset_splits(&mut self, cx: &mut Context<Self>) {
        if self.cinematic {
            self.restore_cinematic_saved();
        }
        self.cinematic = false;
        self.cinematic_queue_open = false;
        self.cinematic_saved = None;
        self.tab_overflow = false;
        self.tab_overflow_return = None;
        self.settings.split = 0.5;
        self.settings.player = 0.5;
        self.menu_collapsed = false;
        self.player_collapsed = false;
        self.player_full = false;
        self.lower_full = false;
        self.sync_embed();
        self.settings.save();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shown_lower_handles_empty_and_missing_tabs() {
        assert!(shown_lower(Lower::Comments, &[]) == Lower::Description);
        assert!(shown_lower(Lower::Description, &[Lower::Comments]) == Lower::Comments);
        assert!(shown_lower(Lower::Comments, &[Lower::Description, Lower::Comments]) == Lower::Comments);
    }

    #[test]
    fn left_tabs_follow_the_menu_order_and_startup_falls_back_to_the_first_visible() {
        let mut st = Settings::default();
        assert_eq!(
            tab_list_for(&st, false, true, true),
            vec![Tab::Recommended, Tab::Subscriptions, Tab::Playlists, Tab::History, Tab::Downloads, Tab::UpNext, Tab::Settings]
        );
        assert_eq!(startup_tab(&st, false, true, true), Tab::Recommended);
        st.watch_later_tab = true;
        assert_eq!(
            tab_list_for(&st, false, true, true),
            vec![Tab::Recommended, Tab::Subscriptions, Tab::Playlists, Tab::History, Tab::Downloads, Tab::WatchLater, Tab::UpNext, Tab::Settings]
        );
        // A hidden or unavailable default falls back to the first visible tab.
        st.startup_tab = StartupTab::WatchLater;
        assert_eq!(startup_tab(&st, false, true, false), Tab::WatchLater);
        st.watch_later_tab = false;
        assert_eq!(startup_tab(&st, false, true, false), Tab::Recommended);
        st.recommendations = false;
        assert_eq!(startup_tab(&st, false, true, false), Tab::Subscriptions);
        st.startup_tab = StartupTab::History;
        assert_eq!(startup_tab(&st, false, true, false), Tab::History);
        // Signed out without Local only, account tabs are hidden.
        assert_eq!(tab_list_for(&st, false, false, false), vec![Tab::History, Tab::UpNext, Tab::Settings]);
    }

    #[test]
    fn vertical_tab_strip_animation_eases_to_its_target() {
        let anim = TabStripAnim::new(12., 228.);
        let now = anim.start;
        assert_eq!(anim.value(now), 12.);
        assert!(!anim.done(now));
        let mid = anim.value(now + Duration::from_millis(LAYOUT_ANIM_MS / 2));
        assert!(mid > 12. && mid < 228.);
        assert!(anim.done(now + Duration::from_millis(LAYOUT_ANIM_MS + 1)));
        assert_eq!(anim.value(now + Duration::from_millis(LAYOUT_ANIM_MS + 1)), 228.);
    }

    #[test]
    fn column_metrics_keep_menu_fraction_and_collapse_or_picker_cleanly() {
        let split = target_metrics(1000., 0.45, false, false, false);
        assert_eq!((split.menu_w, split.divider_w, split.player_w), (450., 5., 545.));
        let menu_hidden = target_metrics(1000., 0.45, true, false, false);
        assert_eq!((menu_hidden.menu_w, menu_hidden.divider_w, menu_hidden.player_w), (24., 0., 976.));
        let player_hidden = target_metrics(1000., 0.45, false, true, false);
        assert_eq!((player_hidden.menu_w, player_hidden.divider_w, player_hidden.player_w), (976., 0., 24.));
        let both_hidden = target_metrics(1000., 0.45, true, true, false);
        assert_eq!((both_hidden.menu_w, both_hidden.player_w), (24., 24.));
        // A side picker replaces the menu column in place: same split, even from a collapsed menu.
        let replaced = target_metrics(1000., 0.45, true, false, true);
        assert_eq!((replaced.menu_w, replaced.divider_w, replaced.player_w), (450., 5., 545.));
        assert_eq!(replaced, split);
    }

    #[test]
    fn layout_metrics_interpolate_cleanly() {
        assert!(!GpuTube::side_picker_fits(719.));
        assert!(GpuTube::side_picker_fits(720.));
        let from = LayoutMetrics { content_w: 1000., menu_w: 450., divider_w: 5., player_w: 545. };
        let to = LayoutMetrics { content_w: 1000., menu_w: 24., divider_w: 0., player_w: 976. };
        assert_eq!(from.interpolate(to, 0.), from);
        assert_eq!(from.interpolate(to, 1.), to);
        let mid = from.interpolate(to, 0.5);
        assert_eq!(mid.menu_w + mid.divider_w + mid.player_w, 1000.);
    }
}
