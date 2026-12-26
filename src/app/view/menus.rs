use super::*;

impl GpuTube {
    /// The right-click menu of a playlist: Play here, and Cast (one row per target). A backdrop closes it.
    pub(crate) fn render_playlist_menu(&self, window: &Window, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let (group, pos, _) = self.playlist_menu.clone()?;
        let targets = self.cast_targets();
        let many = targets.len() > 1;
        const MENU_W: f32 = 220.;
        let (content_x, content_y, content_w, content_h) = self.workspace_content_bounds(window);
        let column_right = if self.left_collapsed || self.right_collapsed { content_x + content_w } else { content_x + self.column_fraction() * content_w };
        let left = f32::from(pos.x).min(column_right - MENU_W - 8.).max(content_x + 8.);
        let content_bottom = content_y + content_h;
        let top = f32::from(pos.y).min(content_bottom - 48. - 28. - 36. * (targets.len() + 11) as f32).max(content_y + 8.);
        let play_group = group.clone();
        let download_group = group.clone();
        let download_audio_group = group.clone();
        let (rename, describe, delete) = (group.clone(), group.clone(), group.clone());
        let local = self.local_data();
        // Only playlists opened from the Playlists tab are yours to rename, delete or change
        // privacy; Watch later and Liked videos can't be changed this way either.
        let editable = self.playlist_menu_editable && !matches!(group.id.as_str(), "WL" | "LL");
        let row = |id: &'static str| div().id(id).px_3().py_2().text_sm().cursor_pointer().text_color(themed(TEXT)).hover(|d| d.bg(themed(BORDER)));
        let privacy_rows: Vec<_> = if local {
            Vec::new()
        } else {
            [("Make public", "PUBLIC"), ("Make unlisted", "UNLISTED"), ("Make private", "PRIVATE")]
                .into_iter()
                .filter(|(_, privacy)| group.privacy.as_deref().map(str::to_uppercase).as_deref() != Some(*privacy))
                .map(|(label, privacy)| {
                    let g = group.clone();
                    row(privacy).child(label).on_click(cx.listener(move |this, _, _, cx| this.set_playlist_privacy(g.clone(), privacy, cx)))
                })
                .collect()
        };
        let confirming = self.confirm_delete_playlist.as_deref() == Some(group.id.as_str());
        let rows: Vec<_> = targets
            .into_keys()
            .enumerate()
            .map(|(i, name)| {
                let (g, target) = (group.clone(), name.clone());
                div()
                    .id(("playlist-menu-cast", i))
                    .px_3()
                    .py_2()
                    .text_sm()
                    .cursor_pointer()
                    .text_color(themed(TEXT))
                    .hover(|d| d.bg(themed(BORDER)))
                    .child(if many { format!("Cast to {name}") } else { "Cast".to_string() })
                    .on_click(cx.listener(move |this, _, _, cx| this.cast_playlist(g.clone(), target.clone(), cx)))
            })
            .collect();
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .child(
                    div()
                        .id("playlist-menu-backdrop")
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .occlude()
                        .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { this.close_playlist_menu(); cx.notify(); }))
                        .on_mouse_down(MouseButton::Right, cx.listener(|this, _, _, cx| { this.close_playlist_menu(); cx.notify(); })),
                )
                .child(fade_in("playlist-menu-fade", self.settings.reduce_motion, div()
                        .id("playlist-menu")
                        .absolute()
                        .left(px(left))
                        .top(px(top))
                        .occlude()
                        .on_hover(cx.listener(|this, hovered: &bool, _, _| {
                            this.menu_hovered = *hovered;
                            if let (false, Some((_, _, at))) = (*hovered, &mut this.playlist_menu) {
                                *at = Instant::now();
                            }
                        }))
                        .w(px(MENU_W))
                        .py_1()
                        .rounded_md()
                        .bg(themed(HOVER))
                        .border_1()
                        .border_color(themed(BORDER))
                        .shadow_lg()
                        .child(div().px_3().py_1().text_xs().text_color(themed(MUTED)).truncate().child(group.title.clone()))
                        .child(
                            div()
                                .id("playlist-menu-play")
                                .px_3()
                                .py_2()
                                .text_sm()
                                .cursor_pointer()
                                .text_color(themed(TEXT))
                                .hover(|d| d.bg(themed(BORDER)))
                                .child("Play")
                                .on_click(cx.listener(move |this, _, _, cx| this.play_playlist(play_group.clone(), cx))),
                        )
                        .when(self.settings.download_button, |d| {
                            d.child(
                                row("playlist-menu-download")
                                    .child("Download playlist")
                                    .on_click(cx.listener(move |this, _, _, cx| this.download_playlist(download_group.clone(), DownloadKind::Video, cx))),
                            )
                            .child(
                                row("playlist-menu-download-audio")
                                    .child("Download audio only")
                                    .on_click(cx.listener(move |this, _, _, cx| this.download_playlist(download_audio_group.clone(), DownloadKind::Audio, cx))),
                            )
                        })
                        .children(rows)
                        .when(editable, |d| {
                            d.child(div().my_1().h(px(1.)).bg(themed(BORDER)))
                                .child(row("playlist-menu-rename").child("Rename").on_click(cx.listener(move |this, _, window, cx| {
                                    this.edit_playlist_name(PlaylistEdit::Rename(rename.id.clone()), rename.title.clone(), window, cx)
                                })))
                                .when(!local, |d| {
                                    d.child(row("playlist-menu-describe").child("Edit description").on_click(cx.listener(move |this, _, window, cx| {
                                        this.edit_playlist_name(PlaylistEdit::Describe(describe.id.clone()), String::new(), window, cx)
                                    })))
                                })
                                .children(privacy_rows)
                                .child(
                                    row("playlist-menu-delete")
                                        .text_color(if confirming { themed(ERROR) } else { themed(TEXT) })
                                        .child(if confirming { "Click again to delete" } else { "Delete" })
                                        .on_click(cx.listener(move |this, _, _, cx| this.delete_playlist(delete.clone(), cx))),
                                )
                        }))),
        )
    }

    /// The right-click menu of a video: actions, the player rows when opened over the player,
    /// and the playlists in a scrolling list. A backdrop closes it.
    pub(crate) fn render_video_menu(&self, window: &Window, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let (video, pos, over_player, _) = self.video_menu.clone()?;
        let can_save = self.cfg.has_auth() || self.local_data();
        let gear = self.player_menu && self.gear_menu;
        let show_save = can_save && !self.player_menu;
        let in_recs = self.menu_in_recs && !self.player_menu;
        let can_block_rec_channel = video.channel.as_deref().is_some_and(|c| !c.trim().is_empty()) || video.channel_url.is_some();
        let rec_remove_video = video.clone();
        let rec_block_video = video.clone();
        let queued = self.up_next.iter().any(|v| v.id == video.id);
        let video_downloaded = self.is_downloaded_kind(&video.id, DownloadKind::Video);
        let audio_downloaded = self.is_downloaded_kind(&video.id, DownloadKind::Audio);
        let downloaded = video_downloaded || audio_downloaded;
        let selection_here = !self.player_menu
            && self.tab == Tab::Downloads
            && self.downloads_selected.len() > 1
            && (self.downloads_selected.contains(&(video.id.clone(), DownloadKind::Video))
                || self.downloads_selected.contains(&(video.id.clone(), DownloadKind::Audio)));
        let selection_count = self.downloads_selected.len();
        let video_progress = self.downloads.active_label(&video.id, DownloadKind::Video);
        let audio_progress = self.downloads.active_label(&video.id, DownloadKind::Audio);
        let show_video_download = !video_downloaded || video_progress.is_some();
        let show_audio_download = !audio_downloaded || audio_progress.is_some();
        let show_download = self.settings.download_button && (show_video_download || show_audio_download);
        let icon_cell = |icon: &'static str| {
            div()
                .size(px(16.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(svg().path(icons::path(icon)).size(px(15.)).text_color(themed(MUTED)))
        };
        let row = |id: &'static str, icon: Option<&'static str>, label: String| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                .text_sm()
                .cursor_pointer()
                .text_color(themed(TEXT))
                .hover(|d| d.bg(themed(BORDER)))
                .child(
                    div()
                        .size(px(16.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .when_some(icon, |d, name| d.child(icon_cell(name))),
                )
                .child(div().flex_1().min_w_0().truncate().child(label))
        };
        let check = |ticked: bool| {
            div()
                .size(px(16.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .when(ticked, |d| d.child(svg().path(icons::path("check")).size(px(14.)).text_color(themed(ACCENT_TEXT))))
        };
        // Ticked when the video is already in the playlist; clicking toggles, like the groups menu.
        let lists = self.menu_lists.as_ref().filter(|(id, _)| *id == video.id).and_then(|(_, l)| l.clone());
        let loading = lists.is_none();
        let total_lists = lists.as_ref().map_or(0, Vec::len);
        let query = self.menu_filter.trim().to_lowercase();
        let list_rows: Vec<_> = lists
            .unwrap_or_default()
            .into_iter()
            .filter(|o| query.is_empty() || o.title.to_lowercase().contains(&query))
            .enumerate()
            .map(|(i, o)| {
                let (v, member) = (video.clone(), o.contains);
                let pl = Group { id: o.id.clone(), title: o.title.clone(), url: String::new(), thumb: None, subscribers: None, privacy: None };
                div()
                    .id(("video-menu-playlist", i))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .text_sm()
                    .cursor_pointer()
                    .text_color(themed(TEXT))
                    .hover(|d| d.bg(themed(BORDER)))
                    .child(check(member))
                    .child(div().min_w_0().truncate().child(o.title.clone()))
                    .on_click_hinted(&self.menu_hint_reg(), cx, move |this, _, _, cx| {
                        this.close_video_menu(cx);
                        if member {
                            this.remove_from_playlist(pl.clone(), v.clone(), cx);
                        } else {
                            this.save_video_to(v.clone(), pl.clone(), cx);
                        }
                    })
            })
            .collect();
        let n_lists = list_rows.len();
        let no_matches = total_lists > 0 && n_lists == 0;

        // One panel at a time: the main menu, or the list for the submenu that was opened.
        #[derive(Clone, Copy, PartialEq)]
        enum Page {
            Quality,
            Speed,
            Audio,
            Sleep,
        }
        let page = if gear {
            if self.quality_menu {
                Some(Page::Quality)
            } else if self.speed_menu {
                Some(Page::Speed)
            } else if self.audio_menu {
                Some(Page::Audio)
            } else if self.sleep_menu {
                Some(Page::Sleep)
            } else {
                None
            }
        } else {
            None
        };

        let speed = self.settings.speed;
        let speed_rows: Vec<_> = SPEEDS
            .iter()
            .enumerate()
            .filter(|_| page == Some(Page::Speed))
            .map(|(i, &v)| {
                div()
                    .id(("video-menu-speed-option", i))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .text_sm()
                    .cursor_pointer()
                    .text_color(themed(TEXT))
                    .hover(|d| d.bg(themed(BORDER)))
                    .child(check((v - speed).abs() < 0.001))
                    .child(if (v - 1.0).abs() < 0.001 { format!("{v}× (Normal)") } else { format!("{v}×") })
                    .on_click_hinted(&self.menu_hint_reg(), cx, move |this, _, _, cx| {
                        this.close_video_menu(cx);
                        this.set_speed(v, cx);
                    })
            })
            .collect();
        // Quality: only for a video streaming here (not a downloaded file, not while casting).
        let streaming = self.casting.is_none() && self.current.as_ref().is_some_and(|v| self.media_path(v) == v.url());
        let picked = self.picked_quality();
        let audio_only = picked.map_or(self.settings.audio_only, |h| h == 0);
        let quality_label = match picked {
            Some(0) => "audio only".to_string(),
            Some(h) => format!("{h}p"),
            None if audio_only => "audio only".to_string(),
            None => self.state.as_ref().and_then(|s| s.height).map(|h| format!("Auto ({h}p)")).unwrap_or_else(|| "Auto".to_string()),
        };
        let quality_choices = [None, Some(2160), Some(1440), Some(1080), Some(720), Some(480), Some(360), Some(240), Some(144), Some(0)];
        let quality_rows: Vec<_> = quality_choices
            .into_iter()
            .enumerate()
            .filter(|_| page == Some(Page::Quality))
            .map(|(i, q)| {
                let label = match q {
                    None => format!("Auto (up to {}p)", self.settings.max_quality),
                    Some(0) => "Audio only".to_string(),
                    Some(h) => format!("{h}p"),
                };
                div()
                    .id(("video-menu-quality-option", i))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .text_sm()
                    .cursor_pointer()
                    .text_color(themed(TEXT))
                    .hover(|d| d.bg(themed(BORDER)))
                    .child(check(q == picked))
                    .child(label)
                    .on_click_hinted(&self.menu_hint_reg(), cx, move |this, _, _, cx| {
                        this.close_video_menu(cx);
                        this.pick_quality(q, cx);
                    })
            })
            .collect();

        let audio_pickable = self.menu_audio.len() > 1;
        let audio_label = self
            .menu_audio
            .iter()
            .find(|(id, _)| self.menu_audio_current.as_deref() == Some(id.as_str()))
            .map_or_else(|| "default".to_string(), |(_, label)| label.clone());
        let audio_rows: Vec<_> = self
            .menu_audio
            .iter()
            .enumerate()
            .filter(|_| page == Some(Page::Audio))
            .map(|(i, (id, label))| {
                let ticked = self.menu_audio_current.as_deref() == Some(id.as_str());
                let (id, label) = (id.clone(), label.clone());
                div()
                    .id(("video-menu-audio-option", i))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .text_sm()
                    .cursor_pointer()
                    .text_color(themed(TEXT))
                    .hover(|d| d.bg(themed(BORDER)))
                    .child(check(ticked))
                    .child(div().min_w_0().truncate().child(label.clone()))
                    .on_click_hinted(&self.menu_hint_reg(), cx, move |this, _, _, cx| {
                        this.close_video_menu(cx);
                        this.pick_audio_track(id.clone(), label.clone(), cx);
                    })
            })
            .collect();
        // Sleep timer: off, end of this video (not while casting: the receiver goes on by
        // itself), or minutes; ticked: the end-of-video choice when set.
        let sleep_label = self.sleep_status().map_or("off".to_string(), |s| s.trim_start_matches("Sleep ").to_string());
        let sleep_choices: [(Option<u64>, &str); 7] =
            [(None, "Off"), (Some(0), "End of this video"), (Some(15), "15 min"), (Some(30), "30 min"), (Some(45), "45 min"), (Some(60), "60 min"), (Some(90), "90 min")];
        let sleep_rows: Vec<_> = sleep_choices
            .into_iter()
            .filter(|(m, _)| *m != Some(0) || self.casting.is_none())
            .filter(|_| page == Some(Page::Sleep))
            .enumerate()
            .map(|(i, (minutes, label))| {
                let ticked = match minutes {
                    None => self.sleep.is_none(),
                    Some(0) => self.sleep == Some(Sleep::EndOfVideo),
                    Some(_) => false,
                };
                div()
                    .id(("video-menu-sleep-option", i))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .text_sm()
                    .cursor_pointer()
                    .text_color(themed(TEXT))
                    .hover(|d| d.bg(themed(BORDER)))
                    .child(check(ticked))
                    .child(label)
                    .on_click_hinted(&self.menu_hint_reg(), cx, move |this, _, _, cx| {
                        this.close_video_menu(cx);
                        let sleep = minutes.map(|m| if m == 0 { Sleep::EndOfVideo } else { Sleep::At(Instant::now() + Duration::from_secs(m * 60)) });
                        this.set_sleep(sleep, cx);
                    })
            })
            .collect();

        // One row per cast target: the player's video or the clicked row and those after it.
        let cast_rest: Vec<Video> = self
            .menu_queue
            .as_ref()
            .map(|q| q.iter().skip_while(|v| v.id != video.id).cloned().collect::<Vec<_>>())
            .filter(|r| !r.is_empty())
            .unwrap_or_else(|| vec![video.clone()]);
        let cast_rows: Vec<_> = if self.cast_available() && !cast_rest.is_empty() {
            let targets = self.cast_targets();
            let many = targets.len() > 1;
            let from_here = cast_rest.len() > 1;
            targets
                .into_keys()
                .enumerate()
                .map(|(i, name)| {
                    let (rest, target) = (cast_rest.clone(), name.clone());
                    let label = if from_here {
                        if many { format!("Cast from here to {name}") } else { "Cast from here".to_string() }
                    } else if self.player_menu {
                        if many { format!("Cast to {name}") } else { "Cast".to_string() }
                    } else if many {
                        format!("Cast this video to {name}")
                    } else {
                        "Cast this video".to_string()
                    };
                    div()
                        .id(("video-menu-cast", i))
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py_2()
                        .text_sm()
                        .cursor_pointer()
                        .text_color(themed(TEXT))
                        .hover(|d| d.bg(themed(BORDER)))
                        .child(icon_cell("cast"))
                        .child(label)
                        .on_click_hinted(&self.menu_hint_reg(), cx, move |this, _, _, cx| {
                            this.close_video_menu(cx);
                            this.cast_list(Some(target.clone()), rest.clone(), cx);
                        })
                })
                .collect()
        } else {
            Vec::new()
        };

        const MENU_W: f32 = 280.;
        const ROW_H: f32 = 36.;
        const TITLE_H: f32 = 32.;
        const SEARCH_H: f32 = 30.;
        const DIVIDER_H: f32 = 9.;
        const PAD: f32 = 8.;
        const EDGE: f32 = 48.;
        let option_rows = match page {
            Some(Page::Quality) => quality_choices.len(),
            Some(Page::Speed) => SPEEDS.len(),
            Some(Page::Audio) => audio_rows.len(),
            Some(Page::Sleep) => sleep_choices.iter().filter(|(m, _)| *m != Some(0) || self.casting.is_none()).count(),
            None => 0,
        };
        let title_h = if self.player_menu { 0. } else { TITLE_H };
        let save_h = if can_save { ROW_H + if show_save { DIVIDER_H + 24. + SEARCH_H + 4. } else { 0. } } else { 0. };
        let gear_rows = 4 + usize::from(streaming) + usize::from(audio_pickable);
        let context_rows = 2;
        let flag = |on: bool| if on { 1. } else { 0. };
        let share_rows = flag(self.settings.share_button) + flag(self.settings.share_time_button);
        let download_actions = if show_download {
            flag(show_video_download) + flag(show_audio_download)
        } else {
            0.
        };
        let per_kind_rows = flag(video_downloaded) + flag(audio_downloaded);
        let selection_rows = if selection_here { 2. } else { 0. };
        let remove_rows = if selection_here { 0. } else { per_kind_rows };
        let delete_rows = if selection_here { 0. } else { per_kind_rows };
        let folder_rows = if selection_here { 0. } else { per_kind_rows };
        let action_rows = 3.
            + flag(self.settings.browser_button)
            + download_actions
            + selection_rows
            + remove_rows
            + delete_rows
            + folder_rows
            + share_rows
            + flag(self.menu_history)
            + flag(self.menu_playlist.is_some());
        let fixed_h = if page.is_some() {
            ROW_H * (1 + option_rows) as f32
        } else if gear {
            ROW_H * gear_rows as f32
        } else {
            let player_h = if self.player_menu { ROW_H * context_rows as f32 + DIVIDER_H } else { 0. };
            let cast_h = cast_rows.len() as f32 * ROW_H;
            let actions_h = ROW_H * action_rows;
            title_h + player_h + cast_h + actions_h + save_h
        };
        let win = window.viewport_size();
        let (content_x, content_y, content_w, content_h) = self.workspace_content_bounds(window);
        let (_, mut win_h) = (f32::from(win.width), f32::from(win.height));
        if let Some(display) = window.display(cx) {
            let top_on_screen = f32::from(window.window_bounds().get_bounds().origin.y);
            win_h = win_h.min(f32::from(display.bounds().size.height) - top_on_screen);
        }
        let content_bottom = (content_y + content_h).min(win_h);
        let avail = (content_bottom - content_y - EDGE - 8.).max(ROW_H * 4.);
        let list_max = (ROW_H * 5.5).min((avail - fixed_h - PAD).max(ROW_H));
        // Anchor the menu using the full main-menu height (including the playlist area and
        // subpage rows) so rows that arrive asynchronously do not move or shake the open menu.
        let anchor_fixed = if gear {
            ROW_H * gear_rows as f32
        } else {
            let player_h = if self.player_menu { ROW_H * context_rows as f32 + DIVIDER_H } else { 0. };
            let cast_h = cast_rows.len() as f32 * ROW_H;
            let actions_h = ROW_H * action_rows;
            title_h + player_h + cast_h + actions_h + save_h
        };
        let anchor_list_max = (ROW_H * 5.5).min((avail - anchor_fixed - PAD).max(ROW_H));
        let anchor_h = (PAD + anchor_fixed + if show_save { anchor_list_max } else { 0. }).min(avail);
        let column_right = if over_player { content_x + content_w } else { content_x + self.column_fraction() * content_w };
        let left = f32::from(pos.x).min(column_right - MENU_W - 8.).max(content_x + 8.);
        let top = f32::from(pos.y).min(content_bottom - anchor_h - EDGE).max(content_y + 8.);
        let (v_copy, v_queue, v_later, v_separate) = (video.clone(), video.clone(), video.clone(), video.clone());
        let (v_new_tab, v_new_tab_queue) = (video.clone(), self.menu_queue.clone());
        let menu_playlist = self.menu_playlist.clone();
        let menu_history = self.menu_history;
        let filter_focused = self.menu_filter_focus.is_focused(window);
        let filter_empty = self.menu_filter.is_empty();
        let playlist_filter = div()
            .id("video-menu-playlist-filter")
            .track_focus(&self.menu_filter_focus)
            .mx_2()
            .mt_1()
            .px_2()
            .h(px(30.))
            .rounded_md()
            .bg(themed(BG))
            .border_1()
            .border_color(if filter_focused { themed(MUTED) } else { themed(BORDER) })
            .flex()
            .items_center()
            .gap_2()
            .text_xs()
            .cursor_text()
            .child(svg().path(icons::path("search")).size(px(12.)).flex_none().text_color(themed(MUTED)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .truncate()
                    .text_color(if filter_empty { themed(MUTED) } else { themed(TEXT) })
                    .map(|d| match (filter_empty, filter_focused) {
                        (_, true) => d.text_color(themed(TEXT)).child(self.caret_text("menu-filter", &self.menu_filter, "Filter playlists")),
                        (true, false) => d.text_color(themed(MUTED)).child("Filter playlists"),
                        _ => d.text_color(themed(TEXT)).child(self.menu_filter.clone()),
                    }),
            )
            .on_click_hinted(&self.menu_hint_reg(), cx, |this, _, window, cx| {
                window.focus(&this.menu_filter_focus);
                cx.notify();
            })
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                match edit_text(&mut this.caret, "menu-filter", &mut this.menu_filter, ev, cx) {
                    Edit::Cancel => {
                        this.menu_filter.clear();
                        window.focus(&this.root_focus);
                        this.close_video_menu(cx);
                    }
                    Edit::Submit | Edit::Changed | Edit::Moved => {}
                    Edit::Ignored => {
                        cx.stop_propagation();
                        return;
                    }
                }
                cx.stop_propagation();
                cx.notify();
            }));

        let body = if let Some(page) = page {
            let title = match page {
                Page::Quality => "Quality",
                Page::Speed => "Playback speed",
                Page::Audio => "Audio track",
                Page::Sleep => "Sleep timer",
            };
            let options = match page {
                Page::Quality => quality_rows,
                Page::Speed => speed_rows,
                Page::Audio => audio_rows,
                Page::Sleep => sleep_rows,
            };
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .id("video-menu-back")
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py_2()
                        .text_sm()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(themed(TEXT))
                        .cursor_pointer()
                        .hover(|d| d.bg(themed(BORDER)))
                        .child(svg().path(icons::path("arrow-left")).size(px(16.)).text_color(themed(MUTED)))
                        .child(title)
                        .on_click_hinted(&self.menu_hint_reg(), cx, |this, _, _, cx| {
                            this.quality_menu = false;
                            this.speed_menu = false;
                            this.audio_menu = false;
                            this.sleep_menu = false;
                            cx.notify();
                        }),
                )
                .children(options)
        } else {
            let mut body = div().flex().flex_col();
            if !self.player_menu {
                body = body.child(
                    div()
                        .px_3()
                        .py_2()
                        .border_b_1()
                        .border_color(themed(BORDER))
                        .text_xs()
                        .text_color(themed(MUTED))
                        .truncate()
                        .child(video.title.clone()),
                );
            }
            if gear {
                body = body
                    .when(streaming, |d| {
                        d.child(
                            row("video-menu-quality", Some("sliders"), "Quality".into())
                                .child(div().text_xs().text_color(themed(MUTED)).child(quality_label))
                                .child(svg().path(icons::path("chevron-right")).size(px(14.)).text_color(themed(MUTED)))
                                .on_click_hinted(&self.menu_hint_reg(), cx, |this, _, _, cx| {
                                    this.quality_menu = true;
                                    this.speed_menu = false;
                                    this.audio_menu = false;
                                    this.sleep_menu = false;
                                    cx.notify();
                                }),
                        )
                    })
                    .child(
                        row("video-menu-speed", Some("gauge"), "Playback speed".into())
                            .child(div().text_xs().text_color(themed(MUTED)).child(format!("{speed}×")))
                            .child(svg().path(icons::path("chevron-right")).size(px(14.)).text_color(themed(MUTED)))
                            .on_click_hinted(&self.menu_hint_reg(), cx, |this, _, _, cx| {
                                this.speed_menu = true;
                                this.quality_menu = false;
                                this.audio_menu = false;
                                this.sleep_menu = false;
                                cx.notify();
                            }),
                    )
                    .when(audio_pickable, |d| {
                        d.child(
                            row("video-menu-audio", Some("volume"), "Audio track".into())
                                .child(div().text_xs().text_color(themed(MUTED)).child(audio_label))
                                .child(svg().path(icons::path("chevron-right")).size(px(14.)).text_color(themed(MUTED)))
                                .on_click_hinted(&self.menu_hint_reg(), cx, |this, _, _, cx| {
                                    this.audio_menu = true;
                                    this.quality_menu = false;
                                    this.speed_menu = false;
                                    this.sleep_menu = false;
                                    cx.notify();
                                }),
                        )
                    })
                    .child(
                        row("video-menu-audio-only", Some("music"), "Audio only".into())
                            .child(
                                div()
                                    .w(px(30.))
                                    .h(px(16.))
                                    .p(px(2.))
                                    .rounded_full()
                                    .flex()
                                    .flex_none()
                                    .when(audio_only, |d| d.justify_end())
                                    .bg(if audio_only { themed(ACCENT) } else { themed(BORDER) })
                                    .child(div().size(px(12.)).rounded_full().bg(themed(ON_ACCENT))),
                            )
                            .on_click_hinted(&self.menu_hint_reg(), cx, |this, _, _, cx| {
                                this.close_video_menu(cx);
                                this.toggle_audio_only(cx);
                            }),
                    )
                    .child(
                        row("video-menu-loop", Some("loop"), "Loop".into()).on_click_hinted(&self.menu_hint_reg(), cx, |this, _, _, cx| {
                            this.close_video_menu(cx);
                            this.player.toggle_loop();
                        }),
                    )
                    .child(
                        row("video-menu-sleep", Some("moon"), "Sleep timer".into())
                            .child(div().text_xs().text_color(themed(MUTED)).child(sleep_label))
                            .child(svg().path(icons::path("chevron-right")).size(px(14.)).text_color(themed(MUTED)))
                            .on_click_hinted(&self.menu_hint_reg(), cx, |this, _, _, cx| {
                                this.sleep_menu = true;
                                this.quality_menu = false;
                                this.speed_menu = false;
                                this.audio_menu = false;
                                cx.notify();
                            }),
                    );
            } else {
                if self.player_menu {
                    body = body
                        .child(
                            row("video-menu-loop", Some("loop"), "Loop".into()).on_click_hinted(&self.menu_hint_reg(), cx, |this, _, _, cx| {
                                this.close_video_menu(cx);
                                this.player.toggle_loop();
                            }),
                        )
                        .child(
                            row("video-menu-stats", Some("stats"), "Stats".into()).on_click_hinted(&self.menu_hint_reg(), cx, |this, _, _, cx| {
                                this.close_video_menu(cx);
                                this.player.toggle_stats();
                            }),
                        )
                        .child(div().my_1().h(px(1.)).bg(themed(BORDER)));
                }
                body = body
                .children(cast_rows)
                .when(in_recs, |d| {
                    d.child(
                        row("video-menu-remove-recommended", Some("close"), "Remove from recommended".into())
                            .on_click_hinted(&self.menu_hint_reg(), cx, move |this, _, _, cx| {
                                this.close_video_menu(cx);
                                this.remove_from_recommended(rec_remove_video.clone(), cx);
                            }),
                    )
                    .when(can_block_rec_channel, |d| {
                        d.child(
                            row("video-menu-block-channel", Some("muted"), "Don't recommend this channel".into())
                                .on_click_hinted(&self.menu_hint_reg(), cx, move |this, _, _, cx| {
                                    this.close_video_menu(cx);
                                    this.block_recommendation_channel(rec_block_video.clone(), cx);
                                }),
                        )
                    })
                    .child(div().my_1().h(px(1.)).bg(themed(BORDER)))
                })
                .child(
                    row("video-menu-new-tab", Some("add"), "Open in new tab".into()).on_click_hinted(&self.menu_hint_reg(), cx, move |this, _, window, cx| {
                        this.close_video_menu(cx);
                        this.open_video_in_new_tab(v_new_tab.clone(), v_new_tab_queue.clone(), window, cx);
                    }),
                )
                .child(
                    row("video-menu-separate", Some("pip"), "Play in separate window".into()).on_click_hinted(&self.menu_hint_reg(), cx, move |this, _, _, cx| {
                        this.close_video_menu(cx);
                        this.play_separate(&v_separate, cx);
                    }),
                )
                .when(self.settings.browser_button, |d| {
                    let v_browser = video.clone();
                    d.child(
                        row("video-menu-browser", Some("browser"), "Open in browser".into()).on_click_hinted(&self.menu_hint_reg(), cx, move |this, _, _, cx| {
                            this.close_video_menu(cx);
                            this.open_video_in_browser(&v_browser, cx);
                        }),
                    )
                })
                .when(show_download, |d| {
                    let mut d = d;
                    if show_video_download {
                        if let Some(status) = video_progress {
                            d = d.child(
                                div()
                                    .id("video-menu-download")
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .px_3()
                                    .py_2()
                                    .text_sm()
                                    .text_color(themed(MUTED))
                                    .child(icon_cell("download"))
                                    .child(status),
                            );
                        } else {
                            let v_download = video.clone();
                            d = d.child(
                                row("video-menu-download", Some("download"), "Download".into()).on_click_hinted(&self.menu_hint_reg(), cx, move |this, _, _, cx| {
                                    this.close_video_menu(cx);
                                    this.download(v_download.clone(), cx);
                                }),
                            );
                        }
                    }
                    if show_audio_download {
                        if let Some(status) = audio_progress {
                            d = d.child(
                                div()
                                    .id("video-menu-download-audio")
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .px_3()
                                    .py_2()
                                    .text_sm()
                                    .text_color(themed(MUTED))
                                    .child(icon_cell("music"))
                                    .child(status),
                            );
                        } else {
                            let v_download_audio = video.clone();
                            d = d.child(
                                row("video-menu-download-audio", Some("music"), "Download audio only".into()).on_click_hinted(&self.menu_hint_reg(), cx, move |this, _, _, cx| {
                                    this.close_video_menu(cx);
                                    this.download_audio(v_download_audio.clone(), cx);
                                }),
                            );
                        }
                    }
                    d
                })
                .when(selection_here, |d| {
                    let count = selection_count;
                    d.child(
                        row("video-menu-remove-downloads", Some("close"), format!("Remove {count} from list")).on_click_hinted(&self.menu_hint_reg(), cx, move |this, _, _, cx| {
                            this.close_video_menu(cx);
                            this.remove_selected_downloads(cx);
                        }),
                    )
                    .child(
                        row("video-menu-delete-downloads", Some("trash"), format!("Delete {count} downloaded files")).on_click_hinted(&self.menu_hint_reg(), cx, move |this, _, _, cx| {
                            this.close_video_menu(cx);
                            this.request_delete_selected_downloads(cx);
                        }),
                    )
                })
                .when(video_downloaded && !selection_here, |d| {
                    let id = video.id.clone();
                    let label = if audio_downloaded { "Remove video from list" } else { "Remove from list" };
                    d.child(
                        row("video-menu-remove-download", Some("close"), label.into()).on_click_hinted(&self.menu_hint_reg(), cx, move |this, _, _, cx| {
                            this.close_video_menu(cx);
                            this.remove_download_from_list(&id, DownloadKind::Video, cx);
                        }),
                    )
                })
                .when(audio_downloaded && !selection_here, |d| {
                    let id = video.id.clone();
                    let label = if video_downloaded { "Remove audio from list" } else { "Remove from list" };
                    d.child(
                        row("video-menu-remove-download-audio", Some("close"), label.into()).on_click_hinted(&self.menu_hint_reg(), cx, move |this, _, _, cx| {
                            this.close_video_menu(cx);
                            this.remove_download_from_list(&id, DownloadKind::Audio, cx);
                        }),
                    )
                })
                .when(video_downloaded && !selection_here, |d| {
                    let id = video.id.clone();
                    let label = if audio_downloaded { "Delete downloaded video" } else { "Delete downloaded file" };
                    d.child(
                        row("video-menu-delete-download", Some("trash"), label.into()).on_click_hinted(&self.menu_hint_reg(), cx, move |this, _, _, cx| {
                            this.close_video_menu(cx);
                            this.request_delete_download(&id, DownloadKind::Video, cx);
                        }),
                    )
                })
                .when(audio_downloaded && !selection_here, |d| {
                    let id = video.id.clone();
                    let label = if video_downloaded { "Delete downloaded audio" } else { "Delete downloaded file" };
                    d.child(
                        row("video-menu-delete-download-audio", Some("trash"), label.into()).on_click_hinted(&self.menu_hint_reg(), cx, move |this, _, _, cx| {
                            this.close_video_menu(cx);
                            this.request_delete_download(&id, DownloadKind::Audio, cx);
                        }),
                    )
                })
                .when(video_downloaded && !selection_here, |d| {
                    let id = video.id.clone();
                    let label = if audio_downloaded { "Open video download folder" } else { "Open download folder" };
                    d.child(
                        row("video-menu-download-folder", Some("folder"), label.into()).on_click_hinted(&self.menu_hint_reg(), cx, move |this, _, _, cx| {
                            this.close_video_menu(cx);
                            this.open_download_folder(&id, DownloadKind::Video, cx);
                        }),
                    )
                })
                .when(audio_downloaded && !selection_here, |d| {
                    let id = video.id.clone();
                    let label = if video_downloaded { "Open audio download folder" } else { "Open download folder" };
                    d.child(
                        row("video-menu-download-folder-audio", Some("folder"), label.into()).on_click_hinted(&self.menu_hint_reg(), cx, move |this, _, _, cx| {
                            this.close_video_menu(cx);
                            this.open_download_folder(&id, DownloadKind::Audio, cx);
                        }),
                    )
                })
                .when(self.settings.share_button, |d| {
                    d.child(
                        row("video-menu-copy", Some("link"), "Copy link".into()).on_click_hinted(&self.menu_hint_reg(), cx, move |this, _, _, cx| {
                            this.close_video_menu(cx);
                            this.copy_video_link(&v_copy, cx);
                        }),
                    )
                })
                .when(self.settings.share_time_button, |d| {
                    let v_time = video.clone();
                    d.child(
                        row("video-menu-time", Some("recent"), "Copy link at current time".into()).on_click_hinted(&self.menu_hint_reg(), cx, move |this, _, _, cx| {
                            this.close_video_menu(cx);
                            this.copy_video_link_at_time(&v_time, cx);
                        }),
                    )
                })
                .child(
                    row("video-menu-queue", Some("queue"), if queued { "Remove from Up next" } else { "Add to Up next" }.into())
                        .on_click_hinted(&self.menu_hint_reg(), cx, move |this, _, _, cx| {
                            this.close_video_menu(cx);
                            if queued {
                                this.dequeue(&v_queue.id, cx);
                            } else {
                                this.enqueue(v_queue.clone(), cx);
                            }
                        }),
                )
                .when_some(menu_history.then(|| video.id.clone()), |d, id| {
                    d.child(
                        row("video-menu-forget", Some("trash"), "Remove from history".into()).on_click_hinted(&self.menu_hint_reg(), cx, move |this, _, _, cx| {
                            this.close_video_menu(cx);
                            this.forget_video(&id, cx);
                        }),
                    )
                })
                .when_some(menu_playlist, |d, g| {
                    let label = if g.id == "LL" { "Unlike (remove from Liked videos)".to_string() } else { format!("Remove from {}", g.title) };
                    let v = video.clone();
                    d.child(
                        row("video-menu-remove-playlist", Some("trash"), label).on_click_hinted(&self.menu_hint_reg(), cx, move |this, _, _, cx| {
                            this.close_video_menu(cx);
                            this.remove_from_playlist(g.clone(), v.clone(), cx);
                        }),
                    )
                })
                .when(can_save, |d| {
                    d.child(
                        row("video-menu-later", Some("watch-later"), "Save to Watch later".into()).on_click_hinted(&self.menu_hint_reg(), cx, move |this, _, _, cx| {
                            this.close_video_menu(cx);
                            this.add_to_watch_later(v_later.clone(), cx);
                        }),
                    )
                })
                .when(show_save, |d| {
                    d.child(div().my_1().h(px(1.)).bg(themed(BORDER)))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_3()
                                .pt_1()
                                .pb_1()
                                .text_xs()
                                .text_color(themed(MUTED))
                                .child(icon_cell("folder"))
                                .child("Save to playlist"),
                        )
                        .child(playlist_filter)
                        .child(div().id("video-menu-playlists").max_h(px(list_max)).overflow_y_scroll().children(list_rows).scrollbar(self.settings.scrollbars))
                        .when(n_lists == 0, |d| {
                            d.child(div().px_3().py_2().text_xs().text_color(themed(MUTED)).child(if loading {
                                "Loading playlists…"
                            } else if no_matches {
                                "No matching playlists"
                            } else {
                                "No playlists"
                            }))
                        })
                });
            }
            body
        };
        // Gear menus open at the video's bottom-right above its controls, as Stream Tube does;
        // right-click menus open at the pointer and snap inside the window.
        let (anchor_pos, anchor_corner) = if self.player_menu {
            if gear {
                let embed = self.embed.as_ref().map(|e| e.borrow().bounds());
                let scale = window.scale_factor();
                embed
                    .filter(|(_, _, w, h)| *w > 0 && *h > 0)
                    .map_or((pos, gpui::Corner::TopLeft), |(x, y, w, h)| {
                        let right = (x as f32 + w as f32) / scale;
                        let bottom = (y as f32 + h as f32) / scale;
                        (gpui::point(px(right - 12.), px(bottom - 64.)), gpui::Corner::BottomRight)
                    })
            } else {
                (pos, gpui::Corner::TopLeft)
            }
        } else {
            (pos, gpui::Corner::TopLeft)
        };
        let cut_hole = over_player;
        let hole_embed = self.embed.clone();
        let hole = cut_hole.then(|| {
            canvas(
                move |b, window, _| {
                    let Some(embed) = &hole_embed else { return };
                    let s = window.scale_factor();
                    let px = |v: gpui::Pixels| (f32::from(v) * s).round() as i32;
                    let x = px(b.origin.x);
                    let y = px(b.origin.y);
                    let w = (px(b.origin.x + b.size.width) - x).max(0) as u32;
                    let h = (px(b.origin.y + b.size.height) - y).max(0) as u32;
                    embed.borrow_mut().set_hole(Some((x, y, w, h)));
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .into_any_element()
        });
        let panel_div = div()
            .id("video-menu")
            .relative()
            .w(px(MENU_W))
            .rounded_md()
            .bg(themed(HOVER))
            .border_1()
            .border_color(themed(BORDER))
            .shadow_lg()
            .occlude()
            .on_hover(cx.listener(|this, hovered: &bool, _, _| {
                this.menu_hovered = *hovered;
                if let (false, Some((_, _, _, at))) = (*hovered, &mut this.video_menu) {
                    *at = Instant::now();
                }
            }))
            .child(
                div()
                    .id("video-menu-body")
                    .max_h(px(avail))
                    .overflow_y_scroll()
                    .py_1()
                    .child(body)
                    .scrollbar(self.settings.scrollbars),
            )
            .when_some(hole, |d, hole| d.child(hole));
        let panel = fade_in("video-menu-fade", self.settings.reduce_motion, panel_div);
        let placed = if self.player_menu {
            gpui::anchored()
                .position(anchor_pos)
                .anchor(anchor_corner)
                .snap_to_window_with_margin(px(8.))
                .child(panel)
                .into_any_element()
        } else {
            div().absolute().left(px(left)).top(px(top)).child(panel).into_any_element()
        };
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .child(
                    div()
                        .id("video-menu-backdrop")
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .occlude()
                        .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                            window.focus(&this.root_focus);
                            this.close_video_menu(cx);
                        }))
                        .on_mouse_down(MouseButton::Right, cx.listener(|this, _, window, cx| {
                            window.focus(&this.root_focus);
                            this.close_video_menu(cx);
                        })),
                )
                .child(placed),
        )
    }

    /// The right-click menu of a subscription: a backdrop that closes it and the menu at the click.
    pub(crate) fn render_channel_menu(&self, window: &Window, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let (g, pos, _) = self.channel_menu.clone()?;
        let confirming = self.confirm_unsub.as_deref() == Some(g.id.as_str());
        // One row per group, ticked when the channel is in it; clicking toggles.
        let mut group_rows = Vec::new();
        for (i, grp) in self.groups.iter().enumerate() {
            let member = grp.channels.iter().any(|c| *c == g.id);
            let (name, ch) = (grp.name.clone(), g.id.clone());
            group_rows.push(
                div()
                    .id(("channel-menu-group", i))
                    .px_3()
                    .py_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_sm()
                    .cursor_pointer()
                    .text_color(themed(TEXT))
                    .hover(|d| d.bg(themed(BORDER)))
                    .child(div().w(px(14.)).flex_none().when(member, |d| d.child(svg().path(icons::path("check")).size(px(14.)).text_color(themed(ACCENT_TEXT)))))
                    .child(div().truncate().child(grp.name.clone()))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_membership(&name, &ch, cx))),
            );
        }
        let no_groups = group_rows.is_empty();
        // Fixed rows: channel name, Unsubscribe, divider, "Add to group". The group list shows at
        // most 5½ rows (the cut-off one says it scrolls), less if the window is short, and the menu
        // is moved up/left to stay inside the window, with a margin: windows can run past the screen.
        const MENU_W: f32 = 220.;
        const FIXED_H: f32 = 28. + 36. + 9. + 24.;
        const ROW_H: f32 = 36.;
        const EDGE: f32 = 48.;
        let win = window.viewport_size();
        let (content_x, content_y, content_w, content_h) = self.workspace_content_bounds(window);
        let (_, mut win_h) = (f32::from(win.width), f32::from(win.height));
        // The window can be taller than the screen (minimum size, display scaling): use the part
        // of it that is visible. The bounds' origin is the window's position on the screen.
        if let Some(display) = window.display(cx) {
            let top_on_screen = f32::from(window.window_bounds().get_bounds().origin.y);
            win_h = win_h.min(f32::from(display.bounds().size.height) - top_on_screen);
        }
        let content_bottom = (content_y + content_h).min(win_h);
        let list_max = (ROW_H * 5.5).min(content_bottom - content_y - FIXED_H - EDGE).max(ROW_H);
        let list_h = (group_rows.len() as f32 * ROW_H).max(ROW_H).min(list_max);
        // Stay inside the left column: the video is a native window drawn over everything on its side.
        let column_right = if self.left_collapsed || self.right_collapsed { content_x + content_w } else { content_x + self.column_fraction() * content_w };
        let left = f32::from(pos.x).min(column_right - MENU_W - 8.).max(content_x + 8.);
        // Too short a window for every row: the menu itself scrolls too.
        let avail = (content_bottom - content_y - EDGE - 8.).max(ROW_H * 4.);
        let top = f32::from(pos.y).min(content_bottom - (FIXED_H + list_h).min(avail) - EDGE).max(content_y + 8.);
        fn close(this: &mut GpuTube, cx: &mut Context<GpuTube>) {
            this.close_channel_menu();
            cx.notify();
        }
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .child(
                    div()
                        .id("channel-menu-backdrop")
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .occlude()
                        .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| close(this, cx)))
                        .on_mouse_down(MouseButton::Right, cx.listener(|this, _, _, cx| close(this, cx))),
                )
                .child(fade_in("channel-menu-fade", self.settings.reduce_motion, div()
                        .absolute()
                        .left(px(left))
                        .top(px(top))
                        .w(px(MENU_W))
                        .max_h(px(avail))
                        .child(
                            div()
                                .id("channel-menu")
                                .w_full()
                                .max_h(px(avail))
                                .overflow_y_scroll()
                                .occlude()
                                .on_hover(cx.listener(|this, hovered: &bool, _, _| {
                                    this.menu_hovered = *hovered;
                                    if let (false, Some((_, _, at))) = (*hovered, &mut this.channel_menu) {
                                        *at = Instant::now();
                                    }
                                }))
                                .py_1()
                                .rounded_md()
                                .bg(themed(HOVER))
                                .border_1()
                                .border_color(themed(BORDER))
                                .shadow_lg()
                                .child(div().px_3().py_1().text_xs().text_color(themed(MUTED)).truncate().child(g.title.clone()))
                                .child(
                                    div()
                                        .id("channel-menu-unsub")
                                        .px_3()
                                        .py_2()
                                        .text_sm()
                                        .cursor_pointer()
                                        .text_color(if confirming { themed(ERROR) } else { themed(TEXT) })
                                        .hover(|d| d.bg(themed(BORDER)))
                                        .child(if confirming { "Click again to unsubscribe" } else { "Unsubscribe" })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.toggle_channel_sub(g.clone(), true, cx);
                                            // The second click did it; the first only asked for confirmation.
                                            if this.confirm_unsub.is_none() {
                                                this.close_channel_menu();
                                            }
                                            cx.notify();
                                        })),
                                )
                                .child(div().my_1().h(px(1.)).bg(themed(BORDER)))
                                .child(div().px_3().pb_1().text_xs().text_color(themed(MUTED)).child("Add to group"))
                                .child(
                                    div()
                                        .id("channel-menu-groups")
                                        .max_h(px(list_max))
                                        .overflow_y_scroll()
                                        .children(group_rows)
                                        .scrollbar(self.settings.scrollbars),
                                )
                                .when(no_groups, |d| d.child(div().px_3().py_1().text_xs().text_color(themed(MUTED)).child("No groups yet: make one with + Group")))
                                .scrollbar(self.settings.scrollbars),
                        ))),
        )
    }
}
