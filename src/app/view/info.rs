use super::*;

impl GpuTube {
    /// Description of the current video, fetched on first view (and again after the video changes).
    pub(crate) fn render_description(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let id = self.current.as_ref().map(|v| v.id.clone());
        if self.description_for != id {
            self.description_for = id.clone();
            // Not the previous video's description while this one loads.
            self.description = Load::Idle;
            let id = id.unwrap_or_default();
            self.fetch(cx, "description", |s| &mut s.description, None, move |cfg, on| yt::description(cfg, &id, on));
        }
        let text = match &self.description {
            Load::Failed(e) => {
                let e = e.clone();
                return self.failed_with(&e, cx, Self::retry_description);
            }
            Load::Ready(v) => v.first().cloned().unwrap_or_default(),
            _ => return skeleton(Rows::Comments),
        };
        if text.is_empty() {
            return self.status("No description.".to_string());
        }
        div()
            .id("description")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_3()
            .py_2()
            .flex()
            .flex_col()
            .gap_2()
            // One element per paragraph: GPUI keeps single line breaks, blank lines separate them.
            .children(text.split("\n\n").enumerate().map(|(i, p)| {
                div().text_sm().text_color(themed(TEXT)).child(self.linked_text(format!("description-text-{i}"), p.trim().to_string(), cx))
            }))
            .scrollbar(self.settings.scrollbars)
            .into_any_element()
    }

    /// `text` with its links, timestamps, #tags and @handles clickable (see `open_text_link`)
    /// and with the mouse's selection over it drawn (see `textsel`).
    pub(crate) fn linked_text(&self, key: String, text: String, cx: &mut Context<Self>) -> gpui::Div {
        let (ranges, targets): (Vec<_>, Vec<_>) = links::find(&text).into_iter().unzip();
        let this = cx.entity().downgrade();
        textsel::text(
            key,
            text,
            ranges,
            Vec::new(),
            self.text_sel.as_ref(),
            move |i, cx| {
                let target = targets[i].clone();
                this.update(cx, |this, cx| this.open_text_link(target, cx)).ok();
            },
            cx,
        )
        // An I-beam over prose: it can be dragged over (a transcript row points instead, its
        // press seeks).
        .cursor_text()
    }

