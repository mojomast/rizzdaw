//! Slice timing as an ordinary editable MIDI take, on the document thread.
use super::{DocumentController, MAX_FRAMES};
use crate::controller::MidiNote;
use anyhow::{Context, Result, ensure};
use rizz_core::{ClipId, ConstantTempoMap, Samples, Ticks, TimeMap, TrackId, time::TICKS_PER_BAR};
use std::ops::Range;

impl DocumentController {
    /// `at` is the absolute arrangement tick of frame zero. Supply half-open
    /// stereo *frame* ranges relative to the captured region, in pad order,
    /// before any rack padding, tuning or reversal. `frames` bounds the region;
    /// the selected span includes any rest after the final pad's release.
    ///
    /// Returned starts are relative to `at` for `record_midi`. As in the
    /// sampler's default slice mapping, pad 1 is middle C. These are trigger
    /// notes only: playback uses the destination instrument.
    pub fn sampler_groove_notes(
        &self,
        at: i64,
        rate: u32,
        frames: usize,
        slices: &[Range<usize>; 16],
    ) -> Result<Vec<MidiNote>> {
        self.groove_with_span(at, rate, frames, slices)
            .map(|(notes, _)| notes)
    }

    fn groove_with_span(
        &self,
        at: i64,
        rate: u32,
        frames: usize,
        slices: &[Range<usize>; 16],
    ) -> Result<(Vec<MidiNote>, i64)> {
        ensure!(at >= 0, "Place the groove at or after the song start");
        ensure!(
            (8_000..=192_000).contains(&rate) && (16..=MAX_FRAMES).contains(&frames),
            "Choose 16–3,000,000 frames of 8–192 kHz sampler audio"
        );
        let engine = self.audio.plan.time_map();
        // sampler_pcm_job uses the installed clock. sampler_region can instead
        // supply native frames; avoid an extra rounding through engine frames.
        let map = if rate == engine.sample_rate() {
            *engine
        } else {
            ConstantTempoMap::new(engine.tempo(), rate)?
        };
        let origin = map.ticks_to_samples(Ticks(at));
        ensure!(
            map.samples_to_ticks(origin) == Ticks(at),
            "Groove start cannot be represented on the sample clock"
        );
        // Check the take limit in frames too: even a one-frame overrun can
        // otherwise round back onto record_midi's last legal tick.
        let limit = at
            .checked_add(16 * TICKS_PER_BAR)
            .context("Track too long")?;
        let last = map.ticks_to_samples(Ticks(limit)).get();
        let tick = |offset: usize| -> Result<i64> {
            let frame = origin
                .get()
                .checked_add(i64::try_from(offset)?)
                .context("Track too long")?;
            let absolute = map.samples_to_ticks(Samples(frame)).get();
            ensure!(
                frame <= last && absolute <= limit,
                "Trim the groove to 16 editable bars"
            );
            Ok(absolute)
        };

        let mut notes = Vec::with_capacity(slices.len());
        let (mut previous_frame, mut previous_tick) = (0, at);
        for (i, slice) in slices.iter().enumerate() {
            let pad = i + 1;
            ensure!(
                slice.start >= previous_frame && !slice.is_empty() && slice.end <= frames,
                "Pad {pad} needs an ordered, non-overlapping slice inside the source"
            );
            // Map both edges independently. Rounding a width or summing gaps
            // would move later pads, particularly at fractional samples/tick.
            let on = tick(slice.start)?;
            let off = tick(slice.end)?;
            ensure!(
                slice.start == previous_frame || on > previous_tick,
                "Gap before pad {pad} disappears at MIDI resolution · widen the gap"
            );
            ensure!(
                off > on,
                "Pad {pad} disappears at MIDI resolution · widen the slice"
            );
            notes.push(MidiNote {
                start: on - at,
                duration: off - on,
                key: 60 + i as u8,
                velocity: 127,
            });
            (previous_frame, previous_tick) = (slice.end, off);
        }
        // Use the same absolute clock as the note edges. Never synthesize a
        // dummy note to preserve the end of a loop or reserve its final bar.
        Ok((notes, tick(frames)? - at))
    }

    /// Commit all sixteen notes in one normal MIDI take. Clipboard paste would
    /// rebase the first attack and lose the silence before pad 1.
    pub fn record_sampler_groove(
        &mut self,
        target: TrackId,
        at: i64,
        rate: u32,
        frames: usize,
        slices: &[Range<usize>; 16],
    ) -> Result<ClipId> {
        let (notes, span) = self.groove_with_span(at, rate, frames, slices)?;
        self.record_midi_span(target, at, notes, span)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rizz_core::edit::TrimEdge;
    use std::{fs::File, sync::Arc};

    fn session() -> Result<(rizzdaw_cli::Staging, DocumentController)> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = DocumentController::create(&dir.path().join("Groove.rizz"))?;
        Ok((dir, DocumentController::open(path, true)?))
    }

