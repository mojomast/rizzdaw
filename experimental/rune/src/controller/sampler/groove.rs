//! Slice timing as an ordinary editable MIDI take, on the document thread.
//! Preview is an explicit, isolated A5 render. No kit is inferred from a
//! pattern, saved with it, or installed on its destination track.
use super::{
    DocumentController, MAX_FRAMES,
    bank::{SliceBank, admission::BankDraft},
};
use crate::controller::MidiNote;
use anyhow::{Context, Result, ensure};
use rizz_core::{ClipId, ConstantTempoMap, Samples, Ticks, TimeMap, TrackId, time::TICKS_PER_BAR};
use std::ops::Range;

mod preview;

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
        self.groove_with_span(at, rate, frames, (60..=75).zip(slices.iter().cloned()))
            .map(|(notes, _)| notes)
    }

    /// For cuts made directly in resident frames.
    pub fn sampler_bank_groove_notes(&self, at: i64, bank: &SliceBank) -> Result<Vec<MidiNote>> {
        self.bank_groove_with_span(at, bank).map(|(notes, _)| notes)
    }

    fn bank_groove_with_span(&self, at: i64, bank: &SliceBank) -> Result<(Vec<MidiNote>, i64)> {
        ensure!(
            bank.rate() == self.render_rate(),
            "Rebuild the sampler bank"
        );
        self.groove_with_span(at, bank.rate(), bank.frames(), bank.pads())
    }

    /// Place resident pad triggers in one undo step. The take keeps its
    /// destination instrument; this operation adds no source audio or routing.
    pub fn record_sampler_bank_groove(
        &mut self,
        target: TrackId,
        at: i64,
        bank: &SliceBank,
    ) -> Result<ClipId> {
        let (notes, span) = self.bank_groove_with_span(at, bank)?;
        self.record_midi_span(target, at, notes, span)
    }

    /// Use the draft and bank returned by its latest successful `admit`.
    /// A5 validates both PCM endpoints and the sparse projection. Keep the
    /// native cuts for MIDI so a rounded resident edge cannot move a tick.
    /// This note projection alone does not encode a trailing rest.
    pub fn sampler_native_bank_groove_notes(
        &self,
        at: i64,
        bank: &SliceBank,
        draft: &BankDraft,
    ) -> Result<Vec<MidiNote>> {
        let (resident, projected) = draft.project(self)?;
        ensure!(
            bank.rate() == self.render_rate()
                && bank.frames() == resident.len()
                && bank.ranges() == projected
                && draft
                    .slices()
                    .all(|(key, slice)| bank.slice_id(key) == Some(slice.id)),
            "Sampler bank no longer matches the draft · rebuild the bank"
        );
        // Equal ranges and stable IDs can survive deselection and re-admission.
        draft.check_admitted(self, bank)?;
        let source = draft.source();
        let origin = source.region.start;
        let native = draft
            .slices()
            .map(|(key, slice)| (key, slice.range.start - origin..slice.range.end - origin));
        self.groove_with_span(at, source.native_rate, source.region.len(), native)
            .map(|(notes, _)| notes)
    }

    fn groove_with_span(
        &self,
        at: i64,
        rate: u32,
        frames: usize,
        pads: impl IntoIterator<Item = (u8, Range<usize>)>,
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
            // Native time may still be representable when the destination
            // sample clock has saturated. Match the MIDI placement limit.
            let scheduled = engine.ticks_to_samples(Ticks(absolute));
            ensure!(
                absolute >= at
                    && scheduled.get() < i64::MAX / 2
                    && engine.samples_to_ticks(scheduled) == Ticks(absolute),
                "Groove edge cannot be represented on the engine clock"
            );
            Ok(absolute)
        };

        let mut notes = Vec::with_capacity(16);
        let (mut previous_frame, mut previous_tick) = (0, at);
        for (key, slice) in pads {
            let pad = key - 60 + 1;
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
                key,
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
        let (notes, span) =
            self.groove_with_span(at, rate, frames, (60..=75).zip(slices.iter().cloned()))?;
        self.record_midi_span(target, at, notes, span)
    }
}

#[cfg(test)]
mod tests {
    mod reconstruction;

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

    const BAR_FIVE: i64 = 15_360;

    fn uneven_slices() -> [Range<usize>; 16] {
        // The inline editor shares 17 native-frame cuts across 16 pads.
        let cuts = [
            132, 3158, 8241, 11192, 16075, 19801, 23582, 28726, 31874, 35342, 40021, 45142, 48972,
            52395, 56690, 60902, 63795,
        ];
        std::array::from_fn(|i| cuts[i]..cuts[i + 1])
    }