    /// The current video's captions as a list of lines, fetched on first view (and again after
    /// the video changes): the picker filter narrows them, a click jumps there.
    pub(crate) fn render_transcript(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let id = self.current.as_ref().map(|v| v.id.clone());
        if self.transcript_for != id {
            self.transcript_for = id.clone();
            // Not the previous video's lines while these load.
            self.transcript = Load::Loading(Vec::new());
            self.transcript_shown = None;
            self.transcript_synced = None;
            self.transcript_layout = None;
            let id = id.unwrap_or_default();
            let (cfg, (langs, auto), dir) = (self.cfg.clone(), self.video_sub_langs(), store::cache_dir().join("captions"));
            let want = id.clone();
            let task = blocking::unblock(move || yt::transcript(&cfg, &id, &langs, auto, &dir));
            cx.spawn(async move |this, cx| {
                let res = task.await;
                this.update(cx, |this, cx| {
                    if this.transcript_for.as_deref() != Some(want.as_str()) {
                        return;
                    }
                    this.transcript = match res {
                        Ok(rows) => Load::Ready(rows),
                        Err(e) => Load::Failed(e),
                    };
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
        let q = self.picker_filter.trim().to_lowercase();
        let all_empty = self.transcript.items().is_empty();
        let lines = self.transcript_lines();
        let count = (!q.is_empty() && !all_empty).then(|| match lines.len() {
            1 => "1 match".to_string(),
            n => format!("{n} matches"),
        });
        // Rows wrap to their width, so heights are measured: build a fresh list when the video
        // or the filter changes. A width change resets it to re-measure at the new width.
        let key = (self.transcript_for.clone().unwrap_or_default(), q.clone());
        let mut changed = self.transcript_layout.as_ref() != Some(&key) || self.transcript_list_state.item_count() != lines.len();
        if changed {
            self.transcript_layout = Some(key);
            self.transcript_list_state = ListState::new(lines.len(), ListAlignment::Top, px(600.)).measure_all();
            self.transcript_shown = None;
            self.transcript_synced = None;
            self.transcript_width = 0.;
        } else {
            let width = f32::from(self.transcript_list_state.viewport_bounds().size.width);
            if self.transcript_width > 0. && (width - self.transcript_width).abs() > 0.5 {
                let top = self.transcript_list_state.logical_scroll_top();
                self.transcript_list_state.reset(lines.len());
                self.transcript_list_state.scroll_to(top);
                self.transcript_synced = None;
                changed = true;
            }
            if width > 0. {
                self.transcript_width = width;
            }
        }
        let position = match &self.casting {
            Some(c) => c.status.as_ref().map_or(0., |s| s.position),
            None => self.state.as_ref().map_or(0., |s| s.position),
        };
        let current = lines.iter().rposition(|(t, _)| *t <= position);
        // Scrolled to the playing line when the list appears, then left where you read.
        if self.transcript_shown.is_none() {
            let target = if q.is_empty() { current.unwrap_or(0) } else { 0 };
            self.transcript_shown = Some(target);
            self.transcript_list_state.scroll_to(gpui::ListOffset { item_ix: target, offset_in_item: px(0.) });
        }
        let this = cx.entity().downgrade();
        self.transcript_list_state.set_scroll_handler(move |_, _, cx| {
            this.update(cx, |this, cx| {
                this.transcript_synced = None;
                cx.notify();
            })
            .ok();
        });
        let transcript_failed = match &self.transcript {
            Load::Failed(e) => Some(e.clone()),
            _ => None,
        };
        let body = if let Some(e) = transcript_failed {
            self.failed_with(&e, cx, Self::retry_transcript)
        } else {
            match &self.transcript {
                Load::Ready(v) if v.is_empty() => self.status("No captions in your subtitle languages (Settings → Subtitles)."),
                Load::Ready(_) if lines.is_empty() => self.status("Not said in this video."),
                Load::Ready(_) => self.transcript_list(lines, &q, current, cx),
                _ => skeleton(Rows::Comments),
            }
        };
        let visible = current.is_some_and(|ix| {
            self.transcript_list_state.bounds_for_item(ix).is_some_and(|b| {
                let vp = self.transcript_list_state.viewport_bounds();
                b.bottom() > vp.top() && b.top() < vp.bottom()
            })
        });
        let sync = (!changed && current.is_some() && !visible && self.transcript_synced != current).then(|| {
            let ix = current.unwrap();
            div()
                .id("transcript-sync")
                // The floating button sits over the rows; don't let its clicks reach them.
                .occlude()
                .px_3()
                .py(px(6.))
                .rounded_full()
                .bg(themed(TEXT))
                .text_color(themed(BG))
                .text_size(px(TEXT_META))
                .font_weight(gpui::FontWeight::MEDIUM)
                .cursor_pointer()
                .hover(|d| d.opacity(0.85))
                .child("Sync to video time")
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.transcript_synced = Some(ix);
                    this.transcript_list_state.scroll_to_reveal_item(ix);
                    cx.notify();
                }))
        });
        div()
            .flex()
            .flex_col()
            .size_full()
            .when_some(count, |d, c| {
                d.child(div().flex_none().px_3().pt_2().text_xs().text_color(themed(MUTED)).child(c))
            })
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(body)
                    .when_some(sync, |d, b| {
                        d.child(div().absolute().bottom(px(12.)).left_0().right_0().flex().justify_center().child(b))
                    }),
            )
            .into_any_element()
    }

    /// The lines, the playing one highlighted, matches of `q` marked; a click jumps there.
    pub(crate) fn transcript_list(&mut self, lines: Arc<[(f64, String)]>, q: &str, current: Option<usize>, cx: &mut Context<Self>) -> AnyElement {
        let q = q.to_string();
        let mark = HighlightStyle { background_color: Some(gpui::rgba((ACCENT << 8) | 0x66).into()), ..Default::default() };
        let list = list(
            self.transcript_list_state.clone(),
            cx.processor(move |this, i, _, cx| {
                let (start, text) = &lines[i];
                let (start, is_current) = (*start, Some(i) == current);
                // The match, where lower-casing kept the text's byte offsets.
                let lower = text.to_lowercase();
                let found = (!q.is_empty() && lower.len() == text.len()).then(|| lower.find(&q)).flatten().map(|at| at..at + q.len());
                div()
                    .id(i)
                    .w_full()
                    .px_3()
                    .py_2()
                    .flex()
                    .items_start()
                    .gap_2()
                    .cursor_pointer()
                    .when(is_current, |d| d.bg(themed(HOVER)))
                    .hover(|d| d.bg(themed(HOVER)))
                    .child(
                        div()
                            .flex_none()
                            .mt(px(2.))
                            .px(px(5.))
                            .py(px(1.))
                            .rounded(px(4.))
                            .bg(if is_current { themed(ACCENT) } else { themed(BORDER) })
                            .text_size(px(TEXT_LABEL))
                            .text_color(if is_current { themed(ON_ACCENT) } else { themed(MUTED) })
                            .child(fmt_duration(start)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .line_height(relative(1.4))
                            .text_color(themed(TEXT))
                            .child(textsel::text(
                                format!("transcript-line-{i}"),
                                text.clone(),
                                Vec::new(),
                                found.into_iter().map(|r| (r, mark)).collect(),
                                this.text_sel.as_ref(),
                                |_, _| {},
                                cx,
                            )),
                    )
                    .on_click_hinted(&this.hint_reg(), cx, move |this, _, window, cx| {
                        // Pressed to drag-select rather than to seek (the selection is
                        // still up: the root's press handler runs after this one).
                        if this.text_sel.as_ref().is_some_and(|sel| !sel.range().is_empty()) {
                            return;
                        }
                        this.close_picker(window, cx);
                        this.seek_link(start, cx)
                    })
                    .into_any_element()
            }),
        )
        .flex_1();
        list_scrollbar(list, self.settings.scrollbars, self.transcript_list_state.clone()).into_any_element()
    }

    fn comment_avatar_key(c: &Comment) -> String {
        let raw = c.author_id.as_deref().filter(|s| !s.is_empty())
            .or_else(|| (!c.id.is_empty()).then_some(c.id.as_str()))
            .unwrap_or(&c.author);
        let mut key = String::from("comment-avatar-");
        for ch in raw.chars().filter(|ch| ch.is_ascii_alphanumeric() || *ch == '-' || *ch == '_').take(64) {
            key.push(ch);
        }
        key
    }

    fn comment_avatar(&self, c: &Comment, size: f32) -> AnyElement {
        let radius = px(size / 2.);
        let initial = c.author.trim_start_matches('@').chars().find(|ch| ch.is_alphanumeric())
            .unwrap_or('?').to_uppercase().next().unwrap_or('?');
        let monogram = || {
            div()
                .size(px(size))
                .flex_none()
                .rounded_full()
                .bg(themed(HOVER))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(if size >= 30. { 12. } else { 10. }))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(themed(MUTED))
                .child(initial.to_string())
        };
        if c.author_avatar.is_some() {
            let key = Self::comment_avatar_key(c);
            if let Thumb::Ready(path) = self.cached_thumb(&key) {
                return div()
                    .size(px(size))
                    .flex_none()
                    .rounded_full()
                    .overflow_hidden()
                    .child(img(path).size_full().rounded(radius).object_fit(ObjectFit::Cover))
                    .into_any_element();
            }
        }
        monogram().into_any_element()
    }

    fn comment_badge(&self, label: impl Into<SharedString>, accent: bool) -> gpui::Div {
        div()
            .flex_none()
            .px(px(4.))
            .py(px(1.))
            .rounded(px(3.))
            .bg(if accent { themed(ACCENT) } else { themed(HOVER) })
            .text_size(px(10.))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(if accent { themed(ON_ACCENT) } else { themed(MUTED) })
            .child(label.into())
    }

    fn comment_input_field(&self, reply: bool, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let (focus, text, sending, placeholder) = if reply {
            let Some(draft) = self.comments_reply.as_ref() else { return div().into_any_element(); };
            (&self.comments_reply_focus, draft.text.as_str(), draft.sending, format!("Reply to {}", draft.author))
        } else {
            (&self.comments_focus, self.comments_draft.as_str(), self.comments_sending, "Add a comment…".to_string())
        };
        let focused = focus.is_focused(window);
        let id = if reply { "comment-reply" } else { "comment" };
        let field = div()
            .id(if reply { "comment-input-reply" } else { "comment-input" })
            .track_focus(focus)
            .flex_1()
            .min_w_0()
            .px_3()
            .py(px(6.))
            .rounded_md()
            .bg(themed(HOVER))
            .border_1()
            .border_color(if focused { themed(MUTED) } else { themed(BORDER) })
            .text_sm()
            .cursor_text()
            .when(sending, |d| d.opacity(0.6))
            .map(|d| match (text.is_empty(), focused) {
                (true, false) => d.text_color(themed(MUTED)).child(placeholder.clone()),
                (_, true) => d.text_color(themed(TEXT)).child(self.caret_text(id, text, &placeholder)),
                _ => d.text_color(themed(TEXT)).child(text.to_string()),
            })
            .on_click_hinted(&self.hint_reg(), cx, move |this, _, window, cx| {
                window.focus(if reply { &this.comments_reply_focus } else { &this.comments_focus });
                cx.notify();
            })
            .on_key_down(cx.listener(move |this, ev, window, cx| this.comment_input_key(reply, ev, window, cx)));
        field.into_any_element()
    }

    fn comment_composer_buttons(&self, reply: bool, cx: &mut Context<Self>) -> gpui::Div {
        let (text, sending) = if reply {
            let Some(draft) = self.comments_reply.as_ref() else { return div(); };
            (draft.text.as_str(), draft.sending)
        } else {
            (self.comments_draft.as_str(), self.comments_sending)
        };
        let can_send = !sending && !text.trim().is_empty();
        let label = if sending {
            if reply { "Replying…" } else { "Posting…" }
        } else if reply { "Reply" } else { "Comment" };
        let mut row = div().flex_none().flex().items_center().gap_1();
        if reply || !text.is_empty() {
            let cancel = self.chip((SharedString::from(if reply { "comment-cancel-reply" } else { "comment-cancel" }), 0usize), "Cancel", false);
            row = row.child(if sending { cancel } else {
                cancel.on_click_hinted(&self.hint_reg(), cx, move |this, _, window, cx| this.cancel_comment_composer(reply, window, cx))
            });
        }
        let button = div()
            .id(SharedString::from(if reply { "comment-submit-reply" } else { "comment-submit" }))
            .flex_none()
            .px_3()
            .py(px(5.))
            .rounded_md()
            .text_xs()
            .font_weight(gpui::FontWeight::MEDIUM)
            .bg(if can_send { themed(ACCENT) } else { themed(HOVER) })
            .text_color(if can_send { themed(ON_ACCENT) } else { themed(MUTED) })
            .child(label);
        row = row.child(if can_send {
            button.cursor_pointer().hover(|d| d.opacity(0.85)).on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| this.submit_comment(reply, cx))
        } else {
            button
        });
        row
    }