    #[test]
    fn second_bar_rest_remains_part_of_the_editable_loop() -> Result<()> {
        let (_dir, mut ctl) = session()?;
        ctl.set_tempo(120.)?;
        let id = ctl.add_track("Chops")?;
        let before = ctl.project().clone();
        let slices = std::array::from_fn(|i| i * 6000..(i + 1) * 6000);
        let clip = ctl.record_sampler_groove(id, 15360, 48000, 192000, &slices)?;
        let track = ctl.project().track(id).unwrap();
        let result = track.clip(clip).unwrap();
        let grid = DocumentController::editable_midi_grid(track, result)?;
        assert_eq!(grid.notes.len(), 16);
        assert_eq!(grid.notes.last().unwrap().start, 3600);
        assert_eq!(result.start(), Ticks(15360));
        assert_eq!(result.end(), Ticks(23040), "bar six is a deliberate rest");
        assert_eq!(grid.bars, 2);
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(&before, ctl.project()));
        assert!(
            ctl.record_sampler_groove(id, 15360, 48000, 1_536_001, &slices)
                .is_err()
        );
        assert!(Arc::ptr_eq(&before, ctl.project()));
        assert!(ctl.redo()?);
        assert!(
            ctl.record_sampler_groove(id, 19200, 48000, 96000, &slices)
                .is_err()
        );
        let cold = DocumentController::open(ctl.save_copy()?, true)?;
        let owner = cold.project().track(id).unwrap();
        let restored = owner.clip(clip).unwrap();
        assert_eq!(restored.end(), Ticks(23040));
        assert_eq!(
            DocumentController::editable_midi_grid(owner, restored)?.notes,
            grid.notes
        );
        Ok(())
    }

    #[test]
    fn uneven_trimmed_stereo_selection_keeps_lead_gaps_and_editable_pad_order() -> Result<()> {
        let (dir, mut ctl) = session()?;
        let path = dir.path().join("stereo.wav");
        let pcm: Vec<_> = (0..16_000).map(|i| [i as f32 / 32_000., -0.25]).collect();
        super::super::write_pcm(File::create_new(&path)?, 32_000, &pcm)?;
        let track = ctl.project().tracks()[0].id();
        let id = ctl.import_audio(&path, track, 3840)?;
        ctl.trim_clip(id, TrimEdge::Start, 192)?;
        let selected = ctl.sampler_pcm_job(id, Some(4128..4224))?()?;
        assert_eq!((ctl.render_rate(), selected.len()), (48_000, 2400));
        assert_ne!(selected[0][0], selected[0][1]);
        let mut slices = std::array::from_fn(|i| i * 150..i * 150 + 100);
        slices[0] = 63..136;
        slices[1] = 178..302;
        slices[2] = 302..411;
        slices[15] = 2235..2400;
        let dest = ctl.add_track("Slice groove")?;
        let before = ctl.project().clone();
        let take = ctl.record_sampler_groove(dest, 4128, 48_000, selected.len(), &slices)?;
        let owner = ctl.project().track(dest).unwrap();
        let clip = owner.clip(take).unwrap();
        assert_eq!(clip.start(), Ticks(4128));
        let notes = DocumentController::editable_midi_grid(owner, clip)?.notes;
        assert_eq!(notes.len(), 16);
        for (i, note) in notes.iter().enumerate() {
            assert_eq!((note.key, note.velocity), (60 + i as u8, 127));
        }
        // 25 frames/tick. The first 73-frame width rounds to three ticks in
        // isolation, but the two absolute edges are only two ticks apart.
        let timing = |i: usize| (notes[i].start, notes[i].duration);
        assert_eq!(
            [timing(0), timing(1), timing(2), timing(15)],
            [(3, 2), (7, 5), (12, 4), (89, 7)]
        );
        let span = ctl.note_span(clip, &(0..16).collect::<Vec<_>>())?;
        assert_eq!((span.playing, span.shortened), (16, 0));
        assert_eq!(span.frames, 103_275..105_600);
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(&before, ctl.project()));
        Ok(())
    }

    #[test]
    fn native_clock_uses_absolute_phase_at_fractional_origin() -> Result<()> {
        let (_dir, mut ctl) = session()?;
        ctl.set_tempo(125.)?;
        // 22.05 native frames/tick: tick 3850 lands at 84892.5 -> 84893.
        // Frame 11 alone rounds to zero ticks, but 84904 lands at tick 3851.
        let mut slices = std::array::from_fn(|i| i * 100..i * 100 + 75);
        slices[0] = 11..44;
        let notes = ctl.sampler_groove_notes(3850, 44_100, 1600, &slices)?;
        assert_eq!((notes[0].start, notes[0].duration), (1, 1));
        assert_eq!(notes[15].start + notes[15].duration, 71);
        Ok(())
    }

    #[test]
    fn refuses_lost_intervals_bad_geometry_and_even_one_frame_over_budget() -> Result<()> {
        let (_dir, mut ctl) = session()?;
        let before = ctl.project().clone();
        let track = before.tracks()[0].id();
        let valid = std::array::from_fn(|i| i * 100..i * 100 + 75);
        for (index, range, reason) in [
            (0, 1..75, "Gap before pad 1"),
            (1, 76..175, "Gap before pad 2"),
            (15, 1500..1501, "Pad 16 disappears"),
            (2, 174..275, "non-overlapping"),
            (2, 200..200, "non-overlapping"),
            (15, 1500..usize::MAX, "inside the source"),
            (15, 1500..1_536_001, "16 editable bars"),
        ] {
            let mut slices = valid.clone();
            slices[index] = range;
            let err = ctl
                .record_sampler_groove(track, 0, 48_000, 1_536_001, &slices)
                .unwrap_err();
            assert!(err.to_string().contains(reason), "{err}");
        }
        for at in [-1, i64::MAX] {
            assert!(
                ctl.record_sampler_groove(track, at, 48_000, 1600, &valid)
                    .is_err()
            );
        }
        assert!(Arc::ptr_eq(&before, ctl.project()));
        assert!(!ctl.undo_stack().can_undo());
        Ok(())
    }
}
