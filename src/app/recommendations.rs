use super::*;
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

#[cfg(test)]
mod tests {
    use super::*;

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