    #[test]
    fn bar_five_stereo_cuts_keep_editable_edges_through_redo_and_cold_reopen() -> Result<()> {
        let (dir, mut ctl) = session()?;
        let track = ctl.project().tracks()[0].id();
        let target = ctl.add_live_forge_track("Ballast")?;
        let (source, take, backing) = {
            let path = dir.path().join("uneven.wav");
            let slices = uneven_slices();
            let mut pcm = vec![[0.; 2]; 72_000];
            for (i, slice) in slices.iter().enumerate() {
                pcm[4800 + slice.start] = [(i + 1) as f32 / 32., -0.75];
            }
            super::super::write_pcm(File::create_new(&path)?, 32_000, &pcm)?;
            let source = ctl.import_audio(&path, track, 0)?;
            ctl.trim_clip(source, TrimEdge::Start, 192)?;
            let (audio, region) = ctl.sampler_selection(source, Some(288..4128))?;
            assert_eq!(region, 4800..68_800);
            assert_eq!((audio.sample_rate(), ctl.render_rate()), (32_000, 48_000));
            for slice in &slices {
                let j = region.start + slice.start;
                assert_eq!([audio.channel(0)[j], audio.channel(1)[j]], pcm[j]);
            }

            let before = ctl.project().clone();
            let take = ctl.record_sampler_groove(
                target,
                BAR_FIVE,
                audio.sample_rate(),
                region.len(),
                &slices,
            )?;
            let recorded = ctl.project().clone();
            let backing = recorded.track(target).unwrap().clip(take).unwrap().media();
            assert!(ctl.undo()?);
            assert!(Arc::ptr_eq(&before, ctl.project()));
            assert!(ctl.redo()?);
            assert!(Arc::ptr_eq(&recorded, ctl.project()));
            (source, take, backing)
        };

        let check = |ctl: &DocumentController| -> Result<Arc<rizz_core::Clip>> {
            let original = ctl.project().track(track).unwrap().clip(source).unwrap();
            assert_eq!(original.source_offset(), Samples(3200));
            assert_ne!(original.media(), backing);
            let owner = ctl.project().track(target).unwrap();
            let clip = owner.clip(take).unwrap();
            let sources = ctl.forge_midi_sources(target)?;
            assert_eq!(sources.len(), 1);
            assert!(Arc::ptr_eq(&sources[0], clip));
            assert_eq!(clip.media(), backing);
            assert_eq!((clip.start(), clip.end()), (Ticks(BAR_FIVE), Ticks(19_200)));
            let grid = DocumentController::editable_midi_grid(owner, clip)?;
            assert_eq!((grid.bars, grid.notes.len()), (1, 16));
            // 120 BPM: round each native edge at 3/50 tick per frame.
            // Frame 16075 is a half-tick tie. The outer cuts leave silence.
            let ticks = [
                8, 189, 494, 672, 965, 1188, 1415, 1724, 1912, 2121, 2401, 2709, 2938, 3144, 3401,
                3654, 3828,
            ];
            for (i, note) in grid.notes.iter().enumerate() {
                let (on, off) = (ticks[i], ticks[i + 1]);
                assert_eq!((note.key, note.velocity), (60 + i as u8, 127));
                assert_eq!((note.start, note.duration), (on, off - on));
                let span = ctl.note_span(clip, &[i])?;
                assert_eq!((span.playing, span.shortened), (1, 0));
                assert_eq!(span.ticks, BAR_FIVE + on..BAR_FIVE + off);
                assert_eq!(span.frames, 384_000 + on * 25..384_000 + off * 25);
            }
            Ok(clip.clone())
        };
        check(&ctl)?;
        let saved = dir.path().join("Bar five.rizz");
        ctl.save_as(&saved)?;
        drop(ctl);
        let mut reopened = DocumentController::open(saved, true)?;
        assert!(!reopened.undo_stack().can_undo());
        let clip = check(&reopened)?;
        reopened.resize_note(&clip, 15, 100)?;
        let edited = reopened
            .project()
            .track(target)
            .unwrap()
            .clip(take)
            .unwrap();
        assert_eq!(edited.media(), backing);
        assert_eq!(reopened.note_span(edited, &[15])?.frames, 475_350..477_850);
        assert!(reopened.undo()?);
        check(&reopened)?;
        Ok(())
    }

    #[test]
    fn bar_five_silent_tail_still_blocks_overlap_without_losing_redo() -> Result<()> {
        let (_dir, mut ctl) = session()?;
        let target = ctl.add_live_forge_track("Ballast")?;
        let slices = uneven_slices();
        let record = |ctl: &mut DocumentController, at| {
            ctl.record_sampler_groove(target, at, 32_000, 64_000, &slices)
        };
        record(&mut ctl, BAR_FIVE)?;
        let first = ctl.project().clone();
        record(&mut ctl, 19_200)?;
        let both = ctl.project().clone();
        assert!(ctl.undo()?);
        let revision = ctl.document_revision();
        // The populated take cannot be reused as an empty starter, and even
        // its silent final tick belongs to the clip until bar six.
        for at in [BAR_FIVE, 19_199] {
            let err = record(&mut ctl, at).unwrap_err();
            assert!(err.to_string().contains("already occupies"), "{err}");
            assert!(Arc::ptr_eq(&first, ctl.project()));
            assert_eq!(ctl.document_revision(), revision);
        }
        assert!(ctl.redo()?);
        assert!(Arc::ptr_eq(&both, ctl.project()));
        Ok(())
    }
}
