use super::*;

impl GpuTube {
    /// Description tab is on and there is a video to show it for.
    pub(crate) fn description_on(&self) -> bool {
        self.settings.description && self.current.is_some()
    }

    /// A link clicked in the description or a comment: a YouTube link (and an @handle) opens in
    /// the app, any other in the browser; a time seeks there; a #tag is searched for.
    pub(crate) fn open_text_link(&mut self, link: links::Link, cx: &mut Context<Self>) {
        match link {
            links::Link::Url(url) => match yt::parse_link(&url) {
                Some(link) => self.open_link(link, cx),
                None => self.open_url(&url, cx),
            },
            links::Link::Time(secs) => self.seek_link(secs, cx),
            links::Link::Tag(tag) => {
                self.query = tag;
                self.left_collapsed = false;
                self.run_search(cx);
            }
            links::Link::Handle(handle) => self.open_link(yt::YtLink::Channel { url: format!("https://www.youtube.com/{handle}") }, cx),
        }
        cx.notify();
    }

    /// A timestamp clicked in the description or a comment: play from there (starting the
    /// video first when it isn't loaded).
    pub(crate) fn seek_link(&mut self, secs: f64, cx: &mut Context<Self>) {
        let Some(video) = self.current.clone() else { return };
        let loaded = self.state.as_ref().filter(|s| s.path == self.media_path(&video));
        if self.casting.is_some() {
            self.seek_to(secs, cx);
        } else if let Some(paused) = loaded.map(|s| s.paused) {
            self.seek_to(secs, cx);
            if paused {
                self.player.toggle_pause();
            }
        } else {
            self.link_start = Some(secs);
            self.play(video, None, cx);
        }
    }

    /// Transcript is on and there is a video to show it for.
    pub(crate) fn transcript_on(&self) -> bool {
        self.settings.transcript && self.current.is_some()
    }

    /// The loaded transcript's lines that match the picker filter.
    pub(crate) fn transcript_lines(&self) -> Arc<[(f64, String)]> {
        let q = self.picker_filter.trim().to_lowercase();
        self.transcript
            .items()
            .iter()
            .filter(|(_, t)| q.is_empty() || t.to_lowercase().contains(&q))
            .cloned()
            .collect()
    }

    /// Comments tab is on and there is a video to show them for.
    pub(crate) fn comments_on(&self) -> bool {
        self.settings.comments && self.current.is_some()
    }

    /// Clear the comment list and every thread/sort/reply state (new video, retry, logout).
    pub(crate) fn clear_comments_state(&mut self) {
        self.comments = Load::Idle;
        self.comments_next = None;
        self.comments_total = None;
        self.comments_sorts.clear();
        self.comments_sort = None;
        self.comments_more_loading = false;
        self.comments_more_error = None;
        self.comments_text_open.clear();
        self.comments_replies_open.clear();
        self.comments_replies_loading.clear();
        self.comments_replies_error.clear();
        self.comments_reply_trees.clear();
        self.comments_reacting.clear();
        self.comments_create_params = None;
        self.comments_draft.clear();
        self.comments_sending = false;
        self.comments_reply = None;
        self.comments_request = self.comments_request.wrapping_add(1);
    }

    /// Fetch the first page of comments for the current video (or the selected sort).
    pub(crate) fn fetch_comments(&mut self, cx: &mut Context<Self>) {
        self.fetch_comments_page(None, cx);
    }

