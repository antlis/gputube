use super::*;

/// First header tab shown at startup: the same visible-tab order as `tab_list`, before the app
/// exists. Signed out and not Local only always starts on the anonymous home.
pub(crate) fn startup_tab(st: &Settings, local_only: bool, has_auth: bool, downloads_on: bool) -> Tab {
    if !has_auth && !local_only {
        return Tab::Subscriptions;
    }
    [(st.subscriptions, Tab::Subscriptions), (st.playlists, Tab::Playlists), (st.history, Tab::History), (downloads_on, Tab::Downloads)]
        .into_iter()
        .find_map(|(on, tab)| on.then_some(tab))
        .unwrap_or(Tab::Settings)
}

impl GpuTube {
    /// At most one column is hidden: hiding one brings the other back.
    pub(crate) fn toggle_left_collapsed(&mut self, cx: &mut Context<Self>) {
        self.left_collapsed = !self.left_collapsed;
        self.right_collapsed = false;
        self.sync_embed();
        cx.notify();
    }

    pub(crate) fn toggle_right_collapsed(&mut self, cx: &mut Context<Self>) {
        self.right_collapsed = !self.right_collapsed;
        self.left_collapsed = false;
        self.sync_embed();
        cx.notify();
    }

    /// Give the lower pane the whole right column, or take it back. Nothing to do without a lower pane.
    pub(crate) fn toggle_lower_full(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = window;
        if self.lower_full || self.settings.recommendations || !self.up_next.is_empty() || !self.chapter_list().is_empty() {
            self.lower_full = !self.lower_full;
            self.player_full = false;
            self.sync_embed();
            cx.notify();
        }
    }

    /// Hide the lower pane so the player takes the whole right column, or bring it back.
    pub(crate) fn toggle_player_full(&mut self, cx: &mut Context<Self>) {
        self.player_full = !self.player_full;
        self.lower_full = false;
        self.sync_embed();
        cx.notify();
    }

    /// The lower pane's tabs as shown, in the order its tab bar draws them.
    pub(crate) fn lower_tabs(&self) -> Vec<Lower> {
        let mut tabs = Vec::new();
        if self.settings.recommendations {
            tabs.push(Lower::Recommended);
        }
        if self.description_on() {
            tabs.push(Lower::Description);
        }
        if self.transcript_on() {
            tabs.push(Lower::Transcript);
        }
        if !self.chapter_list().is_empty() {
            tabs.push(Lower::Chapters);
        }
        if self.watch_later_on() {
            tabs.push(Lower::WatchLater);
        }
        if self.comments_on() {
            tabs.push(Lower::Comments);
        }
        tabs.push(Lower::UpNext);
        tabs
    }

    /// The lower pane tab shown now (see the lower pane in `render`).
    pub(crate) fn shown_lower(&self, tabs: &[Lower]) -> Lower {
        match self.lower {
            Lower::Chapters | Lower::Comments | Lower::WatchLater | Lower::Recommended | Lower::Description | Lower::Transcript if !tabs.contains(&self.lower) => tabs[0],
            tab => tab,
        }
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
        if tab == Lower::WatchLater {
            if self.local_data() {
                self.watch_later = Load::Ready(self.local_playlists.watch_later());
            } else if !matches!(self.watch_later, Load::Idle) {
                // Pick up changes made elsewhere; the list shown stays until the new one arrives.
                self.fetch(cx, "watch-later", |s| &mut s.watch_later, Some("watch-later".into()), |cfg, on| yt::group_videos(cfg, ":ytwatchlater", on));
            }
        }
        self.cycle_lower = true;
        self.player_full = false;
        self.right_collapsed = false;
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
        let st = &self.settings;
        if !self.cfg.has_auth() && !self.local_data() {
            // No account tabs: the anonymous home (Subscriptions), local History, Downloads and Settings.
            let mut tabs = vec![Tab::Subscriptions];
            if st.history {
                tabs.push(Tab::History);
            }
            tabs.extend(self.downloads_on().then_some(Tab::Downloads));
            tabs.push(Tab::Settings);
            return tabs;
        }
        let mut tabs: Vec<Tab> = [(st.subscriptions, Tab::Subscriptions), (st.playlists, Tab::Playlists), (st.history, Tab::History), (self.downloads_on(), Tab::Downloads)]
            .into_iter()
            .filter_map(|(on, t)| on.then_some(t))
            .collect();
        tabs.push(Tab::Settings);
        tabs
    }

    /// Resize a layout split by `delta` and persist.
    pub(crate) fn resize_split(&mut self, split: Split, delta: f32, cx: &mut Context<Self>) {
        match split {
            Split::Columns => {
                self.left_collapsed = false;
                self.right_collapsed = false;
                self.settings.split = (self.settings.split + delta).clamp(0.2, 0.8);
                self.sync_embed();
            }
            Split::Player => {
                self.player_full = false;
                self.lower_full = false;
                self.settings.player = (self.settings.player + delta).clamp(0.02, 0.9);
            }
            Split::Continue => {}
        }
        self.settings.save();
        cx.notify();
    }

    pub(crate) fn reset_splits(&mut self, cx: &mut Context<Self>) {
        self.settings.split = 0.5;
        self.settings.player = 0.5;
        self.left_collapsed = false;
        self.right_collapsed = false;
        self.player_full = false;
        self.lower_full = false;
        self.sync_embed();
        self.settings.save();
        cx.notify();
    }
}
