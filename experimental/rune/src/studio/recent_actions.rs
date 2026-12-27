use super::performance_capture::{Phrase, State};
use std::time::Instant;
pub(super) struct Review {
    phrase: Phrase,
    revision: u64,
    start: i64,
}

impl Review {
    fn current(&self, s: &crate::Studio, now: Instant) -> bool {
        s.song
            .doc()
            .tracks()
            .get(s.track)
            .and_then(|track| s.recent.target(s.session_id, track.id()))
            == Some(self.phrase.owner)
            && s.song.ctl.document_revision() == self.revision
            && s.position == self.start
            && s.recent.phrase(self.phrase.owner, now) == Some(self.phrase)
    }
}

pub(super) fn poll(s: &mut crate::Studio, tx: &mut rune::Tx) -> bool {
    let now = Instant::now();
    if let Some(delay) = s.recent.expire(now) {
        tx.wake_after(delay);
    }
    if s.timeline
        .review
        .as_ref()
        .is_some_and(|r| !r.current(s, now))
    {
        s.timeline.review = None;
        if s.notice.ends_with(" · Keep or Clear") {
            s.notice = "Capture changed or expired · review again".into();
        }
        return true;
    }
    false
}

impl State {
    pub(super) fn review(s: &mut crate::Studio) {
        let Some(track) = s.song.doc().tracks().get(s.track) else {
            return;
        };
        let Some(owner) = s.recent.target(s.session_id, track.id()) else {
            s.notice = "Enable Recent notes, then play this instrument".into();
            return;
        };
        let now = Instant::now();
        s.recent.expire(now);
        let Some(phrase) = s.recent.phrase(owner, now) else {
            s.notice = "Play and release all keys before capturing".into();
            return;
        };
        let notes = s.recent.preview(owner, now, s.song.doc().tempo());
        if notes.is_empty() {
            s.notice = "Release a played key before capturing".into();
            return;
        }
        let start = s.position;
        let duration = notes
            .iter()
            .map(|n| n.start + n.duration)
            .max()
            .unwrap_or_default();
        s.notice = format!(
            "{} notes · {} ticks → {} at tick {} · Keep or Clear",
            notes.len(),
            duration,
            track.name(),
            start
        );
        s.timeline.review = Some(Review {
            phrase,
            start,
            revision: s.song.ctl.document_revision(),
        });
    }

    pub(super) fn keep(s: &mut crate::Studio) {
        let Some(review) = s.timeline.review.take() else {
            return;
        };
        if s.record.active()
            || s.midiin.active()
            || s.performance_take.active()
            || s.automation.active()
            || crate::forge::pending(s)
            || s.playing
            || s.song.ctl.playback_pending_or_active()
        {
            s.timeline.review = Some(review);
            s.notice = "Stop and finish the current pass or draft first".into();
            return;
        }
        let now = Instant::now();
        if !review.current(s, now) {
            s.notice = "Capture changed or expired · review this track again".into();
            return;
        }
        let notes = s
            .recent
            .preview(review.phrase.owner, now, s.song.doc().tempo());
        let mut added = None;
        s.run(|ctl| {
            added = Some(ctl.record_midi(review.phrase.owner.track, review.start, notes)?);
            Ok(())
        });
        if let Some(id) = added {
            s.recent.clear();
            if let Some(index) = s.song.doc().tracks()[s.track]
                .clips()
                .iter()
                .position(|c| c.id() == id)
            {
                s.select_clip(s.track, index);
            }
            s.notice = "Recent notes added as editable MIDI · Undo removes them".into();
        } else {
            s.timeline.review = Some(review);
        }
    }
}