    fn fetch_comments_page(&mut self, continuation: Option<String>, cx: &mut Context<Self>) {
        let Some(video_id) = self.current.as_ref().map(|v| v.id.clone()) else {
            self.comments = Load::Ready(Vec::new());
            return;
        };
        self.comments_request = self.comments_request.wrapping_add(1);
        let request = self.comments_request;
        self.comments = Load::Loading(Vec::new());
        self.comments_next = None;
        self.comments_more_loading = false;
        self.comments_more_error = None;
        self.comments_text_open.clear();
        self.comments_replies_open.clear();
        self.comments_replies_loading.clear();
        self.comments_replies_error.clear();
        self.comments_reply_trees.clear();
        self.comments_reacting.clear();
        self.comments_reply = None;
        self.comments_sending = false;
        if continuation.is_none() {
            self.comments_total = None;
            self.comments_sorts.clear();
            self.comments_sort = None;
        }
        let cfg = self.cfg.clone();
        let video = video_id.clone();
        cx.spawn(async move |this, cx| {
            let result = blocking::unblock(move || yt::comments(&cfg, &video, continuation.as_deref(), COMMENTS_PAGE)).await;
            this.update(cx, |this, cx| {
                if this.comments_for.as_deref() != Some(video_id.as_str()) || this.comments_request != request {
                    return;
                }
                match result {
                    Ok(page) => {
                        this.comments = Load::Ready(page.comments);
                        this.comments_next = page.next;
                        if page.create_params.is_some() {
                            this.comments_create_params = page.create_params;
                        }
                        if let Some(total) = page.total {
                            this.comments_total = Some(total);
                        }
                        if !page.sorts.is_empty() {
                            if let Some(label) = page.sorts.iter().find(|s| s.selected).map(|s| s.label.clone()) {
                                this.comments_sort = Some(label);
                            }
                            this.comments_sorts = page.sorts;
                        }
                        this.comments_more_loading = false;
                        this.comments_more_error = None;
                    }
                    Err(e) => this.comments = Load::Failed(e),
                }
                this.prefetch_comment_avatars(cx);
                cx.notify();
            }).ok();
        }).detach();
    }

