use super::*;

impl GpuTube {
    /// Extend the text selection while the button that started it is held (the press starts it
    /// in `textsel::text`; the window root and the picker overlay both forward moves here).
    pub(crate) fn text_drag(&mut self, position: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        if self.text_press && self.text_sel.as_mut().is_some_and(|sel| sel.drag_to(position)) {
            cx.notify();
        }
    }

    /// Release at the end of a pressed mouse: a press that never dragged selects nothing.
    pub(crate) fn text_release(&mut self) {
        self.text_press = false;
        if self.text_sel.as_ref().is_some_and(|sel| sel.range().is_empty()) {
            self.text_sel = None;
        }
    }

    /// Keys while the Play-all / Up next decision is open.
    pub(crate) fn queue_prompt_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        let plain = !k.modifiers.control && !k.modifiers.alt && !k.modifiers.platform;
        match k.key.as_str() {
            "escape" => self.cancel_queue_prompt(window, cx),
            "k" if plain => self.resolve_queue_prompt(true, window, cx),
            "r" if plain => self.resolve_queue_prompt(false, window, cx),
            _ => {}
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Keyboard shortcuts; see SHORTCUTS. Text fields stop the keys they use from reaching here.
    pub(crate) fn shortcut(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        if self.quick_jump {
            self.quick_jump_key(ev, window, cx);
            cx.stop_propagation();
            return;
        }
        if k.key == "escape" && self.welcome_visible() {
            self.finish_welcome(cx);
            cx.stop_propagation();
            return;
        }
        if self.queue_prompt.is_some() {
            self.queue_prompt_key(ev, window, cx);
            return;
        }
        if self.quit_prompt {
            // The dialog is modal: Escape cancels it, other keys do nothing.
            if k.key == "escape" {
                self.quit_prompt = false;
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if self.confirm_delete_download.is_some() {
            if k.key == "escape" {
                self.cancel_delete_download(cx);
            }
            cx.stop_propagation();
            return;
        }
        if self.confirm_clear_downloads {
            if k.key == "escape" {
                self.cancel_clear_downloads_list(cx);
            }
            cx.stop_propagation();
            return;
        }
        if k.key == "escape" && self.picker.is_some() {
            self.close_picker(window, cx);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.playlist_menu.is_some() && k.key == "escape" {
            self.close_playlist_menu();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.video_menu.is_some() && k.key == "escape" {
            self.close_video_menu(cx);
            cx.stop_propagation();
            return;
        }
        if self.channel_menu.is_some() && k.key == "escape" {
            self.close_channel_menu();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if k.key == "escape" && self.workspace_tabs_menu {
            self.close_workspace_tabs_menu(window, cx);
            cx.stop_propagation();
            return;
        }
        if k.key == "escape" && self.tab_overflow {
            self.close_tab_overflow();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.fullscreen && k.key == "escape" {
            self.player.set_fullscreen(false);
            cx.stop_propagation();
            return;
        }
        if k.key == "tab" && !k.modifiers.control && !k.modifiers.alt && !k.modifiers.platform {
            self.kb_step(k.modifiers.shift, window);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.kb_focus.is_some() {
            match k.key.as_str() {
                "enter" | "space" if !k.modifiers.control && !k.modifiers.alt && self.kb_activate(window, cx) => {
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "escape" => {
                    self.kb_focus = None;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                // Any other key goes back to being a shortcut (Space pauses again, and so on),
                // except Cinematic, which keeps the ring to hand back when the layout returns.
                _ if !self.cinematic_shortcut(ev) => self.kb_focus = None,
                _ => {}
            }
        }
        // Escape lets go of a selection — unless Escape is spoken for by something else on
        // screen (a dialog, search mode, the key list), which each take it below.
        let escape = k.key == "escape";
        let escape_busy = self.picker.is_some()
            || self.searching
            || self.show_keys
            || self.hints.is_some()
            || (matches!(self.tab, Tab::Subscriptions | Tab::Playlists) && self.browser(self.tab).open.is_some());
        if escape && !escape_busy && self.text_sel.take().is_some() {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if k.modifiers.control
            && k.key == "z"
            && (self.history_undo.is_some() || self.rec_undo.is_some())
            && self.root_focus.is_focused(window)
            && self.picker.is_none()
            && !self.searching
            && self.video_menu.is_none()
            && self.channel_menu.is_none()
            && self.playlist_menu.is_none()
        {
            let history_is_latest = match (&self.history_undo, &self.rec_undo) {
                (Some(history), Some(recommendation)) => history.at >= recommendation.at,
                (Some(_), None) => true,
                (None, Some(_)) => false,
                (None, None) => false,
            };
            if history_is_latest {
                self.undo_history_removal(cx);
            } else {
                self.undo_recommendation_change(cx);
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.settings.vim && self.vim_key(ev, window, cx) {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if k.modifiers.control && k.key == "c" && !k.modifiers.shift && !k.modifiers.alt {
            // Ctrl+C over text the mouse selected (a text field's own copy runs first, there).
            if let Some(sel) = self.text_sel.as_ref() && !sel.range().is_empty() {
                cx.write_to_clipboard(ClipboardItem::new_string(sel.text().to_string()));
                cx.stop_propagation();
                return;
            }
        }
        if k.modifiers.control && k.key == "v" {
            // Ctrl+V outside a text field: play the YouTube link on the clipboard.
            match cx.read_from_clipboard().and_then(|c| c.text()).and_then(|t| yt::parse_link(&t)) {
                Some(link) => self.open_link(link, cx),
                None => self.notice = Some("No YouTube link on the clipboard".into()),
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if k.modifiers.control && k.key == "f" && self.focus_filter(window) {
            self.left_collapsed = false;
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if k.modifiers.alt && !k.modifiers.control && !k.modifiers.platform && matches!(k.key.as_str(), "left" | "right") {
            self.nav_go(k.key == "right", cx);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if k.modifiers.control || k.modifiers.alt || k.modifiers.platform {
            return;
        }
        let active = self.state.is_some() || self.casting.is_some();
        // "?" is Shift+/ on most layouts: check the typed character before the "/" key.
        if k.key_char.as_deref() == Some("?") || (self.show_keys && k.key == "escape") {
            self.show_keys = !self.show_keys;
            self.sync_embed();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if k.key == "escape" {
            if self.workspace_tabs_menu {
                self.close_workspace_tabs_menu(window, cx);
            } else if self.picker.is_some() {
                self.close_picker(window, cx);
            } else if self.tab_overflow {
                self.close_tab_overflow();
            } else if self.tab_panel_open {
                self.tab_panel_open = false;
            } else if self.searching && self.search_filters_open {
                self.search_filters_open = false;
            } else if self.searching {
                self.close_search(window, cx);
            } else if matches!(self.tab, Tab::Subscriptions | Tab::Playlists) {
                self.close_open(self.tab, cx);
            } else {
                return;
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if !k.modifiers.shift {
            if let Ok(n @ 1..=9) = k.key.parse::<usize>() {
                self.tab_number(n, cx);
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }
        let action = self.keys.normal_action(k.key.as_str(), k.key_char.as_deref(), k.modifiers.shift).map(str::to_owned);
        match action.as_deref() {
            Some("play_pause" | "play_pause_alt") => self.toggle_play(cx),
            Some("seek_back_5") if active => self.step_seek(-5., cx),
            Some("seek_forward_5") if active => self.step_seek(5., cx),
            Some("seek_back_10") if active => self.step_seek(-10., cx),
            Some("seek_forward_10") if active => self.step_seek(10., cx),
            Some("fullscreen") if active && self.casting.is_none() => self.player.set_fullscreen(!self.fullscreen),
            Some("mute") => self.player.toggle_mute(),
            Some("subtitles") => self.toggle_subtitles(cx),
            Some("cast") => self.cast_to(None, cx),
            Some("volume_up" | "volume_up_alt") => self.change_volume(5., cx),
            Some("volume_down" | "volume_down_alt") => self.change_volume(-5., cx),
            Some("player_full") => self.toggle_player_full(cx),
            Some("lower_full") => self.toggle_lower_full(window, cx),
            Some("right_column") => self.toggle_right_collapsed(cx),
            Some("left_column") => self.toggle_left_collapsed(cx),
            Some("cinematic") => self.toggle_cinematic_mode(window, cx),
            Some("tab_prev") => self.cycle_tabs(-1, cx),
            Some("tab_next") => self.cycle_tabs(1, cx),
            Some("copy_link_time") => self.copy_link_at_time(cx),
            Some("copy_link") => self.copy_link(cx),
            Some("open_browser") => self.open_in_browser(cx),
            Some("watch_later") => self.watch_later(cx),
            Some("next") => self.next_prev(true, cx),
            Some("prev") => self.next_prev(false, cx),
            Some("search") => self.open_search(window, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Whether this key is bound to Cinematic (so the Tab focus ring survives the toggle).
    fn cinematic_shortcut(&self, ev: &KeyDownEvent) -> bool {
        let k = &ev.keystroke;
        if k.modifiers.control || k.modifiers.alt || k.modifiers.platform {
            return false;
        }
        if self.settings.vim {
            if self.vim_g || self.vim_y || self.vim_w {
                return false;
            }
            let token = match &k.key_char {
                Some(c) if c != " " => c.as_str(),
                _ => k.key.as_str(),
            };
            self.keys.vim_action(token) == Some("cinematic")
        } else {
            self.keys.normal_action(k.key.as_str(), k.key_char.as_deref(), k.modifiers.shift) == Some("cinematic")
        }
    }

    /// Vim mode keys; returns whether the key was used. See VIM_SHORTCUTS.
    pub(crate) fn vim_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let k = &ev.keystroke;
        if k.modifiers.alt || k.modifiers.platform {
            return false;
        }
        // The typed character when there is one ("G" for Shift+g), else the key's name.
        let token = match (&k.key_char, k.modifiers.control) {
            (_, true) => format!("C-{}", k.key),
            (Some(c), false) if c != " " => c.clone(),
            _ => k.key.clone(),
        };
        if self.hints.is_some() {
            self.hint_key(&token, window, cx);
            return true;
        }
        let pending_g = std::mem::take(&mut self.vim_g);
        let pending_y = std::mem::take(&mut self.vim_y);
        let pending_w = std::mem::take(&mut self.vim_w);
        if pending_w {
            let action = self.keys.vim_w_action(&token).unwrap_or(match token.as_str() {
                ">" | "l" => "resize_left_grow",
                "<" | "h" => "resize_left_shrink",
                "+" | "k" => "resize_player_grow",
                "-" | "j" => "resize_player_shrink",
                "=" => "resize_reset",
                _ => "",
            });
            match action {
                "resize_left_grow" => self.resize_split(Split::Columns, 0.05, cx),
                "resize_left_shrink" => self.resize_split(Split::Columns, -0.05, cx),
                "resize_player_grow" => self.resize_split(Split::Player, 0.05, cx),
                "resize_player_shrink" => self.resize_split(Split::Player, -0.05, cx),
                "resize_reset" => self.reset_splits(cx),
                _ if token == "escape" => {}
                _ => return false,
            }
            return true;
        }
        let active = self.state.is_some() || self.casting.is_some();
        let page = 10;
        // Prefix chords (g, y, C-w) are structural; their second key is configurable.
        let chord_action = if pending_g {
            self.keys.vim_chord_action("g", &token).map(str::to_owned)
        } else if pending_y {
            self.keys.vim_chord_action("y", &token).map(str::to_owned)
        } else {
            None
        };
        let action = if chord_action.is_some() {
            chord_action
        } else {
            if !pending_g && !pending_y {
                if token == "g" { self.vim_g = true; return true; }
                if token == "y" { self.vim_y = true; return true; }
                if token == "C-w" { self.vim_w = true; return true; }
            }
            // Special cases not modeled as simple actions.
            if token == "?" {
                self.show_keys = !self.show_keys;
                self.sync_embed();
                return true;
            }
            if token == "escape" && self.show_keys {
                self.show_keys = false;
                self.sync_embed();
                return true;
            }
            if token == "escape" || token == "backspace" {
                if self.workspace_tabs_menu {
                    self.close_workspace_tabs_menu(window, cx);
                } else if self.picker.is_some() {
                    self.close_picker(window, cx);
                } else if self.tab_overflow {
                    self.close_tab_overflow();
                } else if self.tab_panel_open {
                    self.tab_panel_open = false;
                } else if self.searching && self.search_filters_open {
                    self.search_filters_open = false;
                } else if self.searching {
                    self.close_search(window, cx);
                } else if matches!(self.tab, Tab::Subscriptions | Tab::Playlists) {
                    self.close_open(self.tab, cx);
                }
                return true;
            }
            if let Ok(n @ 1..=9) = token.parse::<usize>() {
                self.tab_number(n, cx);
                return true;
            }
            self.keys.vim_action(&token).map(str::to_owned)
        };
        let Some(action) = action else { return false; };
        match action.as_str() {
            "play_pause" => self.toggle_play(cx),
            "seek_back_5" if active => self.step_seek(-5., cx),
            "seek_forward_5" if active => self.step_seek(5., cx),
            "seek_back_10" if active => self.step_seek(-10., cx),
            "seek_forward_10" if active => self.step_seek(10., cx),
            "fullscreen" if active && self.casting.is_none() => self.player.set_fullscreen(!self.fullscreen),
            "mute" => self.player.toggle_mute(),
            "subtitles" => self.toggle_subtitles(cx),
            "cast" => self.cast_to(None, cx),
            "volume_up" | "volume_up_alt" => self.change_volume(5., cx),
            "volume_down" => self.change_volume(-5., cx),
            "next" => self.next_prev(true, cx),
            "prev" => self.next_prev(false, cx),
            "copy_link" => self.copy_link(cx),
            "copy_link_time" => self.copy_link_at_time(cx),
            "open_browser" => self.open_in_browser(cx),
            "watch_later" => self.watch_later(cx),
            "move_down" => self.vim_move(1, window),
            "move_up" => self.vim_move(-1, window),
            "page_down" => self.vim_move(page, window),
            "page_up" => self.vim_move(-page, window),
            "filter" => {
                self.focus_filter(window);
            }
            "go_first" => self.vim_move(isize::MIN, window),
            "go_last" => self.vim_move(isize::MAX, window),
            "open" | "open_alt" => self.vim_activate(cx),
            "back" => {
                if self.picker.is_some() {
                    self.close_picker(window, cx);
                } else if self.searching {
                    self.close_search(window, cx);
                } else if matches!(self.tab, Tab::Subscriptions | Tab::Playlists) {
                    self.close_open(self.tab, cx);
                }
            }
            "tab_prev" => self.vim_tab(-1, cx),
            "tab_next" => self.vim_tab(1, cx),
            "enqueue" => {
                let selected = self.left_videos().and_then(|mut rows| rows.nth(self.vim_cursor).cloned());
                if let Some(v) = selected {
                    self.enqueue(v, cx);
                }
            }
            "hints" => {
                let window_size = window.viewport_size();
                // Only what's on screen (the list may have laid out rows below the fold).
                let registry = if self.video_menu.is_some() || self.tab_overflow { &self.menu_hint_targets } else { &self.hint_targets };
                let targets: Vec<_> = registry
                    .borrow()
                    .iter()
                    .filter(|(b, _)| {
                        let c = b.center();
                        c.y > px(0.) && c.y < window_size.height && c.x > px(0.) && c.x < window_size.width
                    })
                    .cloned()
                    .collect();
                if !targets.is_empty() {
                    self.hints = Some((targets, String::new()));
                }
            }
            "player_full" => self.toggle_player_full(cx),
            "lower_full" => self.toggle_lower_full(window, cx),
            "right_column" => self.toggle_right_collapsed(cx),
            "left_column" => self.toggle_left_collapsed(cx),
            "cinematic" => self.toggle_cinematic_mode(window, cx),
            "list_tab_prev" => self.cycle_tabs(-1, cx),
            "list_tab_next" => self.cycle_tabs(1, cx),
            "search" => self.open_search(window, cx),
            _ => return false,
        }
        self.prefetch_cursor(cx);
        true
    }

    /// A key in hint mode: narrow down by label, click the target once a label is complete.
    pub(crate) fn hint_key(&mut self, token: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((targets, typed)) = &mut self.hints else { return };
        match token {
            "escape" => self.hints = None,
            "backspace" => {
                typed.pop();
            }
            t if t.len() == 1 && HINT_CHARS.contains(t) => {
                typed.push_str(t);
                let labels = hint_label_list(targets.len());
                let matching: Vec<usize> = (0..targets.len()).filter(|&i| labels[i].starts_with(typed.as_str())).collect();
                match matching.as_slice() {
                    [] => self.hints = None,
                    [i] if labels[*i] == *typed => {
                        // Run the element's own click handler.
                        let action = targets[*i].1.clone();
                        self.hints = None;
                        action(self, window, cx);
                    }
                    _ => {}
                }
            }
            _ => self.hints = None,
        }
    }

    /// Clickable things on screen in Tab order: the left column first, then the right one, each
    /// from top to bottom.
    pub(crate) fn menu_hint_reg(&self) -> HintReg {
        HintReg { targets: self.menu_hint_targets.clone() }
    }

    pub(crate) fn kb_targets(&self, window: &Window) -> Vec<HintTarget> {
        let size = window.viewport_size();
        let (content_x, _, content_w, _) = self.workspace_content_bounds(window);
        let divider_x = if self.left_collapsed {
            px(content_x)
        } else if self.right_collapsed {
            px(content_x + content_w)
        } else {
            px(content_x + content_w * self.column_fraction())
        };
        let registry = if self.video_menu.is_some() || self.tab_overflow { &self.menu_hint_targets } else { &self.hint_targets };
        let mut targets: Vec<HintTarget> = registry
            .borrow()
            .iter()
            .filter(|(b, _)| {
                let c = b.center();
                b.size.width > px(1.) && b.size.height > px(1.) && c.x > px(0.) && c.x < size.width && c.y > px(0.) && c.y < size.height
            })
            .cloned()
            .collect();
        targets.sort_by_key(|(b, _)| ((b.center().x >= divider_x) as u8, (f32::from(b.origin.y) / 12.).round() as i32, f32::from(b.origin.x) as i32));
        targets
    }

    /// The target the ring is on: the one closest to where it was last seen.
    pub(crate) fn kb_current(&self, targets: &[HintTarget]) -> Option<usize> {
        let at = self.kb_focus?;
        let gap = |b: &GBounds<GPixels>| {
            [b.origin.x - at.origin.x, b.origin.y - at.origin.y, b.size.width - at.size.width, b.size.height - at.size.height]
                .iter()
                .map(|d| f32::from(*d).abs())
                .sum::<f32>()
        };
        (0..targets.len()).min_by(|&i, &j| gap(&targets[i].0).total_cmp(&gap(&targets[j].0)))
    }

    /// Tab / Shift+Tab: move the focus ring to the next / previous clickable thing.
    pub(crate) fn kb_step(&mut self, back: bool, window: &mut Window) {
        if self.show_keys || self.picker.is_some() || self.channel_menu.is_some() || self.playlist_menu.is_some() || self.hints.is_some() {
            return;
        }
        // Leave a text field, so typing doesn't go into it any more.
        window.focus(&self.root_focus);
        let targets = self.kb_targets(window);
        let n = targets.len();
        if n == 0 {
            return;
        }
        let next = match (self.kb_current(&targets), back) {
            (Some(i), false) => (i + 1) % n,
            (Some(i), true) => (i + n - 1) % n,
            (None, false) => 0,
            (None, true) => n - 1,
        };
        self.kb_focus = Some(targets[next].0);
    }

    /// Enter / Space on the focus ring: do what clicking that thing does.
    pub(crate) fn kb_activate(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.show_keys
            || self.picker.is_some()
            || self.channel_menu.is_some()
            || self.playlist_menu.is_some()
            || self.queue_prompt.is_some()
            || self.hints.is_some()
        {
            return false;
        }
        let targets = self.kb_targets(window);
        let Some(i) = self.kb_current(&targets) else { return false };
        let action = targets[i].1.clone();
        action(self, window, cx);
        true
    }

    /// Where `on_click_hinted` registers click targets this frame.
    pub(crate) fn hint_reg(&self) -> HintReg {
        HintReg { targets: self.hint_targets.clone() }
    }

    /// Move the selection, scrolling only when it would leave the visible rows.
    pub(crate) fn vim_move(&mut self, by: isize, window: &Window) {
        let len = self.left_count();
        if len == 0 {
            return;
        }
        let cursor = (self.vim_cursor as isize).saturating_add(by).clamp(0, len as isize - 1) as usize;
        self.vim_cursor = cursor;
        let row_h = video_row_h(self.settings.compact_rows);
        // History shows Continue watching rows above its scrolling list.
        let (offset, row_h) = match self.tab {
            Tab::History => (self.continue_rows(), row_h),
            Tab::Subscriptions
                if self.subs.open.as_ref().is_some_and(|g| g.id != FEED_ID)
                    && self.subs.view == ChannelView::Playlists =>
            {
                (0, 44.)
            }
            Tab::Subscriptions | Tab::Playlists if self.browser_ref(self.tab).open.is_none() && !(self.tab == Tab::Subscriptions && self.subs_live) => (0, 44.),
            _ => (0, row_h),
        };
        let Some(ix) = cursor.checked_sub(offset) else {
            // In Continue watching, which scrolls on its own.
            let (top, visible) = scroll_window(&self.continue_scroll, row_h, self.settings.continue_height);
            if cursor < top {
                self.continue_scroll.scroll_to_item(cursor, ScrollStrategy::Top);
            } else if cursor >= top + visible {
                self.continue_scroll.scroll_to_item(cursor, ScrollStrategy::Bottom);
            }
            return;
        };
        if self.tab == Tab::History {
            let row = self.history_row_index(ix);
            if cursor + 1 == len {
                // Unmeasured rows have no height yet. Jump by index and let GPUI
                // fill the viewport above the last row.
                self.history_list.scroll_to(gpui::ListOffset { item_ix: row, offset_in_item: px(0.) });
            } else {
                self.history_list.scroll_to_reveal_item(row);
            }
            return;
        }
        let (top, visible) = scroll_window(&self.vim_scroll, row_h, f32::from(window.viewport_size().height) - 160.);
        if ix < top {
            self.vim_scroll.scroll_to_item(ix, ScrollStrategy::Top);
        } else if ix >= top + visible {
            self.vim_scroll.scroll_to_item(ix, ScrollStrategy::Bottom);
        }
    }

    pub(crate) fn vim_activate(&mut self, cx: &mut Context<Self>) {
        match self.left_item(self.vim_cursor) {
            Some(Item::Group(g))
                if self.tab == Tab::Subscriptions
                    && self.subs.open.as_ref().is_some_and(|ch| ch.id != FEED_ID)
                    && self.subs.view == ChannelView::Playlists =>
            {
                self.open_playlist(g, cx);
            }
            Some(Item::Group(g)) => self.open_group(self.tab, g, cx),
            Some(Item::Video(v, queue)) => self.play(v, Some(queue), cx),
            None => {}
        }
    }

    pub(crate) fn vim_tab(&mut self, step: isize, cx: &mut Context<Self>) {
        let tabs = self.tab_list();
        let i = tabs.iter().position(|t| *t == self.tab).unwrap_or(0) as isize;
        let next = (i + step).rem_euclid(tabs.len() as isize) as usize;
        self.select_tab(tabs[next], cx);
    }

    /// Identifies the list in the left column; the Vim selection resets when it changes.
    pub(crate) fn left_key(&self) -> String {
        match self.tab {
            Tab::Subscriptions | Tab::Playlists => {
                let b = self.browser_ref(self.tab);
                format!("{:?}-{:?}-{:?}", self.tab, b.open.as_ref().map(|g| &g.id), b.view)
            }
            Tab::History => format!("History-{}-{}", self.history_shorts(), self.history_local()),
            tab => format!("{tab:?}"),
        }
    }

    pub(crate) fn shortcuts(&self) -> &'static [(&'static str, &'static str)] {
        if self.settings.vim { &VIM_SHORTCUTS } else { &SHORTCUTS }
    }

    /// Whether row `i` of the left list is the Vim selection.
    pub(crate) fn vim_selected(&self, i: usize) -> bool {
        self.settings.vim && self.vim_cursor == i
    }
}
