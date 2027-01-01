use super::*;

impl GpuTube {
    /// Open the right-click menu of a video at `pos`. Playlists (for the list at the bottom) are
    /// fetched when you're logged in and they aren't loaded yet. `player` is the playing video's
    /// menu (gear button or right-click over the player), which has the player rows instead.
    pub(crate) fn open_video_menu(
        &mut self,
        video: Video,
        queue: Option<Arc<[Video]>>,
        pos: gpui::Point<Pixels>,
        player: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.video_menu.is_none()
            && self.picker.is_none()
            && self.queue_prompt.is_none()
            && self.channel_menu.is_none()
            && self.playlist_menu.is_none()
        {
            self.focus_return = self.kb_focus;
        }
        self.channel_menu = None;
        self.playlist_menu = None;
        self.confirm_unsub = None;
        self.confirm_delete_playlist = None;
        self.kb_focus = None;
        self.menu_queue = queue;
        self.menu_history = false;
        self.menu_playlist = None;
        // A menu opened from the list stays inside the menu column; over the player it may cover the video.
        let (content_x, _, content_w, _) = self.workspace_content_bounds(window);
        let (menu_left, menu_right) = self.menu_column_span(content_x, content_w);
        let left_only = !self.menu_collapsed
            && !self.player_collapsed
            && !self.picker_side
            && f32::from(pos.x) >= menu_left
            && f32::from(pos.x) <= menu_right;
        self.video_menu = Some((video, pos, !left_only, Instant::now()));
        self.player_menu = player;
        self.menu_in_recs = false;
        self.gear_menu = false;
        self.quality_menu = false;
        self.speed_menu = false;
        self.audio_menu = false;
        self.sleep_menu = false;
        self.menu_audio.clear();
        self.menu_audio_current = None;
        self.menu_filter.clear();
        self.menu_hovered = false;
        // Your editable playlists, and which hold this video, as YouTube's Save menu has them.
        self.menu_lists = None;
        if !player && self.local_data() {
            let id = self.video_menu.as_ref().map(|m| m.0.id.clone()).unwrap_or_default();
            let lists = &self.local_playlists;
            let options = lists
                .playlists
                .iter()
                .filter(|p| p.id != "WL")
                .map(|p| account::SaveOption {
                    id: p.id.clone(),
                    title: p.title.clone(),
                    contains: p.videos.iter().any(|v| v.id == id),
                })
                .collect();
            self.menu_lists = Some((id, Some(options)));
        } else if !player && self.cfg.has_auth() {
            let id = self.video_menu.as_ref().map(|m| m.0.id.clone()).unwrap_or_default();
            self.menu_lists = Some((id.clone(), None));
            let vid = id.clone();
            self.with_account(cx, move |a| a.save_options(&vid), move |this, res, cx| {
                if let Some((cur, slot)) = &mut this.menu_lists {
                    if *cur == id {
                        *slot = Some(res.unwrap_or_default());
                        cx.notify();
                    }
                }
            });
        }
        self.sync_embed();
        cx.notify();
    }

    /// Open the right-click video menu for a list row, retaining its History/playlist context.
    pub(crate) fn open_row_video_menu(
        &mut self,
        video: Video,
        queue: Arc<[Video]>,
        pos: gpui::Point<Pixels>,
        in_history: bool,
        in_recs: bool,
        playlist: Option<Group>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.open_video_menu(video, Some(queue), pos, false, window, cx);
        self.menu_history = in_history;
        self.menu_in_recs = in_recs;
        self.menu_playlist = playlist;
        cx.notify();
    }

    /// Convert a position from the embedded player to the app window.
    fn embed_position(&self, at: (f64, f64), window: &Window) -> Option<gpui::Point<Pixels>> {
        let embed = self.embed.clone()?;
        let s = window.scale_factor() as f64;
        let (ox, oy) = embed.borrow().window_point(at);
        Some(gpui::point(px((ox / s) as f32), px((oy / s) as f32)))
    }

    /// Right click on the playing video (mpv's window, so the position comes from mpv, in its
    /// pixels): the context menu. The player's window hides while it is open.
    pub(crate) fn open_player_menu(&mut self, at: (f64, f64), window: &Window, cx: &mut Context<Self>) {
        let Some(pos) = self.embed_position(at, window).filter(|_| self.current.is_some()) else { return };
        self.open_player_context_menu_at(pos, window, cx);
    }

