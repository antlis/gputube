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

    /// Comments of the current video, fetched on first view (and again after the video changes).
    pub(crate) fn render_comments(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let id = self.current.as_ref().map(|v| v.id.clone());
        if self.comments_for != id {
            self.comments_for = id;
            self.comments_limit = COMMENTS_PAGE;
            // Not the previous video's comments while these load.
            self.comments = Load::Idle;
            self.fetch_comments(cx);
        }
        let comments_failed = match &self.comments {
            Load::Failed(e) => Some(e.clone()),
            _ => None,
        };
        if let Some(e) = comments_failed {
            return self.failed_with(&e, cx, Self::retry_comments);
        }
        if let Some(p) = self.placeholder(&self.comments, "No comments.", Rows::Comments) {
            return p;
        }
        // A full page suggests there are more (yt-dlp can't continue, so more means refetching).
        let loading = matches!(self.comments, Load::Loading(_));
        let more = loading || self.comments.items().len() >= self.comments_limit;
        div()
            .id("comments")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .children(self.comments.items().iter().enumerate().map(|(i, c)| {
                let meta = [Some(c.author.clone()), (!c.age.is_empty()).then(|| c.age.clone()), c.likes.filter(|n| *n > 0).map(|n| format!("{} likes", fmt_count(n)))]
                    .into_iter()
                    .flatten()
                    .chain(c.pinned.then(|| "pinned".to_string()))
                    .collect::<Vec<_>>()
                    .join(" · ");
                div()
                    .id(i)
                    .w_full()
                    .px_3()
                    .py_2()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .border_b_1()
                    .border_color(themed(BORDER))
                    .child(div().text_xs().text_color(themed(MUTED)).child(meta))
                    .child(div().text_sm().text_color(themed(TEXT)).child(self.linked_text(format!("comment-text-{}-{i}", self.comments_for.clone().unwrap_or_default()), c.text.clone(), cx)))
            }))
            .when(more, |d| {
                d.child(
                    div().p_3().flex().justify_center().child(
                        div()
                            .id("comments-more")
                            .px_3()
                            .py_1()
                            .rounded_md()
                            .text_sm()
                            .text_color(themed(MUTED))
                            .when(!loading, |b| b.cursor_pointer().hover(|b| b.bg(themed(HOVER))))
                            .flex()
                            .items_center()
                            .gap_2()
                            .when(loading, |b| {
                                b.child(svg().path(icons::path("refresh")).size(px(14.)).text_color(themed(MUTED)).with_animation(
                                    "comments-spin",
                                    Animation::new(Duration::from_millis(900)).repeat(),
                                    |s, t| s.with_transformation(Transformation::rotate(radians(t * std::f32::consts::TAU))),
                                ))
                            })
                            .child(if loading { "Loading more comments…" } else { "Load more comments" })
                            .when(!loading, |b| {
                                b.on_click_hinted(&self.hint_reg(), cx, |this, _, _, cx| {
                                    this.comments_limit += COMMENTS_PAGE;
                                    this.fetch_comments(cx);
                                })
                            }),
                    ),
                )
            })
            .when(!more, |d| {
                let n = self.comments.items().len();
                d.child(div().p_3().flex().justify_center().text_xs().text_color(themed(MUTED)).child(format!("All {n} comments shown")))
            })
            .scrollbar(self.settings.scrollbars)
            .into_any_element()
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
