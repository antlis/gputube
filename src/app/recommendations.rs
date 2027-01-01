use super::*;
use super::browse::Refresh;
use std::sync::atomic::Ordering;

impl GpuTube {
    /// Keep the returned feedback tokens for the recommendation rows currently on screen.
    pub(crate) fn merge_recommendation_feedback(
        &mut self,
        feedback: std::collections::HashMap<String, account::RecommendationFeedback>,
    ) {
        for (id, incoming) in feedback {
            self.rec_feedback.entry(id).or_default().merge(incoming);
        }
    }

    /// Whether the video or its channel is hidden from Recommended.
    pub(crate) fn recommendation_hidden(&self, video: &Video) -> bool {
        self.rec_filters.hides(video)
    }

    fn save_recommendation_filters(&mut self, op: store::RecommendationFilterOp) {
        if self.rec_filters_loading {
            self.rec_filter_ops.push(op);
        } else {
            self.rec_filters.save();
        }
    }

    /// Publish recommendation filters loaded off the UI thread.
    pub(crate) fn finish_rec_filters_load(&mut self, loaded: store::RecommendationFilters, cx: &mut Context<Self>) {
        if !self.rec_filters_loading {
            return;
        }
        let ops = std::mem::take(&mut self.rec_filter_ops);
        self.rec_filters.merge_loaded(loaded, &ops);
        self.rec_filters_loading = false;
        if !ops.is_empty() {
            self.rec_filters.save();
        }
        cx.notify();
    }

    /// Remove one recommended video locally, persist the choice and optionally tell YouTube.
    pub(crate) fn remove_from_recommended(&mut self, video: Video, cx: &mut Context<Self>) {
        let feedback = self.rec_feedback.get(&video.id).and_then(|f| f.not_interested.clone());
        let Some(record) = self.rec_filters.hide_video(&video) else {
            self.notice = Some("Already removed from Recommended.".into());
            cx.notify();
            return;
        };
        self.save_recommendation_filters(store::RecommendationFilterOp::HideVideo(record.clone()));
        self.replace_recommendation_undo(RecommendationUndo {
            message: format!("Removed from Recommended: {}", video.title),
            action: RecommendationUndoAction::Video(record),
            feedback_token: feedback,
            data_generation: self.data_generation.load(Ordering::Relaxed),
            at: Instant::now(),
        }, cx);
        self.notice = None;
        self.notice_seen = None;
        cx.notify();
    }

    /// Block a channel from Recommended across every feed source and optionally tell YouTube.
    pub(crate) fn block_recommendation_channel(&mut self, video: Video, cx: &mut Context<Self>) {
        let feedback = self.rec_feedback.get(&video.id).and_then(|f| f.block_channel.clone());
        let Some(record) = self.rec_filters.block_channel(&video) else {
            self.notice = Some("That channel is already blocked from Recommended.".into());
            cx.notify();
            return;
        };
        self.save_recommendation_filters(store::RecommendationFilterOp::BlockChannel(record.clone()));
        self.replace_recommendation_undo(RecommendationUndo {
            message: format!("Blocked {} from Recommended", record.name),
            action: RecommendationUndoAction::Channel(record),
            feedback_token: feedback,
            data_generation: self.data_generation.load(Ordering::Relaxed),
            at: Instant::now(),
        }, cx);
        self.notice = None;
        self.notice_seen = None;
        cx.notify();
    }

    fn replace_recommendation_undo(&mut self, undo: RecommendationUndo, cx: &mut Context<Self>) {
        if let Some(previous) = self.rec_undo.replace(undo) {
            self.flush_recommendation_feedback(previous, cx);
        }
    }

    /// The undo window elapsed without Undo, so send any deferred YouTube feedback.
    pub(crate) fn expire_recommendation_undo(&mut self, cx: &mut Context<Self>) {
        if let Some(undo) = self.rec_undo.take() {
            self.flush_recommendation_feedback(undo, cx);
        }
    }

    fn flush_recommendation_feedback(&self, undo: RecommendationUndo, cx: &mut Context<Self>) {
        let generation = self.data_generation.load(Ordering::Relaxed);
        if let Some(token) = undo.feedback_for(generation) {
            self.send_recommendation_feedback(token.to_string(), generation, cx);
        }
    }

    /// Undo the latest removal or channel block from its toast.
    pub(crate) fn undo_recommendation_change(&mut self, cx: &mut Context<Self>) {
        let Some(undo) = self.rec_undo.take() else { return };
        match undo.action {
            RecommendationUndoAction::Video(record) => {
                if self.rec_filters.restore_video(&record.id) {
                    self.save_recommendation_filters(store::RecommendationFilterOp::RestoreVideo(record.id));
                }
            }
            RecommendationUndoAction::Channel(record) => {
                if self.rec_filters.unblock_channel(&record) {
                    self.save_recommendation_filters(store::RecommendationFilterOp::UnblockChannel(record));
                }
            }
        }
        cx.notify();
    }

