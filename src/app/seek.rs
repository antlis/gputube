//! Bound interactive GPU seeks without delaying the first press.
use super::*;

const INTERVAL: Duration = Duration::from_millis(80);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Seek {
    Step(f64),
    To(f64),
}

impl Seek {
    fn target(self, position: f64, duration: f64) -> f64 {
        match self {
            Self::Step(delta) => position + delta,
            Self::To(seconds) => seconds,
        }
        .clamp(0., duration)
    }

    fn send(self, player: &Player) {
        match self {
            Self::Step(delta) => player.seek_exact(delta, true),
            Self::To(seconds) => player.seek_exact(seconds, false),
        }
    }
}

pub(super) struct Batch {
    attempt: u64,
    sent: Instant,
    preview: (f64, Instant),
    pending: Option<Seek>,
}

impl Batch {
    fn current(&self, attempt: u64, preview: Option<(f64, Instant)>) -> bool {
        self.attempt == attempt && Some(self.preview) == preview
    }

    // One fixed deadline per burst window. Repeats never push it back.
    fn push(&mut self, input: Seek, duration: f64, now: Instant) -> bool {
        let target = input.target(self.preview.0, duration);
        self.preview = (target, now);
        let schedule = self.pending.is_none();
        self.pending = Some(match (self.pending, input) {
            // A reversal after reaching an edge must start at that edge.
            _ if target == 0. || target == duration => Seek::To(target),
            (_, Seek::To(_)) | (Some(Seek::To(_)), _) => Seek::To(target),
            (Some(Seek::Step(delta)), Seek::Step(step)) => Seek::Step(delta + step),
            (None, step) => step,
        });
        schedule
    }
}

impl GpuTube {
    pub(super) fn step_seek(&mut self, delta: f64, cx: &mut Context<Self>) {
        if !self.interactive_seek(Seek::Step(delta), cx) {
            self.seek_by(delta, cx);
        }
    }

    pub(super) fn scrub_to(&mut self, seconds: f64, cx: &mut Context<Self>) {
        if !self.interactive_seek(Seek::To(seconds), cx) {
            self.seek_to(seconds, cx);
        }
    }

    fn can_batch_seek(&self) -> bool {
        self.casting.is_none()
            && !self.loading
            && !self.pip
            && self.current.as_ref().is_some_and(|v| !v.live)
            && self
                .state
                .as_ref()
                .is_some_and(|s| s.playing && !s.ended && s.duration > 0.)
            && self
                .embed
                .as_ref()
                .is_some_and(|e| e.borrow().draws_in_gpui())
    }

    fn interactive_seek(&mut self, input: Seek, cx: &mut Context<Self>) -> bool {
        if !self.can_batch_seek() {
            self.seek_batch = None;
            return false;
        }
        let state = self.state.as_ref().unwrap();
        let now = Instant::now();
        let attempt = self.load_attempt;
        let batch = self.seek_batch.as_mut().filter(|b| {
            b.current(attempt, self.seek_target)
                && (b.pending.is_some() || now.duration_since(b.sent) < INTERVAL)
        });
        if let Some(batch) = batch {
            if batch.push(input, state.duration, now) {
                let sent = batch.sent;
                let delay = (sent + INTERVAL).saturating_duration_since(now);
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(delay).await;
                    this.update(cx, |this, _| {
                        if this.seek_batch.as_ref().is_some_and(|b| b.sent == sent) {
                            this.flush_steps();
                        }
                    })
                    .ok();
                })
                .detach();
            }
        } else {
            input.send(&self.player);
            self.seek_batch = Some(Batch {
                attempt,
                sent: now,
                preview: (input.target(state.position, state.duration), now),
                pending: None,
            });
        }
        let preview = self.seek_batch.as_ref().unwrap().preview;
        self.seek_target = Some(preview);
        if let Some(session) = &self.player.native {
            session.update(preview.0, self.settings.speed);
        }
        cx.notify();
        true
    }

    // An intervening chapter jump, reload or tab change invalidates the preview.
    pub(super) fn flush_steps(&mut self) {
        let Some(mut batch) = self.seek_batch.take() else {
            return;
        };
        if batch.current(self.load_attempt, self.seek_target)
            && self.can_batch_seek()
            && let Some(input) = batch.pending.take()
        {
            input.send(&self.player);
            batch.sent = Instant::now();
            self.seek_batch = Some(batch);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn burst() -> Batch {
        let now = Instant::now();
        Batch {
            attempt: 2,
            sent: now,
            preview: (15., now),
            pending: None,
        }
    }

    #[test]
    fn repeats_share_a_deadline_and_preserve_signed_steps() {
        let mut b = burst();
        let start = b.sent;
        assert!(b.push(Seek::Step(5.), 60., start + Duration::from_millis(10)));
        assert!(!b.push(Seek::Step(10.), 60., start + Duration::from_millis(30)));
        assert!(!b.push(Seek::Step(-5.), 60., start + Duration::from_millis(70)));
        assert_eq!(b.sent, start);
        assert_eq!(b.pending, Some(Seek::Step(10.)));
        assert_eq!(b.preview.0, 25.);
    }

    #[test]
    fn newest_bar_position_replaces_steps_and_can_be_adjusted() {
        let mut b = burst();
        b.push(Seek::Step(5.), 60., b.sent);
        b.push(Seek::To(40.), 60., b.sent);
        b.push(Seek::To(31.5), 60., b.sent);
        b.push(Seek::Step(-5.), 60., b.sent);
        assert_eq!(b.pending, Some(Seek::To(26.5)));
    }

    #[test]
    fn reversal_respects_clip_edges() {
        let mut b = burst();
        b.push(Seek::Step(-20.), 60., b.sent);
        b.push(Seek::Step(5.), 60., b.sent);
        assert_eq!(b.pending, Some(Seek::To(5.)));
        b.push(Seek::Step(70.), 60., b.sent);
        b.push(Seek::Step(-10.), 60., b.sent);
        assert_eq!(b.pending, Some(Seek::To(50.)));
    }

    #[test]
    fn changed_playback_or_superseding_seek_invalidates_pending_steps() {
        let mut b = burst();
        b.push(Seek::Step(5.), 60., b.sent);
        assert!(b.current(2, Some(b.preview)));
        assert!(!b.current(3, Some(b.preview)));
        assert!(!b.current(2, None));
        assert!(!b.current(2, Some((20., b.sent + INTERVAL))));
    }
}