    fn comment_composer(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if self.comments_create_params.is_none() || !self.cfg.has_cookie_auth() {
            return div().into_any_element();
        }
        div()
            .px_3()
            .py_2()
            .flex()
            .flex_col()
            .gap_1()
            .border_b_1()
            .border_color(themed(BORDER))
            .child(
                div().flex().items_center().gap_2()
                    .child(self.comment_input_field(false, window, cx))
                    .child(self.comment_composer_buttons(false, cx)),
            )
            .into_any_element()
    }

    fn comment_reply_editor(&self, c: &Comment, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(draft) = self.comments_reply.as_ref().filter(|draft| draft.parent == c.id) else {
            return div().into_any_element();
        };
        div()
            .mt_1()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().text_xs().text_color(themed(MUTED)).child(format!("Replying to {}", draft.author)))
            .child(
                div().flex().items_center().gap_2()
                    .child(self.comment_input_field(true, window, cx))
                    .child(self.comment_composer_buttons(true, cx)),
            )
            .into_any_element()
    }

    fn comment_row(&self, c: &Comment, key: &str, reply: bool, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let avatar = self.comment_avatar(c, if reply { 24. } else { 32. });
        let meta = div().flex().flex_wrap().items_center().gap_1().min_w_0()
            .child(div().text_xs().font_weight(gpui::FontWeight::MEDIUM).text_color(themed(TEXT)).child(c.author.clone()))
            .when(c.creator, |d| d.child(self.comment_badge("CREATOR", true)))
            .when(c.verified, |d| d.child(
                div().id((SharedString::from(format!("{key}-verified")), 0usize)).tooltip(tip("Verified"))
                    .child(svg().path(icons::path("check")).size(px(12.)).text_color(themed(ACCENT_TEXT))),
            ))
            .when(c.pinned, |d| d.child(self.comment_badge("PINNED", false)));
        let mut details = div().flex().flex_wrap().items_center().gap_2().min_w_0();
        if !c.age.is_empty() {
            details = details.child(div().text_xs().text_color(themed(MUTED)).child(c.age.clone()));
        }
        let reacting = self.comments_reacting.contains(&c.id);
        let can_write = self.cfg.has_cookie_auth();
        let like_actions = if c.liked { &c.actions.unlike } else { &c.actions.like };
        let can_like = can_write && !like_actions.is_empty() && !reacting;
        let mut like = div()
            .id((SharedString::from(format!("{key}-like")), 0usize))
            .flex().items_center().gap_1().p(px(2.)).rounded_md()
            .tooltip(tip(if c.liked { "Unlike" } else { "Like" }))
            .child(svg().path(icons::path(if c.liked { "liked" } else { "like" })).size(px(13.))
                .text_color(if c.liked { themed(ACCENT_TEXT) } else { themed(MUTED) }));
        let like_count = c.likes.unwrap_or(0);
        if like_count > 0 || c.liked {
            like = like.child(div().text_xs().text_color(if c.liked { themed(ACCENT_TEXT) } else { themed(MUTED) }).child(fmt_count(like_count)));
        }
        if can_like {
            let id = c.id.clone();
            like = like.cursor_pointer().hover(|d| d.bg(themed(HOVER)))
                .on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| this.toggle_comment_reaction(&id, CommentReaction::Like, cx));
        }
        details = details.child(like);
        let dislike_actions = if c.disliked { &c.actions.undislike } else { &c.actions.dislike };
        let can_dislike = can_write && !dislike_actions.is_empty() && !reacting;
        let mut dislike = div()
            .id((SharedString::from(format!("{key}-dislike")), 0usize))
            .flex().items_center().p(px(2.)).rounded_md()
            .tooltip(tip(if c.disliked { "Remove dislike" } else { "Dislike" }))
            .child(svg().path(icons::path(if c.disliked { "disliked" } else { "dislike" })).size(px(13.))
                .text_color(if c.disliked { themed(ACCENT_TEXT) } else { themed(MUTED) }));
        if can_dislike {
            let id = c.id.clone();
            dislike = dislike.cursor_pointer().hover(|d| d.bg(themed(HOVER)))
                .on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| this.toggle_comment_reaction(&id, CommentReaction::Dislike, cx));
        }
        details = details.child(dislike);
        if let Some(params) = c.actions.reply.clone().filter(|_| can_write) {
            let id = c.id.clone();
            let author = c.author.clone();
            let reply_uses_create_comment = c.actions.reply_uses_create_comment;
            details = details.child(
                self.chip((SharedString::from(format!("{key}-reply")), 0usize), "Reply", false)
                    .on_click_hinted(&self.hint_reg(), cx, move |this, _, window, cx| {
                        this.compose_comment_reply(&id, &author, &params, reply_uses_create_comment, window, cx)
                    }),
            );
        }
        if c.creator_heart {
            details = details.child(
                div().id((SharedString::from(format!("{key}-heart")), 0usize)).tooltip(tip("Hearted by the video's creator"))
                    .flex().items_center().gap_1()
                    .child(svg().path(icons::path("heart")).size(px(12.)).text_color(themed(ACCENT_TEXT)))
                    .child(div().text_xs().text_color(themed(ACCENT_TEXT)).child("creator")),
            );
        }
        let text_id = if c.id.is_empty() { key.to_string() } else { c.id.clone() };
        let clamped = comment_clamp_text(&c.text, 5, 400);
        let text_open = self.comments_text_open.contains(&text_id);
        let shown_text = match (&clamped, text_open) {
            (Some(short), false) => short.clone(),
            _ => c.text.clone(),
        };
        let content = div().flex_1().min_w_0().flex().flex_col().gap_1()
            .child(meta)
            .child(
                div().min_w_0().text_sm().text_color(themed(TEXT)).line_height(relative(1.35))
                    .child(self.linked_text(format!("{key}-text"), shown_text, cx)),
            )
            .when(clamped.is_some(), |d| {
                let id = text_id.clone();
                d.child(
                    div().flex().items_center().child(
                        div()
                            .id((SharedString::from(format!("{key}-text-toggle")), 0usize))
                            .text_xs()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(themed(ACCENT_TEXT))
                            .cursor_pointer()
                            .hover(|d| d.opacity(0.85))
                            .child(if text_open { "Show less" } else { "Read more" })
                            .on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| this.toggle_comment_text(&id, cx)),
                    ),
                )
            })
            .child(details)
            .when(self.comments_reply.as_ref().is_some_and(|draft| draft.parent == c.id), |d| {
                d.child(self.comment_reply_editor(c, window, cx))
            });
        div().flex().items_start().gap_2().child(avatar).child(content).into_any_element()
    }

    /// Prefetch author avatars once for newly loaded comments and replies, not every render.
    pub(crate) fn prefetch_comment_avatars(&mut self, cx: &mut Context<Self>) {
        let jobs: Vec<(String, String)> = self.comments.items().iter()
            .flat_map(|c| std::iter::once(c).chain(c.replies.iter()))
            .filter_map(|c| {
                let url = c.author_avatar.clone()?;
                let key = Self::comment_avatar_key(c);
                (!self.thumbs_requested.contains(&key)
                    && !self.thumbs_ready.contains(&key)
                    && !self.thumbs_failed.contains(&key))
                    .then_some((key, url))
            })
            .collect();
        for (key, url) in jobs {
            let _ = self.thumb(&key, Some(url), cx);
        }
    }

    /// Refresh the cached layout of each open reply thread whose loaded replies changed.
    fn sync_reply_trees(&mut self) {
        let open: Vec<(String, usize)> = self.comments.items().iter()
            .filter(|c| self.comments_replies_open.contains(&c.id))
            .map(|c| (c.id.clone(), c.replies.len()))
            .collect();
        let mut fresh = Vec::new();
        for (id, len) in open {
            if self.comments_reply_trees.get(&id).is_some_and(|tree| tree.len == len) {
                continue;
            }
            if let Some(c) = self.comments.items().iter().find(|c| c.id == id) {
                fresh.push((id, ReplyTree::new(&c.replies)));
            }
        }
        for (id, tree) in fresh {
            self.comments_reply_trees.insert(id, tree);
        }
    }

    /// A reply and, hanging under it, the replies that answer it (see `reply_parents`).
    fn reply_subtree(&self, list: &[Comment], children: &[Vec<usize>], i: usize, base: &str, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let me = self.comment_row(&list[i], &format!("{base}-r{i}"), true, window, cx);
        let kids = &children[i];
        if kids.is_empty() {
            return me;
        }
        let mut col = div().flex().flex_col().child(me);
        for (k, &j) in kids.iter().enumerate() {
            col = col.child(thread_branch(
                self.reply_subtree(list, children, j, base, window, cx),
                k + 1 == kids.len(),
                24.,
                themed(BORDER),
            ));
        }
        col.into_any_element()
    }

    fn comment_thread(&self, c: &Comment, idx: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let key = format!("comment-{}-{}", self.comments_for.clone().unwrap_or_default(), idx);
        let mut thread = div()
            .w_full()
            .px_3()
            .py_2()
            .flex()
            .flex_col()
            .gap_1()
            .border_b_1()
            .border_color(themed(BORDER))
            .child(self.comment_row(c, &format!("{key}-top"), false, window, cx));
        let open = self.comments_replies_open.contains(&c.id);
        let loading = self.comments_replies_loading.contains(&c.id);
        let error = self.comments_replies_error.get(&c.id).cloned();
        if open {
            let line = themed(BORDER);
            let fallback;
            let tree = match self.comments_reply_trees.get(&c.id) {
                Some(tree) => tree,
                None => {
                    fallback = ReplyTree::new(&c.replies);
                    &fallback
                }
            };
            let mut replies = div().flex().flex_col();
            for (k, &ri) in tree.roots.iter().enumerate() {
                let last = k + 1 == tree.roots.len() && c.reply_token.is_none() && !loading;
                replies = replies.child(thread_branch(
                    self.reply_subtree(&c.replies, &tree.children, ri, &key, window, cx),
                    last,
                    32.,
                    line,
                ));
            }
            if loading {
                replies = replies.child(thread_branch(
                    div().flex().items_center().gap_2().py(px(4.)).text_xs().text_color(themed(MUTED)).child(
                        svg().path(icons::path("refresh")).size(px(12.)).text_color(themed(MUTED)).with_animation(
                            ("comment-replies-spin", idx),
                            Animation::new(Duration::from_millis(900)).repeat(),
                            |s, t| s.with_transformation(Transformation::rotate(radians(t * std::f32::consts::TAU))),
                        ),
                    ).child("Loading replies…").into_any_element(),
                    true,
                    32.,
                    line,
                ));
            }
            if let Some(e) = error.as_ref() {
                let id = c.id.clone();
                replies = replies.child(thread_branch(
                    div().flex().flex_wrap().items_center().gap_2().py(px(4.)).text_xs().text_color(themed(MUTED))
                        .child(format!("Couldn't load replies: {e}"))
                        .child(
                            self.chip((SharedString::from(format!("comment-replies-retry-{}", c.id)), 0usize), "Retry", false)
                                .on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| this.load_more_comment_replies(&id, cx)),
                        ).into_any_element(),
                    true,
                    32.,
                    line,
                ));
            } else if c.reply_token.is_some() && !loading {
                let id = c.id.clone();
                replies = replies.child(thread_branch(
                    div().flex().items_center().child(
                        self.chip((SharedString::from(format!("comment-replies-more-{}", c.id)), 0usize), "Load more replies", false)
                            .on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| this.load_more_comment_replies(&id, cx)),
                    ).into_any_element(),
                    true,
                    32.,
                    line,
                ));
            }
            let id = c.id.clone();
            thread = thread.child(replies.child(
                div().pl(px(48.)).py(px(2.)).flex().items_center().child(
                    self.chip((SharedString::from(format!("comment-replies-hide-{}", c.id)), 0usize), "Hide replies", false)
                        .on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| this.toggle_comment_replies(&id, cx)),
                ),
            ));
        } else {
            let has_replies = !c.replies.is_empty() || c.reply_token.is_some() || c.reply_count.is_some_and(|n| n > 0);
            if has_replies {
                if c.reply_token.is_some() || !c.replies.is_empty() {
                    let label = match c.reply_count.filter(|n| *n > 0) {
                        Some(1) => "View 1 reply".to_string(),
                        Some(n) => format!("View {} replies", fmt_count(n)),
                        None => "View replies".to_string(),
                    };
                    let id = c.id.clone();
                    thread = thread.child(
                        div().ml(px(42.)).py(px(2.)).flex().items_center().child(
                            self.chip((SharedString::from(format!("comment-replies-open-{}", c.id)), 0usize), label, false)
                                .on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| this.toggle_comment_replies(&id, cx)),
                        ),
                    );
                } else if let Some(n) = c.reply_count.filter(|n| *n > 0) {
                    thread = thread.child(
                        div().ml(px(42.)).py(px(2.)).flex().items_center().text_xs().text_color(themed(MUTED))
                            .child(format!("{} replies not available", fmt_count(n))),
                    );
                }
            }
        }
        thread.into_any_element()
    }

    /// Comments of the current video, fetched on first view (and again after the video changes).
    pub(crate) fn render_comments(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let id = self.current.as_ref().map(|v| v.id.clone());
        if self.comments_for != id {
            self.comments_for = id;
            self.clear_comments_state();
            self.fetch_comments(cx);
        }
        let comments_failed = match &self.comments {
            Load::Failed(e) => Some(e.clone()),
            _ => None,
        };
        if let Some(e) = comments_failed {
            return self.failed_with(&e, cx, Self::retry_comments);
        }
        let empty_with_composer = matches!(&self.comments, Load::Ready(v) if v.is_empty())
            && self.comments_create_params.is_some() && self.cfg.has_cookie_auth();
        if !empty_with_composer {
            if let Some(p) = self.placeholder(&self.comments, "No comments.", Rows::Comments) {
                return p;
            }
        }
        self.sync_reply_trees();
        let selected_sort = self.comments_sort.as_deref();
        let mut header = div().flex().items_center().flex_wrap().gap_2().px_3().py_2().border_b_1().border_color(themed(BORDER))
            .child(div().flex_1().min_w_0().text_xs().text_color(themed(MUTED)).child(self.comments_total.clone().unwrap_or_else(|| "Comments".to_string())));
        if self.comments_sorts.len() > 1 {
            for (i, sort) in self.comments_sorts.iter().enumerate() {
                let selected = selected_sort == Some(sort.label.as_str()) || (selected_sort.is_none() && sort.selected);
                header = header.child(
                    self.chip(("comment-sort", i), sort.label.clone(), selected)
                        .on_click_hinted(&self.hint_reg(), cx, move |this, _, _, cx| this.select_comment_sort(i, cx)),
                );
            }
        }
        let composer = self.comment_composer(window, cx);
        let cookie_note = (!self.cfg.has_cookie_auth()).then(|| {
            let text = if matches!(self.cfg.auth, crate::backend::auth::Auth::Device) {
                "Signed in with the Google TV code flow, which can only read YouTube. To post comments or react, log out, then connect browser cookies or import cookies.txt."
            } else {
                "Sign in with browser cookies to post comments or react to comments on YouTube."
            };
            div().px_3().py_2().border_b_1().border_color(themed(BORDER)).text_xs().text_color(themed(MUTED))
                .child(text)
                .into_any_element()
        });
        let mut list = div()
            .id(("comments", self.comments_request))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .child(header)
            .child(composer)
            .children(cookie_note);
        for (idx, c) in self.comments.items().iter().enumerate() {
            list = list.child(self.comment_thread(c, idx, window, cx));
        }
        let loading_more = self.comments_more_loading;
        let more_error = self.comments_more_error.clone();
        let more_available = self.comments_next.is_some();
        if empty_with_composer {
            list = list.child(div().p_3().flex().justify_center().text_xs().text_color(themed(MUTED)).child("No comments yet."));
        } else if loading_more || more_error.is_some() || more_available {
            let mut footer = div().p_3().flex().flex_col().items_center().gap_2();
            if let Some(e) = more_error.as_ref() {
                footer = footer.child(div().max_w(px(520.)).text_xs().text_color(themed(MUTED)).child(format!("Couldn't load more comments: {e}")));
            }
            if loading_more {
                footer = footer.child(
                    div().id("comments-more").flex().items_center().gap_2().text_sm().text_color(themed(MUTED))
                        .child(svg().path(icons::path("refresh")).size(px(14.)).text_color(themed(MUTED)).with_animation(
                            "comments-spin",
                            Animation::new(Duration::from_millis(900)).repeat(),
                            |s, t| s.with_transformation(Transformation::rotate(radians(t * std::f32::consts::TAU))),
                        ))
                        .child("Loading more comments…"),
                );
            } else {
                let label = if more_error.is_some() { "Retry" } else { "Load more comments" };
                footer = footer.child(
                    self.chip("comments-more", label, false)
                        .on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| this.load_more_comments(cx)),
                );
            }
            list = list.child(footer);
        } else {
            let n = self.comments.items().len();
            list = list.child(div().p_3().flex().justify_center().text_xs().text_color(themed(MUTED)).child(format!("All {n} comments shown")));
        }
        list.scrollbar(self.settings.scrollbars).into_any_element()
    }

    /// Clickable chapters in the In this video picker; the current one is highlighted and scrolled into view when it changes.
    pub(crate) fn render_chapters(&mut self, chapters: Arc<[(f64, String)]>, cx: &mut Context<Self>) -> AnyElement {
        let filter = self.picker_filter.trim();
        let matches = chapter_matches(&chapters, filter);
        if matches.is_empty() {
            return self.status(if chapters.is_empty() { "No chapters." } else { "No matching chapters." });
        }
        let position = self.state.as_ref().map_or(0., |s| s.position);
        let current = chapters.iter().rposition(|(t, _)| *t <= position);
        // Keep the search results still while playback advances.
        if filter.is_empty() && self.chapter_shown != current {
            self.chapter_shown = current;
            self.chapters_scroll.scroll_to_item(current.unwrap_or(0), ScrollStrategy::Center);
        }
        let storyboard = self.storyboard(cx);
        let row_h = if storyboard.is_some() { 78. } else { 64. };
        uniform_list(
            "chapters",
            matches.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                range
                    .map(|row| {
                        let i = matches[row];
                        let (start, title) = &chapters[i];
                        let (start, is_current) = (*start, Some(i) == current);
                        let title = chapter_title(i, title);
                        div()
                            .id(i)
                            .w_full()
                            .h(px(row_h))
                            .px_3()
                            .flex()
                            .items_center()
                            .gap_3()
                            .cursor_pointer()
                            .when(is_current, |d| d.bg(themed(HOVER)))
                            .hover(|d| d.bg(themed(HOVER)))
                            .when_some(storyboard.as_ref(), |d, sb| d.child(this.chapter_preview(sb, start, cx)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .items_start()
                                    .gap_1()
                                    .child(
                                        div()
                                            .w_full()
                                            .line_clamp(2)
                                            .text_sm()
                                            .line_height(relative(1.25))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(themed(TEXT))
                                            .child(textsel::text(
                                                format!("chapter-title-{i}"),
                                                title.clone(),
                                                Vec::new(),
                                                Vec::new(),
                                                this.text_sel.as_ref(),
                                                |_, _| {},
                                                cx,
                                            )),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .px(px(5.))
                                            .py(px(1.))
                                            .rounded(px(4.))
                                            .bg(themed(ACCENT))
                                            .text_size(px(TEXT_LABEL))
                                            .text_color(themed(ON_ACCENT))
                                            .child(textsel::text(
                                                format!("chapter-time-{i}"),
                                                fmt_duration(start),
                                                Vec::new(),
                                                Vec::new(),
                                                this.text_sel.as_ref(),
                                                |_, _| {},
                                                cx,
                                            )),
                                    ),
                            )
                            .tooltip(tip(title))
                            .on_click_hinted(&this.hint_reg(), cx, move |this, _, window, cx| {
                                // A drag over the text was selecting, not a seek.
                                if this.text_sel.as_ref().is_some_and(|sel| !sel.range().is_empty()) {
                                    return;
                                }
                                this.pick_chapter(start, window, cx);
                            })
                    })
                    .collect()
            }),
        )
        .flex_1()
        .scrollbar(self.settings.scrollbars).tracked(self.chapters_scroll.clone())
        .into_any_element()
    }
}

/// One branch of a comment thread: the child hangs off the line that comes down from its
/// parent's avatar with an elbow; the line runs on past every child but the last.
fn thread_branch(child: AnyElement, last: bool, avatar: f32, line: gpui::Rgba) -> AnyElement {
    let x = avatar / 2. - 1.;
    let indent = avatar + 16.;
    div()
        .relative()
        .pt_3()
        .pl(px(indent))
        .when(!last, |d| d.child(div().absolute().left(px(x)).top_0().bottom_0().w(px(2.)).bg(line)))
        .child(
            div()
                .absolute()
                .left(px(x))
                .top_0()
                .w(px(indent - x - 4.))
                .h(px(24.))
                .border_l_2()
                .border_b_2()
                .rounded_bl(px(12.))
                .border_color(line),
        )
        .child(child)
        .into_any_element()
}