    /// Append the next top-level comments page using YouTube's continuation token.
    pub(crate) fn load_more_comments(&mut self, cx: &mut Context<Self>) {
        if self.comments_more_loading {
            return;
        }
        let Some(token) = self.comments_next.clone() else { return };
        let Some(video_id) = self.current.as_ref().map(|v| v.id.clone()) else { return };
        let request = self.comments_request;
        let cfg = self.cfg.clone();
        let video = video_id.clone();
        self.comments_more_loading = true;
        self.comments_more_error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = blocking::unblock(move || yt::comments(&cfg, &video, Some(&token), COMMENTS_PAGE)).await;
            this.update(cx, |this, cx| {
                if this.comments_for.as_deref() != Some(video_id.as_str()) || this.comments_request != request {
                    return;
                }
                this.comments_more_loading = false;
                match result {
                    Ok(page) => {
                        if let Some(items) = this.comments.items_mut() {
                            append_unique_comments(items, page.comments);
                        }
                        this.comments_next = page.next;
                        if let Some(total) = page.total {
                            this.comments_total = Some(total);
                        }
                        this.comments_more_error = None;
                    }
                    Err(e) => this.comments_more_error = Some(e),
                }
                this.prefetch_comment_avatars(cx);
                cx.notify();
            }).ok();
        }).detach();
    }

    /// Expand or collapse a long comment's clamped text.
    pub(crate) fn toggle_comment_text(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.comments_text_open.remove(id) {
            self.comments_text_open.insert(id.to_string());
        }
        cx.notify();
    }

    /// Switch the top-level comment order; YouTube gives a sort-specific continuation token.
    pub(crate) fn select_comment_sort(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(sort) = self.comments_sorts.get(index).cloned() else { return };
        if self.comments_sort.as_deref() == Some(sort.label.as_str()) {
            return;
        }
        for (i, s) in self.comments_sorts.iter_mut().enumerate() {
            s.selected = i == index;
        }
        self.comments_sort = Some(sort.label.clone());
        self.fetch_comments_page(Some(sort.token), cx);
    }

    fn current_comment_sort_token(&self) -> Option<String> {
        let label = self.comments_sort.as_ref()?;
        self.comments_sorts.iter().find(|s| &s.label == label).map(|s| s.token.clone())
    }

    /// Type into the top-level comment box or the reply box.
    pub(crate) fn comment_input_key(&mut self, reply: bool, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let edit = if reply {
            let Some(draft) = self.comments_reply.as_mut() else {
                cx.stop_propagation();
                return;
            };
            if draft.sending {
                cx.stop_propagation();
                return;
            }
            edit_text(&mut self.caret, "comment-reply", &mut draft.text, ev, cx)
        } else {
            if self.comments_sending {
                cx.stop_propagation();
                return;
            }
            edit_text(&mut self.caret, "comment", &mut self.comments_draft, ev, cx)
        };
        match edit {
            Edit::Submit => self.submit_comment(reply, cx),
            Edit::Cancel => self.cancel_comment_composer(reply, window, cx),
            Edit::Changed | Edit::Moved => cx.notify(),
            Edit::Ignored => {
                cx.stop_propagation();
                return;
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Open the inline reply box for a comment; clicking Reply on the same comment keeps the draft.
    pub(crate) fn compose_comment_reply(&mut self, id: &str, author: &str, params: &str, reply_uses_create_comment: bool, window: &mut Window, cx: &mut Context<Self>) {
        if params.trim().is_empty() {
            return;
        }
        if let Some(draft) = self.comments_reply.as_ref() {
            if draft.parent == id {
                window.focus(&self.comments_reply_focus);
                cx.notify();
                return;
            }
            // An in-flight reply owns the draft until it completes; don't replace its target.
            if draft.sending { return; }
        }
        self.comments_reply = Some(CommentReplyDraft {
            parent: id.to_string(),
            author: author.to_string(),
            params: params.to_string(),
            reply_uses_create_comment,
            text: String::new(),
            sending: false,
        });
        self.caret = Caret { id: "comment-reply", pos: 0, anchor: 0 };
        window.focus(&self.comments_reply_focus);
        cx.notify();
    }

    pub(crate) fn cancel_comment_composer(&mut self, reply: bool, window: &mut Window, cx: &mut Context<Self>) {
        if reply {
            if self.comments_reply.as_ref().is_some_and(|draft| draft.sending) {
                return;
            }
            self.comments_reply = None;
        } else {
            if self.comments_sending {
                return;
            }
            self.comments_draft.clear();
        }
        self.caret = Caret::default();
        window.focus(&self.root_focus);
        cx.notify();
    }

    /// Submit the top-level comment box or the reply currently open.
    pub(crate) fn submit_comment(&mut self, reply: bool, cx: &mut Context<Self>) {
        let Some(video_id) = self.current.as_ref().map(|v| v.id.clone()) else { return };
        let (params, text, parent, reply_uses_create_comment) = if reply {
            let Some(draft) = self.comments_reply.as_mut() else { return };
            if draft.sending {
                return;
            }
            let text = draft.text.trim().to_string();
            if text.is_empty() {
                self.notice = Some("Enter a comment first".into());
                cx.notify();
                return;
            }
            draft.sending = true;
            (draft.params.clone(), text, Some(draft.parent.clone()), draft.reply_uses_create_comment)
        } else {
            if self.comments_sending {
                return;
            }
            let Some(params) = self.comments_create_params.clone() else { return };
            let text = self.comments_draft.trim().to_string();
            if text.is_empty() {
                self.notice = Some("Enter a comment first".into());
                cx.notify();
                return;
            }
            self.comments_sending = true;
            (params, text, None, false)
        };
        let request = self.comments_request;
        let cfg = self.cfg.clone();
        let is_reply = parent.is_some();
        let reply_parent = parent.clone().unwrap_or_default();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = blocking::unblock(move || yt::create_comment(&cfg, &params, is_reply, reply_uses_create_comment, &text)).await;
            this.update(cx, |this, cx| {
                if this.comments_for.as_deref() != Some(video_id.as_str()) || this.comments_request != request {
                    return;
                }
                if reply {
                    let Some(draft) = this.comments_reply.as_mut().filter(|draft| draft.parent == reply_parent) else {
                        return;
                    };
                    draft.sending = false;
                } else {
                    this.comments_sending = false;
                }
                match result {
                    Ok(()) => {
                        if reply {
                            this.comments_reply = None;
                        } else {
                            this.comments_draft.clear();
                        }
                        this.notice = Some(if parent.is_some() { "Reply posted".into() } else { "Comment posted".into() });
                        let token = this.current_comment_sort_token();
                        this.fetch_comments_page(token, cx);
                    }
                    Err(e) => {
                        this.notice = Some(e);
                        this.sync_embed();
                    }
                }
                cx.notify();
            }).ok();
        }).detach();
    }

    /// Like or dislike a comment (or remove the reaction), updating optimistically.
    pub(crate) fn toggle_comment_reaction(&mut self, id: &str, reaction: CommentReaction, cx: &mut Context<Self>) {
        if self.comments_reacting.contains(id) {
            return;
        }
        let Some(video_id) = self.current.as_ref().map(|v| v.id.clone()) else { return };
        let Some(comment) = find_comment(self.comments.items(), id).cloned() else { return };
        let (actions, new_liked, new_disliked) = match (reaction, comment.liked, comment.disliked) {
            (CommentReaction::Like, true, _) => (comment.actions.unlike.clone(), false, comment.disliked),
            (CommentReaction::Like, false, _) => (comment.actions.like.clone(), true, false),
            (CommentReaction::Dislike, _, true) => (comment.actions.undislike.clone(), comment.liked, false),
            (CommentReaction::Dislike, _, false) => (comment.actions.dislike.clone(), false, true),
        };
        if actions.is_empty() {
            return;
        }
        let new_likes = if new_liked {
            comment.actions.likes_if_liked.or_else(|| comment.likes.map(|n| n + (!comment.liked) as u64))
        } else {
            comment.actions.likes_if_unliked.or_else(|| comment.likes.map(|n| n.saturating_sub(comment.liked as u64)))
        };
        let (liked_before, disliked_before, likes_before) = (comment.liked, comment.disliked, comment.likes);
        if let Some(items) = self.comments.items_mut() {
            if let Some(comment) = find_comment_mut(items, id) {
                comment.liked = new_liked;
                comment.disliked = new_disliked;
                if let Some(likes) = new_likes {
                    comment.likes = Some(likes);
                }
            }
        }
        let request = self.comments_request;
        let cfg = self.cfg.clone();
        let id = id.to_string();
        self.comments_reacting.insert(id.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = blocking::unblock(move || yt::react_to_comment(&cfg, &actions)).await;
            this.update(cx, |this, cx| {
                if this.comments_for.as_deref() != Some(video_id.as_str()) || this.comments_request != request {
                    return;
                }
                this.comments_reacting.remove(&id);
                if let Err(e) = result {
                    if let Some(items) = this.comments.items_mut() {
                        if let Some(comment) = find_comment_mut(items, &id) {
                            comment.liked = liked_before;
                            comment.disliked = disliked_before;
                            comment.likes = likes_before;
                        }
                    }
                    this.notice = Some(e);
                    this.sync_embed();
                }
                cx.notify();
            }).ok();
        }).detach();
    }

    /// Show or hide a thread's replies; the first expansion loads YouTube's first reply page.
    pub(crate) fn toggle_comment_replies(&mut self, comment_id: &str, cx: &mut Context<Self>) {
        if self.comments_replies_open.contains(comment_id) {
            self.comments_replies_open.remove(comment_id);
            cx.notify();
            return;
        }
        self.comments_replies_open.insert(comment_id.to_string());
        let needs_load = self.comments.items().iter()
            .find(|c| c.id == comment_id)
            .is_some_and(|c| c.replies.is_empty() && c.reply_token.is_some());
        if needs_load {
            self.load_comment_replies(comment_id, cx);
        }
        cx.notify();
    }

    /// Continue loading replies for an already-expanded thread.
    pub(crate) fn load_more_comment_replies(&mut self, comment_id: &str, cx: &mut Context<Self>) {
        self.load_comment_replies(comment_id, cx);
    }

    fn load_comment_replies(&mut self, comment_id: &str, cx: &mut Context<Self>) {
        if self.comments_replies_loading.contains(comment_id) {
            return;
        }
        let Some(token) = self.comments.items().iter().find(|c| c.id == comment_id).and_then(|c| c.reply_token.clone()) else { return };
        let Some(video_id) = self.current.as_ref().map(|v| v.id.clone()) else { return };
        let request = self.comments_request;
        let cfg = self.cfg.clone();
        let id = comment_id.to_string();
        self.comments_replies_error.remove(comment_id);
        self.comments_replies_loading.insert(comment_id.to_string());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = blocking::unblock(move || yt::comment_replies(&cfg, &token)).await;
            this.update(cx, |this, cx| {
                if this.comments_for.as_deref() != Some(video_id.as_str()) || this.comments_request != request {
                    return;
                }
                this.comments_replies_loading.remove(&id);
                match result {
                    Ok(page) => {
                        if let Some(items) = this.comments.items_mut() {
                            if let Some(comment) = items.iter_mut().find(|c| c.id == id) {
                                merge_comment_replies(comment, page);
                            }
                        }
                        this.comments_replies_error.remove(&id);
                    }
                    Err(e) => {
                        this.comments_replies_error.insert(id, e);
                    }
                }
                this.prefetch_comment_avatars(cx);
                cx.notify();
            }).ok();
        }).detach();
    }

    /// The playing video's chapters (empty when off in Settings or the video has none).
    pub(crate) fn chapter_list(&self) -> Arc<[(f64, String)]> {
        match &self.state {
            Some(s) if self.settings.chapters && self.casting.is_none() => s.chapters.clone().into(),
            _ => Arc::from(Vec::new()),
        }
    }
}