    /// Put one removed video back into Recommended from Settings.
    pub(crate) fn restore_hidden_recommendation(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.rec_filters.restore_video(id) {
            return;
        }
        self.save_recommendation_filters(store::RecommendationFilterOp::RestoreVideo(id.to_string()));
        if matches!(&self.rec_undo, Some(RecommendationUndo { action: RecommendationUndoAction::Video(v), .. }) if v.id == id) {
            self.rec_undo = None;
        }
        cx.notify();
    }

    pub(crate) fn restore_all_hidden_recommendations(&mut self, cx: &mut Context<Self>) {
        if self.rec_filters.clear_hidden_videos() {
            self.save_recommendation_filters(store::RecommendationFilterOp::ClearHiddenVideos);
            if matches!(&self.rec_undo, Some(RecommendationUndo { action: RecommendationUndoAction::Video(_), .. })) {
                self.rec_undo = None;
            }
            cx.notify();
        }
    }

    /// Allow one blocked channel in Recommended again from Settings.
    pub(crate) fn unblock_recommendation_channel(&mut self, channel: &store::BlockedRecommendationChannel, cx: &mut Context<Self>) {
        if !self.rec_filters.unblock_channel(channel) {
            return;
        }
        self.save_recommendation_filters(store::RecommendationFilterOp::UnblockChannel(channel.clone()));
        if matches!(&self.rec_undo, Some(RecommendationUndo { action: RecommendationUndoAction::Channel(c), .. }) if c == channel) {
            self.rec_undo = None;
        }
        cx.notify();
    }

    pub(crate) fn unblock_all_recommendation_channels(&mut self, cx: &mut Context<Self>) {
        if self.rec_filters.clear_blocked_channels() {
            self.save_recommendation_filters(store::RecommendationFilterOp::ClearBlockedChannels);
            if matches!(&self.rec_undo, Some(RecommendationUndo { action: RecommendationUndoAction::Channel(_), .. })) {
                self.rec_undo = None;
            }
            cx.notify();
        }
    }

    /// Apply YouTube's filter chips for Recommended. An answer without chips (a yt-dlp
    /// fallback or a continuation page) keeps the row and the selection already shown.
    pub(crate) fn apply_rec_chips(&mut self, chips: Vec<account::BrowseChip>, hint: Option<usize>) {
        if chips.is_empty() {
            return;
        }
        self.rec_chip = active_chip_index(&chips, hint);
        self.rec_chips = chips;
    }

    /// Whether Recommended is showing the unfiltered feed (no chip or YouTube's "All").
    pub(crate) fn recs_is_unfiltered(&self) -> bool {
        self.rec_chip.and_then(|i| self.rec_chips.get(i)).is_none_or(|c| c.is_all())
    }

    /// Whether a non-"All" filter chip is selected, so the reset cross is shown.
    pub(crate) fn recs_has_active_chip(&self) -> bool {
        self.rec_chip.and_then(|i| self.rec_chips.get(i)).is_some_and(|c| !c.is_all())
    }

    /// Whether Recommended has another page to fetch, from `recs_next` or the TV shelf queue.
    pub(crate) fn recs_has_more(&self) -> bool {
        self.recs_next.is_some() || !self.recs_more.is_empty()
    }

    /// Reset Recommended's chip filter back to YouTube's "All" chip.
    pub(crate) fn reset_rec_chip(&mut self, cx: &mut Context<Self>) {
        if let Some(index) = self.rec_chips.iter().position(|chip| chip.is_all()) {
            if self.rec_chip != Some(index) || matches!(self.recs, Load::Failed(_)) {
                self.select_rec_chip(index, cx);
            }
        } else if !self.recs_is_unfiltered() {
            self.fetch_recs_unfiltered(None, cx);
        }
        self.tab_panel_open = false;
        cx.notify();
    }

    /// Refetch Recommended: the active filter chip, or the unfiltered feed.
    pub(crate) fn refresh_recs(&mut self, cx: &mut Context<Self>) {
        if self.settings.recommendations && !self.settings.custom_recs && self.cfg.has_auth()
            && let Some(index) = self.rec_chip
            && let Some(chip) = self.rec_chips.get(index).cloned()
        {
            if chip.is_all() {
                self.fetch_recs_unfiltered(Some(index), cx);
                return;
            }
            if let Some(shelf) = chip.shelf {
                self.show_rec_shelf(shelf, Some(index), cx);
                return;
            }
            if chip.params.is_some() || chip.token.is_some() {
                self.fetch_recs_chip(chip, Some(index), false, cx);
                return;
            }
        }
        self.load_recs(cx);
    }

