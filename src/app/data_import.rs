use super::*;

impl GpuTube {
    /// Read an export file off the UI thread and work out what it would add.
    pub(crate) fn preview_data_import(&mut self, cx: &mut Context<Self>) {
        if matches!(self.data_import, DataImportState::Loading) {
            return;
        }
        let input = self.data_import_path.trim().to_string();
        if input.is_empty() {
            self.data_import = DataImportState::Failed("Enter the path to an export file.".into());
            cx.notify();
            return;
        }
        self.data_import_attempt = self.data_import_attempt.wrapping_add(1);
        let attempt = self.data_import_attempt;
        self.data_import = DataImportState::Loading;
        let (subs, playlists, history) = (self.local_subs.clone(), self.local_playlists.clone(), self.history.clone());
        cx.spawn(async move |this, cx| {
            let res = blocking::unblock(move || import::parse_and_preview(&input, &subs, &playlists, &history)).await;
            this.update(cx, |this, cx| {
                if this.data_import_attempt != attempt {
                    return;
                }
                this.data_import = match res {
                    Ok((parsed, summary)) => DataImportState::Preview { parsed: Arc::new(parsed), summary },
                    Err(error) => DataImportState::Failed(error),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// A path edit makes the old preview stale (and drops its result in flight).
    pub(crate) fn clear_data_import(&mut self, cx: &mut Context<Self>) {
        self.data_import_attempt = self.data_import_attempt.wrapping_add(1);
        if !matches!(self.data_import, DataImportState::Idle) {
            self.data_import = DataImportState::Idle;
            cx.notify();
        }
    }

    /// Merge the previewed export into the local stores, turn Local only on and persist.
    pub(crate) fn confirm_data_import(&mut self, cx: &mut Context<Self>) {
        let DataImportState::Preview { parsed, summary } = self.data_import.clone() else { return };
        if summary.total_new() == 0 {
            return;
        }
        let was_welcome = self.welcome_visible();
        let enabled_local = !self.settings.local_only;
        if enabled_local {
            self.settings.local_only = true;
            self.settings.save();
            self.switch_local_data(cx);
        }
        // Apply to the cached state now; both helpers serialize the background write and roll back
        // their own store if it fails. History is written through its own save.
        let actual = Arc::new(std::sync::Mutex::new(import::ImportSummary::default()));
        let p = parsed.clone();
        let a = actual.clone();
        self.update_local_subs(
            cx,
            move |groups| {
                let merged = import::merge_subscriptions(p.as_ref(), groups);
                a.lock().unwrap().add(merged);
                merged
            },
            |_, _, _| {},
        );
        let p = parsed.clone();
        let a = actual.clone();
        self.update_local_playlists(
            cx,
            move |lists| {
                let merged = import::merge_playlists(p.as_ref(), lists);
                a.lock().unwrap().add(merged);
                merged
            },
            |_, _, _| {},
        );
        let history = import::merge_history(parsed.as_ref(), &mut self.history);
        actual.lock().unwrap().add(history);
        self.history.save();
        let actual = *actual.lock().unwrap();
        self.data_import = DataImportState::Done(actual);
        self.notice = Some(if enabled_local {
            format!("Imported {} — Local only is on", actual.describe_new())
        } else {
            format!("Imported {}", actual.describe_new())
        });
        if was_welcome {
            self.finish_welcome(cx);
            self.select_tab(Tab::Subscriptions, cx);
        }
        cx.notify();
    }
}