    /// Right click over the player's GPUI surface (thumbnail/loading/idle) opens the same context
    /// menu as right-clicking the embedded video, so its actions work before playback starts.
    pub(crate) fn open_player_context_menu_at(&mut self, pos: gpui::Point<Pixels>, window: &Window, cx: &mut Context<Self>) {
        let Some(video) = self.current.clone() else { return };
        self.open_video_menu(video, None, pos, true, window, cx);
        if let Some(m) = &mut self.video_menu {
            m.2 = true;
        }
        self.sync_embed();
        cx.notify();
    }

    /// Open the gear settings panel at a position in the embedded player.
    pub(crate) fn open_gear_menu(&mut self, at: (f64, f64), window: &Window, cx: &mut Context<Self>) {
        let Some(pos) = self.embed_position(at, window).filter(|_| self.current.is_some()) else { return };
        self.open_player_menu_at(pos, window, cx);
    }

    /// Open the gear settings panel at a position in the app's window.
    pub(crate) fn open_player_menu_at(&mut self, pos: gpui::Point<Pixels>, window: &Window, cx: &mut Context<Self>) {
        let Some(video) = self.current.clone() else { return };
        self.open_video_menu(video.clone(), None, pos, true, window, cx);
        self.gear_menu = true;
        if let Some(m) = &mut self.video_menu {
            m.2 = true;
        }
        (self.menu_audio, self.menu_audio_current) = crate::backend::stream::audio_tracks_for(&video.id);
        self.sync_embed();
        cx.notify();
    }

    /// Open the channel list's right-click menu and remember the Tab ring to restore.
    pub(crate) fn open_channel_menu(&mut self, group: Group, pos: gpui::Point<Pixels>) {
        if self.channel_menu.is_none()
            && self.playlist_menu.is_none()
            && self.video_menu.is_none()
            && self.picker.is_none()
            && self.queue_prompt.is_none()
        {
            self.focus_return = self.kb_focus;
        }
        self.confirm_unsub = None;
        self.confirm_delete_playlist = None;
        self.playlist_menu = None;
        self.video_menu = None;
        self.kb_focus = None;
        self.channel_menu = Some((group, pos, Instant::now()));
        self.menu_hovered = false;
    }

    /// Close the channel menu and return the Tab focus ring to the row that opened it.
    pub(crate) fn close_channel_menu(&mut self) {
        if self.channel_menu.take().is_some() || self.confirm_unsub.take().is_some() {
            self.kb_focus = self.focus_return.take();
        }
    }

    /// Open the playlist list's right-click menu and remember the Tab ring to restore.
    pub(crate) fn open_playlist_menu(&mut self, group: Group, pos: gpui::Point<Pixels>) {
        if self.playlist_menu.is_none()
            && self.channel_menu.is_none()
            && self.video_menu.is_none()
            && self.picker.is_none()
            && self.queue_prompt.is_none()
        {
            self.focus_return = self.kb_focus;
        }
        self.confirm_delete_playlist = None;
        self.confirm_unsub = None;
        self.channel_menu = None;
        self.video_menu = None;
        self.kb_focus = None;
        self.playlist_menu = Some((group, pos, Instant::now()));
        self.playlist_menu_editable = self.tab == Tab::Playlists;
        self.menu_hovered = false;
    }

    /// Close the playlist menu and return the Tab focus ring to the row that opened it.
    pub(crate) fn close_playlist_menu(&mut self) {
        if self.playlist_menu.take().is_some() {
            self.kb_focus = self.focus_return.take();
        }
    }

    pub(crate) fn close_video_menu(&mut self, cx: &mut Context<Self>) {
        let over_player = self.video_menu.as_ref().is_some_and(|m| m.2);
        self.video_menu = None;
        self.kb_focus = self.focus_return.take();
        self.player_menu = false;
        self.gear_menu = false;
        self.quality_menu = false;
        self.speed_menu = false;
        self.audio_menu = false;
        self.sleep_menu = false;
        self.sync_embed();
        if over_player {
            self.player.show_controls();
        }
        cx.notify();
    }
}