    /// Select a Recommended filter chip: old rows are cleared, the chip's feed and continuation
    /// are fetched, and any slower answer for a previous chip is ignored.
    pub(crate) fn select_rec_chip(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(chip) = self.rec_chips.get(index).cloned() else { return };
        if self.rec_chip == Some(index) && !matches!(self.recs, Load::Failed(_)) {
            return;
        }
        if !chip.is_all() && chip.params.is_none() && chip.token.is_none() && chip.shelf.is_none() {
            return;
        }
        self.rec_chip = Some(index);
        if chip.is_all() {
            self.fetch_recs_unfiltered(Some(index), cx);
        } else if let Some(shelf) = chip.shelf {
            self.show_rec_shelf(shelf, Some(index), cx);
        } else {
            self.fetch_recs_chip(chip, Some(index), true, cx);
        }
    }

    /// TV home shelves are server sections (not chipCloud chips): show the shelf's loaded
    /// videos and continue it with its own token.
    fn show_rec_shelf(&mut self, shelf: account::BrowseShelf, hint: Option<usize>, cx: &mut Context<Self>) {
        self.rec_chip = hint;
        self.recs_next = shelf.next;
        self.recs_more.clear();
        self.recs_more_requested = false;
        self.rec_feedback.clear();
        self.recs = Load::Ready(shelf.videos);
        cx.notify();
    }

    fn fetch_recs_unfiltered(&mut self, hint: Option<usize>, cx: &mut Context<Self>) {
        self.recs_next = None;
        self.recs_more.clear();
        self.recs_more_requested = false;
        self.rec_feedback.clear();
        self.recs = Load::Idle;
        self.fetch_done(
            cx,
            "recs",
            |s| &mut s.recs,
            Some("recs".into()),
            Refresh::Replace,
            move |cfg, on| yt::recommendations_first(cfg, 60, on),
            move |this, page| {
                this.recs_next = page.next;
                this.recs_more = page.more;
                this.rec_feedback = page.feedback;
                this.apply_rec_chips(page.chips, hint);
            },
        );
    }

    fn fetch_recs_chip(&mut self, chip: account::BrowseChip, hint: Option<usize>, clear: bool, cx: &mut Context<Self>) {
        self.recs_next = None;
        self.recs_more.clear();
        self.recs_more_requested = false;
        self.rec_feedback.clear();
        if clear {
            self.recs = Load::Idle;
        }
        let params = chip.params;
        let token = chip.token;
        self.fetch_done(
            cx,
            "recs",
            |s| &mut s.recs,
            None,
            Refresh::Replace,
            move |cfg, on| yt::recommendations_chip(cfg, params.as_deref(), token.as_deref(), 60, on),
            move |this, page| {
                this.recs_next = page.next;
                this.recs_more = page.more;
                this.merge_recommendation_feedback(page.feedback);
                this.apply_rec_chips(page.chips, hint);
            },
        );
    }

    fn send_recommendation_feedback(&self, token: String, generation: u64, cx: &mut Context<Self>) {
        if !self.cfg.has_auth() {
            return;
        }
        let cfg = self.cfg.clone();
        let data_generation = self.data_generation.clone();
        if data_generation.load(Ordering::Relaxed) != generation {
            return;
        }
        cx.background_executor().spawn(async move {
            let _ = blocking::unblock(move || {
                if data_generation.load(Ordering::Relaxed) == generation {
                    let _ = yt::recommendation_feedback(&cfg, &token);
                }
            }).await;
        }).detach();
    }
}

/// Which chip is active in a server chip list: YouTube's selected chip, else the chip we asked
/// for, else "All", else the first.
fn active_chip_index(chips: &[account::BrowseChip], hint: Option<usize>) -> Option<usize> {
    if chips.is_empty() {
        return None;
    }
    chips.iter().position(|c| c.selected)
        .or_else(|| hint.filter(|i| *i < chips.len()))
        .or_else(|| chips.iter().position(|c| c.is_all()))
        .or(Some(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_chip_prefers_the_server_selection_then_the_requested_chip() {
        let chip = |label: &str, selected: bool| account::BrowseChip { label: label.into(), selected, ..Default::default() };
        let chips = [chip("All", false), chip("Music", true), chip("Gaming", false)];
        assert_eq!(active_chip_index(&chips, Some(2)), Some(1));
        let none_selected = [chip("All", false), chip("Music", false)];
        assert_eq!(active_chip_index(&none_selected, Some(1)), Some(1));
        assert_eq!(active_chip_index(&none_selected, None), Some(0));
        let no_all = [chip("Music", false), chip("Gaming", false)];
        assert_eq!(active_chip_index(&no_all, None), Some(0));
        assert_eq!(active_chip_index(&[], None), None);
    }

    #[test]
    fn recommendation_feedback_is_cancelled_by_account_generation_change() {
        let undo = RecommendationUndo {
            message: String::new(),
            action: RecommendationUndoAction::Video(store::HiddenRecommendation {
                id: "vid".into(),
                title: "Video".into(),
                channel: None,
            }),
            feedback_token: Some("token".into()),
            data_generation: 7,
            at: Instant::now(),
        };
        assert_eq!(undo.feedback_for(7), Some("token"));
        assert_eq!(undo.feedback_for(8), None);
    }
}
