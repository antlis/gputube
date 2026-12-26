use super::*;
use crate::backend::sponsorblock;

/// How long an empty/failed SponsorBlock lookup waits before the current video asks again.
const RETRY: Duration = Duration::from_secs(15);

pub(crate) struct SegmentState {
    id: String,
    segments: Option<Arc<Vec<sponsorblock::Segment>>>,
    json: String,
    requested: Instant,
}

impl GpuTube {
    /// The playing video's SponsorBlock segments, fetched once while SponsorBlock is on.
    pub(crate) fn segments(&mut self, cx: &mut Context<Self>) -> Option<Arc<Vec<sponsorblock::Segment>>> {
        let current = self.current.as_ref().map(|v| (v.id.clone(), v.live));
        let enabled = self.settings.sponsorblock
            && self.casting.is_none()
            && current.as_ref().is_some_and(|(_, live)| !*live);
        if !enabled {
            if self.segments_sent.as_deref() != Some("[]") {
                self.player.set_segments("[]");
                self.segments_sent = Some("[]".into());
            }
            self.segments = None;
            return None;
        }
        let id = current.unwrap().0;
        if let Some(state) = self.segments.as_ref().filter(|state| state.id == id) {
            if let Some(segments) = &state.segments {
                if self.segments_sent.as_deref() == Some(state.json.as_str()) {
                    return Some(segments.clone());
                }
            }
        }
        let cached = self.segments.as_ref().filter(|state| state.id == id).and_then(|state| {
            state.segments.as_ref().map(|segments| (segments.clone(), state.json.clone()))
        });
        if let Some((segments, json)) = cached {
            self.sync_segments_mpv(&json);
            return Some(segments);
        }
        if self.segments.as_ref().is_some_and(|state| state.id == id && state.requested.elapsed() < RETRY) {
            self.sync_segments_mpv("[]");
            return None;
        }
        let started = Instant::now();
        self.segments = Some(SegmentState {
            id: id.clone(),
            segments: None,
            json: "[]".into(),
            requested: started,
        });
        self.sync_segments_mpv("[]");
        let target = id.clone();
        cx.spawn(async move |this, cx| {
            let lookup = target.clone();
            let res = blocking::unblock(move || sponsorblock::fetch(&lookup)).await;
            this.update(cx, |this, cx| {
                if !this.settings.sponsorblock
                    || this.casting.is_some()
                    || this.current.as_ref().is_none_or(|v| v.id != target || v.live)
                    || !this.segments.as_ref().is_some_and(|st| st.id == target && st.segments.is_none() && st.requested == started)
                {
                    return;
                }
                match res {
                    Ok(list) => {
                        let segments = Arc::new(list);
                        let json = sponsorblock::for_mpv(&segments);
                        this.segments = Some(SegmentState {
                            id: target,
                            segments: Some(segments),
                            json: json.clone(),
                            requested: started,
                        });
                        this.sync_segments_mpv(&json);
                        cx.notify();
                    }
                    Err(e) => {
                        if yt::timing_on() {
                            yt::timing(&format!("sponsorblock {id}: failed ({e})"), started);
                        }
                    }
                }
            }).ok();
        }).detach();
        None
    }

    fn sync_segments_mpv(&mut self, json: &str) {
        if self.segments_sent.as_deref() == Some(json) {
            return;
        }
        self.player.set_segments(json);
        self.segments_sent = Some(json.to_string());
    }
}