fn append_unique_comments(target: &mut Vec<Comment>, more: Vec<Comment>) {
    let mut seen: HashSet<String> = target.iter().map(|c| c.id.clone()).filter(|id| !id.is_empty()).collect();
    for c in more {
        if c.id.is_empty() || seen.insert(c.id.clone()) {
            target.push(c);
        }
    }
}

fn merge_comment_replies(comment: &mut Comment, page: yt::CommentRepliesPage) {
    let mut seen: HashSet<String> = comment.replies.iter().map(|r| r.id.clone()).filter(|id| !id.is_empty()).collect();
    for reply in page.replies {
        if reply.id.is_empty() || seen.insert(reply.id.clone()) {
            comment.replies.push(reply);
        }
    }
    comment.reply_token = page.next;
    if comment.reply_count.is_none() && comment.reply_token.is_none() {
        comment.reply_count = Some(comment.replies.len() as u64);
    }
}

fn find_comment<'a>(comments: &'a [Comment], id: &str) -> Option<&'a Comment> {
    for comment in comments {
        if comment.id == id {
            return Some(comment);
        }
        if let Some(found) = find_comment(&comment.replies, id) {
            return Some(found);
        }
    }
    None
}

fn find_comment_mut<'a>(comments: &'a mut [Comment], id: &str) -> Option<&'a mut Comment> {
    for comment in comments {
        if comment.id == id {
            return Some(comment);
        }
        if let Some(found) = find_comment_mut(&mut comment.replies, id) {
            return Some(found);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comment(id: &str) -> Comment {
        Comment { id: id.into(), ..Default::default() }
    }

    #[test]
    fn comment_pages_append_without_duplicates() {
        let mut target = vec![comment("a")];
        append_unique_comments(&mut target, vec![comment("a"), comment("b"), comment("b"), comment("c")]);
        assert_eq!(target.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), vec!["a", "b", "c"]);
    }

    #[test]
    fn reply_pages_merge_and_keep_the_next_token() {
        let mut thread = comment("a");
        thread.reply_count = Some(3);
        merge_comment_replies(&mut thread, yt::CommentRepliesPage {
            replies: vec![comment("r1")],
            next: Some("more".into()),
        });
        assert_eq!(thread.replies.len(), 1);
        assert_eq!(thread.reply_token.as_deref(), Some("more"));
        assert_eq!(thread.reply_count, Some(3));

        merge_comment_replies(&mut thread, yt::CommentRepliesPage {
            replies: vec![comment("r1"), comment("r2")],
            next: None,
        });
        assert_eq!(thread.replies.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), vec!["r1", "r2"]);
        assert!(thread.reply_token.is_none());
        assert_eq!(thread.reply_count, Some(3));

        let mut unknown_count = comment("b");
        merge_comment_replies(&mut unknown_count, yt::CommentRepliesPage {
            replies: vec![comment("r1")],
            next: None,
        });
        assert_eq!(unknown_count.reply_count, Some(1));
    }
}
