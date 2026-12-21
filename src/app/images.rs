use super::*;

/// How many of a video's storyboard sheets are downloaded when it starts (see `storyboard`).
const MAX_SHEETS: usize = 60;

/// Only completed downloads are queued for conversion. Replacing the storyboard
/// drops its sender and invalidates queued conversions for the old video.
pub(super) struct RawSheets {
    queue: async_channel::Sender<(usize, PathBuf)>,
    results: Arc<Mutex<Vec<Option<storyboard::RawSheet>>>>,
    sent: usize,
}

impl RawSheets {
    fn new(count: usize, cx: &mut Context<GpuTube>) -> Self {
        static CONVERT: async_lock::Semaphore = async_lock::Semaphore::new(1);
        let (queue, rx) = async_channel::unbounded::<(usize, PathBuf)>();
        let results = Arc::new(Mutex::new(vec![None; count]));
        let weak = Arc::downgrade(&results);
        cx.background_executor().spawn(async move {
            let dir = store::cache_dir().join("sb-raw");
            let mut first = true;
            while let Ok((i, source)) = rx.recv().await {
                let _guard = CONVERT.acquire().await;
                // Old work must never overwrite the new video's files.
                if weak.strong_count() == 0 { break; }
                let dest = dir.clone();
                let raw = blocking::unblock(move || {
                    if first {
                        let _ = std::fs::remove_dir_all(&dest);
                        let _ = std::fs::create_dir_all(&dest);
                    }
                    storyboard::to_raw(&source, &dest.join(format!("{i}.bgra")))
                }).await;
                first = false;
                if let (Ok(raw), Some(results)) = (raw, weak.upgrade()) {
                    results.lock().unwrap()[i] = Some(raw);
                }
            }
        }).detach();
        Self { queue, results, sent: 0 }
    }
}

impl GpuTube {
    /// DeArrow's title and thumbnail for a video, when either is turned on: asked once, the first
    /// time a row or the player shows the video (like thumbnails, only for what is on screen).
    pub(crate) fn dearrow(&mut self, id: &str, cx: &mut Context<Self>) -> Option<dearrow::Branding> {
        if !self.settings.dearrow_titles && !self.settings.dearrow_thumbs {
            return None;
        }
        if let Some(known) = self.dearrow.get(id) {
            return known.clone();
        }
        self.dearrow.insert(id.to_string(), None);
        let id = id.to_string();
        let task = {
            let id = id.clone();
            blocking::unblock(move || dearrow::branding(&id))
        };
        let start = Instant::now();
        cx.spawn(async move |this, cx| {
            // Quietly nothing on a failure: YouTube's own title and thumbnail stay.
            let res = task.await;
            yt::timing(&format!("dearrow {id}: {}", match &res { Ok(b) => format!("{b:?}"), Err(e) => format!("failed ({e})") }), start);
            if let Ok(b) = res {
                this.update(cx, |this, cx| {
                    let changed = b != dearrow::Branding::default();
                    this.dearrow.insert(id, Some(b));
                    if changed {
                        cx.notify();
                    }
                })
                .ok();
            }
        })
        .detach();
        None
    }

    /// The title to show for `video`, and YouTube's own when DeArrow's replaces it.
    pub(crate) fn shown_title(&mut self, video: &Video, cx: &mut Context<Self>) -> (String, Option<String>) {
        let better = self.dearrow(&video.id, cx).and_then(|b| b.title).filter(|_| self.settings.dearrow_titles);
        match better {
            Some(t) if t != video.title => (t, Some(video.title.clone())),
            _ => (video.title.clone(), None),
        }
    }

    /// The thumbnail to show for `video`: DeArrow's frame when there is one and it loaded, else
    /// YouTube's (also while DeArrow's is still on its way).
    pub(crate) fn video_thumb(&mut self, video: &Video, w: f32, h: f32, radius: Pixels, cx: &mut Context<Self>) -> AnyElement {
        let frame = self.dearrow(&video.id, cx).and_then(|b| b.thumb).filter(|_| self.settings.dearrow_thumbs);
        if let Some(time) = frame {
            let key = format!("{}-dearrow-{}", video.id, (time * 1000.) as u64);
            if !self.thumbs_failed.contains(&key) {
                let url = dearrow::thumb_url(&video.id, time);
                if let Thumb::Ready(_) = self.thumb(&key, Some(url), cx) {
                    return self.thumb_el(&key, None, w, h, radius, cx);
                }
            }
        }
        self.thumb_el(&video.id, Some(video.thumb_url()), w, h, radius, cx)
    }

    /// Cached thumbnail, kicking off a download the first time a key is seen.
    pub(crate) fn thumb(&mut self, key: &str, url: Option<String>, cx: &mut Context<Self>) -> Thumb {
        let path = thumbs::path(key);
        if self.thumbs_ready.contains(key) {
            return Thumb::Ready(path);
        }
        if self.thumbs_failed.contains(key) {
            return Thumb::Missing;
        }
        if self.thumbs_requested.contains(key) {
            return Thumb::Pending;
        }
        if path.exists() {
            self.thumbs_ready.insert(key.to_string());
            return Thumb::Ready(path);
        }
        let Some(url) = url else { return Thumb::Missing };
        self.thumbs_requested.insert(key.to_string());
        let key = key.to_string();
        cx.spawn(async move |this, cx| {
            let preview = key.starts_with("sb-");
            let result = thumbs::download(url, path.clone(), preview).await;
            this.update(cx, |this, cx| {
                this.thumbs_requested.remove(&key);
                match result {
                    Ok(()) => {
                        if preview {
                            this.queue_sheet(&key, path);
                        }
                        this.thumbs_ready.insert(key);
                    }
                    Err(e) => {
                        if preview && yt::timing_on() {
                            yt::timing(&format!("storyboard sheet {key} failed ({e})"), Instant::now());
                        }
                        this.thumbs_failed.insert(key);
                    }
                }
                cx.notify()
            }).ok();
        }).detach();
        Thumb::Pending
    }

    fn queue_sheet(&self, key: &str, path: PathBuf) {
        let (Some(raw), Some((id, Some(sb), _))) = (&self.raw_sheets, &self.storyboard) else { return };
        let Some((video, index)) = key.strip_prefix("sb-").and_then(|key| key.rsplit_once('-')) else { return };
        if video == id {
            if let Ok(i) = index.parse::<usize>() {
                if i < sb.sheets.len().min(MAX_SHEETS) {
                    let _ = raw.queue.try_send((i, path));
                }
            }
        }
    }

    /// Cache lookup and JSON parsing can be expensive on the render thread.
    pub(crate) fn storyboard(&mut self, cx: &mut Context<Self>) -> Option<Arc<Storyboard>> {
        let id = &self.current.as_ref()?.id;
        if let Some((video, sb, at)) = &self.storyboard {
            if video == id && (sb.is_some() || at.elapsed() < Duration::from_secs(3)) {
                return sb.clone();
            }
        }
        let id = id.clone();
        let start = Instant::now();
        if self.storyboard.as_ref().is_none_or(|(v, _, _)| *v != id) {
            self.player.set_storyboard("");
            self.raw_sheets = None;
        }
        self.storyboard = Some((id.clone(), None, start));
        cx.spawn(async move |this, cx| {
            let lookup = id.clone();
            let sb = blocking::unblock(move || storyboard::load(&lookup)).await;
            let Some(sb) = sb.map(Arc::new) else { return };
            this.update(cx, |this, cx| {
                if this.current.as_ref().is_none_or(|v| v.id != id)
                    || !matches!(&this.storyboard, Some((v, None, at)) if v == &id && *at == start) {
                    return;
                }
                this.storyboard = Some((id.clone(), Some(sb.clone()), start));
                this.raw_sheets = Some(RawSheets::new(sb.sheets.len(), cx));
                for (i, (url, _)) in sb.sheets.iter().enumerate().take(MAX_SHEETS) {
                    let key = format!("sb-{id}-{i}");
                    if let Thumb::Ready(path) = this.thumb(&key, Some(url.clone()), cx) {
                        this.queue_sheet(&key, path);
                    }
                }
                cx.notify();
            }).ok();
        }).detach();
        None
    }

    pub(crate) fn sync_raw_sheets(&mut self) {
        let (Some(raw), Some((_, Some(sb), _))) = (&mut self.raw_sheets, &self.storyboard) else { return };
        let sheets = raw.results.lock().unwrap();
        let ready = sheets.iter().flatten().count();
        if ready != raw.sent {
            raw.sent = ready;
            let data = storyboard::for_mpv(sb, &sheets);
            drop(sheets);
            self.player.set_storyboard(&data);
        }
    }

    pub(crate) fn sheet_path(&self, sheet: usize) -> Option<PathBuf> {
        let (id, ..) = self.storyboard.as_ref()?;
        let key = format!("sb-{id}-{sheet}");
        self.thumbs_ready.contains(&key).then(|| thumbs::path(&key))
    }

    /// Start downloading a sheet of the playing video's storyboard (when the pointer is over a moment
    /// on it): the bar shows its pictures from then on.
    pub(crate) fn want_sheet(&mut self, sheet: usize, cx: &mut Context<Self>) {
        let Some((id, Some(sb), _)) = &self.storyboard else { return };
        let (key, url) = (format!("sb-{id}-{sheet}"), sb.sheets.get(sheet).map(|s| s.0.clone()));
        if let Thumb::Ready(_) = self.thumb(&key, url, cx) { cx.notify(); }
    }

    /// A thumbnail box: the image, a pulsing skeleton while it downloads, or a plain box.
    pub(crate) fn thumb_el(&mut self, key: &str, url: Option<String>, w: f32, h: f32, radius: Pixels, cx: &mut Context<Self>) -> AnyElement {
        let frame = div().w(px(w)).h(px(h)).flex_none().overflow_hidden().rounded(radius).bg(themed(HOVER));
        match self.thumb(key, url, cx) {
            // Round the image itself: the frame's overflow clip is rectangular, so a rounded
            // frame alone would leave square corners (e.g. on round avatars).
            Thumb::Ready(path) => frame.child(img(path).size_full().rounded(radius).object_fit(ObjectFit::Cover)).into_any_element(),
            Thumb::Pending => pulse(SharedString::from(format!("thumb-{key}")), frame),
            Thumb::Missing => frame.into_any_element(),
        }
    }
}
