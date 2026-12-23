//! Control-thread pattern preview. Commit the exact displayed notes through
//! the ordinary MIDI take path. No generator runs when a project is opened.
use crate::controller::{DocumentController, MidiNote};
use anyhow::{Result, ensure};
use manifold_pack_compose::euclidean_seq::compute_euclidean;
use rizz_core::{Clip, ClipId, Document, TrackId, time::TICKS_PER_BAR};
use std::sync::Arc;

/// Explicit musician-facing refusal when a track cannot receive live MIDI
/// pattern commits directly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetRefusal {
    MissingTrack,
    LockedTrack,
    FrozenTrack,
    StringsTrack,
    ForgePrint,
    DrumRackPrint,
    GranularPrint,
}

impl TargetRefusal {
    pub fn short(self) -> &'static str {
        match self {
            Self::MissingTrack => "Select a track",
            Self::LockedTrack => "Locked track",
            Self::FrozenTrack => "Frozen print",
            Self::StringsTrack => "Strings print",
            Self::ForgePrint => "Forge print",
            Self::DrumRackPrint => "Drum Rack print",
            Self::GranularPrint => "Granular print",
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            Self::MissingTrack => "Select a destination track.",
            Self::LockedTrack => {
                "Track is locked · Unlock it or use New variation track for independent MIDI."
            }
            Self::FrozenTrack => {
                "Frozen track is printed audio · Unfreeze to edit or use New variation track for independent MIDI."
            }
            Self::StringsTrack => {
                "Strings owns a printed score · Use the Strings step grid in Notes or New variation track for independent MIDI."
            }
            Self::ForgePrint => {
                "Forge print uses rendered audio · Use New variation track for an independent live MIDI clip."
            }
            Self::DrumRackPrint => {
                "Drum Rack uses printed PCM clips · Edit in Drums (+ Variation) or use New variation track for independent MIDI."
            }
            Self::GranularPrint => {
                "Granular print is fixed audio · Reprint in Grains or use New variation track for independent MIDI."
            }
        }
    }

    pub fn can_create_variation_track(self) -> bool {
        !matches!(self, Self::MissingTrack)
    }
}

fn clip_has_rack(clip: &Clip) -> bool {
    clip.passthrough().as_json().is_some_and(|raw| {
        serde_json::from_str::<serde_json::Value>(raw)
            .is_ok_and(|fields| fields.get("org.rizzdaw.rack").is_some())
    })
}

fn clip_is_granular_print(doc: &Document, clip: &Clip) -> bool {
    if rizz_engine::freeze::has_pattern(clip) || clip_has_rack(clip) {
        return false;
    }
    if clip.name().starts_with("Grain ") {
        return true;
    }
    doc.media().get(&clip.media()).is_some_and(|media| {
        let check = |p: &str| {
            std::path::Path::new(p)
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|name| name.starts_with("Grain "))
        };
        media.path_relative().is_some_and(check) || check(media.path_absolute())
    })
}

/// Inspect whether `target` can accept live MIDI pattern commits directly.
pub fn target_refusal(ctl: &DocumentController, target: TrackId) -> Option<TargetRefusal> {
    let doc = ctl.project();
    let Some(track) = doc.track(target) else {
        return Some(TargetRefusal::MissingTrack);
    };
    if ctl.track_locked(target).unwrap_or(true) {
        return Some(TargetRefusal::LockedTrack);
    }
    if rizz_engine::freeze::ensure_editable(track).is_err() {
        return Some(TargetRefusal::FrozenTrack);
    }
    if super::ensure_phrase_target(track).is_err() {
        return Some(TargetRefusal::StringsTrack);
    }
    if crate::controller::forge::has_forge(track)
        && !(track.native_instrument().is_some() && crate::controller::forge::live_midi(track))
    {
        return Some(TargetRefusal::ForgePrint);
    }
    if track.clips().iter().any(|c| clip_has_rack(c)) {
        return Some(TargetRefusal::DrumRackPrint);
    }
    if !crate::controller::forge::live_midi(track)
        && !track
            .clips()
            .iter()
            .any(|c| rizz_engine::freeze::has_pattern(c))
        && track.clips().iter().any(|c| clip_is_granular_print(doc, c))
    {
        return Some(TargetRefusal::GranularPrint);
    }
    None
}

/// Append an independent MIDI pattern variation at the next free bar on the
/// source clip's track using existing copy/paste operations, refusing stale
/// snapshots and printed/non-editable targets without mutating history.
pub fn append_midi_variation(
    ctl: &mut DocumentController,
    source: ClipId,
    expected_revision: u64,
    expected_doc: &Arc<Document>,
) -> Result<ClipId> {
    use anyhow::Context;
    ensure!(
        expected_revision == ctl.document_revision() && Arc::ptr_eq(expected_doc, ctl.project()),
        "Stale pattern target · Project changed, refresh before creating a variation"
    );
    ctl.ensure_midi_batch_ready()?;
    let (track_id, track, clip) = ctl
        .project()
        .tracks()
        .iter()
        .find_map(|t| t.clip(source).map(|c| (t.id(), t, c)))
        .context("Stale pattern clip · Original clip is no longer in this project")?;
    if let Some(refusal) = target_refusal(ctl, track_id) {
        anyhow::bail!("{}", refusal.detail());
    }
    ensure!(
        !clip_has_rack(clip),
        "{}",
        TargetRefusal::DrumRackPrint.detail()
    );
    ensure!(
        !clip_is_granular_print(ctl.project(), clip),
        "{}",
        TargetRefusal::GranularPrint.detail()
    );
    DocumentController::editable_midi_grid(track, clip)?;
    let end = track
        .clips()
        .iter()
        .map(|c| c.end().get())
        .max()
        .unwrap_or(0)
        .max(0);
    let at = end
        .checked_add(TICKS_PER_BAR - 1)
        .context("Track too long")?
        / TICKS_PER_BAR
        * TICKS_PER_BAR;
    let contents = ctl.copy_clip(source)?;
    ctl.paste_clip(&contents, track_id, at)
}

/// One cycle per bar. Swing is the percentage of a pair occupied by the first
/// step; an unpaired last step always ends exactly on the next bar line.
#[derive(Clone, Copy, Debug)]
pub struct Rhythm {
    pub steps: u8,
    pub pulses: u8,
    pub rotation: u8,
    pub bars: u8,
    pub swing_percent: u8,
    pub gate_percent: u8,
    pub key: u8,
    pub velocity: u8,
    pub accent: u8,
}

pub struct Take {
    original: Arc<Document>,
    revision: u64,
    target: TrackId,
    start: i64,
    notes: Vec<MidiNote>,
}

impl Take {
    #[cfg(feature = "workspace-experimental")]
    pub fn start(&self) -> i64 {
        self.start
    }

    /// Positions relative to the requested start, at 960 PPQ.
    pub fn notes(&self) -> &[MidiNote] {
        &self.notes
    }

    pub fn commit(self, ctl: &mut DocumentController) -> Result<ClipId> {
        ensure!(
            self.revision == ctl.document_revision() && Arc::ptr_eq(&self.original, ctl.project()),
            "Stale pattern target · Project changed, preview the rhythm again"
        );
        if let Some(refusal) = target_refusal(ctl, self.target) {
            anyhow::bail!("{}", refusal.detail());
        }
        ctl.record_midi(self.target, self.start, self.notes)
    }
}

impl Rhythm {
    fn validate(self) -> Result<()> {
        ensure!(
            (1..=32).contains(&self.steps)
                && (1..=self.steps).contains(&self.pulses)
                && self.rotation < self.steps
                && (1..=16).contains(&self.bars),
            "Invalid rhythm length or rotation"
        );
        ensure!(
            (50..=75).contains(&self.swing_percent)
                && (5..=95).contains(&self.gate_percent)
                && self.key <= 127
                && (1..=127).contains(&self.velocity)
                && self.accent <= 127,
            "Invalid rhythm feel or note"
        );
        Ok(())
    }

    fn ring(self) -> Result<[bool; 32]> {
        self.validate()?;
        let mut hits = [false; 32];
        compute_euclidean(
            self.steps.into(),
            self.pulses.into(),
            self.rotation.into(),
            &mut hits,
        );
        Ok(hits)
    }

    #[cfg(feature = "workspace-experimental")]
    pub fn hit_mask(self) -> Result<Vec<bool>> {
        Ok(self.ring()?[..usize::from(self.steps)].to_vec())
    }

    fn generate(self) -> Result<Vec<MidiNote>> {
        self.notes_for(&self.ring()?[..usize::from(self.steps)], &[])
    }

    // Rhythm has already been validated. An edited ring supplies the final
    // rotated mask; regenerating from pulse count would destroy manual hits.
    fn notes_for(self, hits: &[bool], arp: &[Option<i8>]) -> Result<Vec<MidiNote>> {
        ensure!(
            hits.len() == usize::from(self.steps) && arp.len() <= hits.len(),
            "Invalid step lane"
        );
        ensure!(hits.iter().any(|&hit| hit), "Enable a step to preview");
        ensure!(
            arp.iter()
                .flatten()
                .all(|&offset| (-24..=24).contains(&offset)
                    && (0..=127).contains(&(i16::from(self.key) + i16::from(offset)))),
            "Invalid MIDI offset"
        );
        let steps = i64::from(self.steps);
        // Each boundary is measured from the bar origin to prevent drift for
        // divisions that do not divide PPQ (e.g. seven and eleven).
        let edge = |step: i64| {
            let straight = |i: i64| i * TICKS_PER_BAR / steps;
            if step % 2 == 0 || step == steps {
                return straight(step);
            }
            let a = straight(step - 1);
            a + (straight(step + 1) - a) * i64::from(self.swing_percent) / 100
        };
        let mut notes =
            Vec::with_capacity(hits.iter().filter(|&&hit| hit).count() * usize::from(self.bars));
        for bar in 0..i64::from(self.bars) {
            for step in 0..steps {
                if !hits[step as usize] {
                    continue;
                }
                let t = edge(step);
                let offset = arp.get(step as usize).copied().flatten().unwrap_or(0);
                notes.push(MidiNote {
                    start: bar * TICKS_PER_BAR + t,
                    duration: ((edge(step + 1) - t) * i64::from(self.gate_percent) / 100).max(1),
                    key: (i16::from(self.key) + i16::from(offset)) as u8,
                    velocity: if step == 0 {
                        self.velocity.saturating_add(self.accent).min(127)
                    } else {
                        self.velocity
                    },
                });
            }
        }
        Ok(notes)
    }

    pub fn preview(self, ctl: &DocumentController, target: TrackId, start: i64) -> Result<Take> {
        self.take(ctl, target, start, self.generate()?)
    }

    /// A lone empty live starter can accept this take through `record_midi`.
    /// Otherwise reserve a fresh bar after *all* material, including audio and
    /// any empty clips on a populated track. Never guess from the selection.
    #[cfg(feature = "workspace-experimental")]
    pub fn preview_append(
        self,
        ctl: &DocumentController,
        target: TrackId,
        hits: &[bool],
        arp: &[Option<i8>],
    ) -> Result<Take> {
        use anyhow::Context;
        self.validate()?;
        ctl.ensure_midi_batch_ready()?;
        if let Some(refusal) = target_refusal(ctl, target) {
            anyhow::bail!("{}", refusal.detail());
        }
        let track = ctl.project().track(target).context("Select a track")?;
        let clips = track.clips();
        let starter = matches!(clips, [clip] if clip.start().get() == 0
            && clip.source_offset().get() == 0
            && clip.end().get() >= i64::from(self.bars) * TICKS_PER_BAR
            && crate::controller::forge::live_midi(track)
            && DocumentController::editable_midi_grid(track, clip)
                .is_ok_and(|grid| grid.notes.is_empty() && grid.bars >= i64::from(self.bars)));
        let start = if starter {
            0
        } else {
            let end = clips
                .iter()
                .map(|c| c.end().get())
                .max()
                .unwrap_or(0)
                .max(0);
            end.checked_add(TICKS_PER_BAR - 1)
                .context("Track too long")?
                / TICKS_PER_BAR
                * TICKS_PER_BAR
        };
        self.take(ctl, target, start, self.notes_for(hits, arp)?)
    }

    fn take(
        self,
        ctl: &DocumentController,
        target: TrackId,
        start: i64,
        notes: Vec<MidiNote>,
    ) -> Result<Take> {
        if let Some(refusal) = target_refusal(ctl, target) {
            anyhow::bail!("{}", refusal.detail());
        }
        ensure!(
            start >= 0
                && start
                    .checked_add(i64::from(self.bars) * TICKS_PER_BAR)
                    .is_some(),
            "Invalid rhythm destination"
        );
        Ok(Take {
            original: ctl.project().clone(),
            revision: ctl.document_revision(),
            target,
            start,
            notes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const BEAT: Rhythm = Rhythm {
        steps: 8,
        pulses: 3,
        rotation: 1,
        bars: 1,
        swing_percent: 60,
        gate_percent: 50,
        key: 48,
        velocity: 96,
        accent: 20,
    };

    #[test]
    fn downbeat_rotation_swing_and_odd_cycle_are_bounded() -> Result<()> {
        let notes = BEAT.generate()?;
        // E(3,8), rotated one step, hits steps 0, 3 and 6. A swung pair is 576+384 ticks.
        assert_eq!(
            notes
                .iter()
                .map(|n| (n.start, n.duration, n.velocity))
                .collect::<Vec<_>>(),
            [(0, 288, 116), (1536, 192, 96), (2880, 288, 96)]
        );
        let odd = Rhythm {
            steps: 7,
            pulses: 7,
            bars: 16,
            ..BEAT
        }
        .generate()?;
        assert_eq!(odd.len(), 112);
        assert_eq!(odd[105].start, 15 * 3840);
        assert!(
            odd.windows(2)
                .all(|p| p[0].start + p[0].duration <= p[1].start)
        );
        assert!(odd[111].start + odd[111].duration <= 16 * 3840);
        assert!(Rhythm { pulses: 9, ..BEAT }.generate().is_err());
        Ok(())
    }

    #[test]
    fn strings_cannot_preview_an_uncommittable_generic_take() -> Result<()> {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = DocumentController::create(&folder.path().join("Strings.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let blank = ctl.project().clone();
        let id = ctl.add_manifold_track(&blank)?;
        let before = ctl.project().clone();
        assert!(BEAT.preview(&ctl, id, 0).is_err());
        #[cfg(feature = "workspace-experimental")]
        assert!(
            BEAT.preview_append(&ctl, id, &BEAT.hit_mask()?, &[])
                .is_err()
        );
        assert!(Arc::ptr_eq(&before, ctl.project()));
        Ok(())
    }

    #[test]
    fn take_is_editable_undoable_and_never_replaces_an_edit() -> Result<()> {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = DocumentController::create(&folder.path().join("Rhythm.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let id = ctl.add_forge_track("Gold Finch")?;
        let stale = BEAT.preview(&ctl, id, 0)?;
        let clip_id = BEAT.preview(&ctl, id, 0)?.commit(&mut ctl)?;
        let clip = ctl.project().track(id).unwrap().clips()[0].clone();
        assert_eq!(clip.id(), clip_id);
        assert_eq!(
            DocumentController::midi_grid(&clip)?.notes,
            BEAT.generate()?
        );
        assert!(stale.commit(&mut ctl).is_err());
        assert!(BEAT.preview(&ctl, id, 0)?.commit(&mut ctl).is_err());
        assert!(ctl.undo()?);
        assert!(
            DocumentController::midi_grid(&ctl.project().track(id).unwrap().clips()[0])?
                .notes
                .is_empty()
        );
        assert!(ctl.redo()?);
        let clip = ctl.project().track(id).unwrap().clips()[0].clone();
        ctl.set_note_velocity(&clip, 1, 77)?;
        let saved = folder.path().join("Edited.rizz");
        ctl.save_as(&saved)?;
        drop(ctl);
        let reopened = DocumentController::open(saved, true)?;
        let clip = &reopened.project().track(id).unwrap().clips()[0];
        assert_eq!(DocumentController::midi_grid(clip)?.notes[1].velocity, 77);
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn edited_mask_reuses_only_empty_starter_then_appends_exact_take() -> Result<()> {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = DocumentController::create(&folder.path().join("Mask.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let id = ctl.add_forge_track("Gold Finch")?;
        let mut mask = BEAT.hit_mask()?;
        assert_eq!(mask, [true, false, false, true, false, false, true, false]);
        assert!(BEAT.preview_append(&ctl, id, &mask[..7], &[]).is_err());
        assert!(BEAT.preview_append(&ctl, id, &[false; 8], &[]).is_err());
        assert!(BEAT.preview_append(&ctl, id, &mask, &[Some(25)]).is_err());
        let first = BEAT.preview_append(&ctl, id, &mask, &[])?;
        assert_eq!(first.start(), 0);
        let starter = ctl.project().track(id).unwrap().clips()[0].clone();
        assert_eq!(first.commit(&mut ctl)?, starter.id());
        let original = ctl.project().clone();
        let depth = ctl.undo_stack().undo_len();
        mask[1] = true;
        mask[3] = false;
        let next = BEAT.preview_append(&ctl, id, &mask, &[None, Some(7)])?;
        assert_eq!(next.start(), starter.end().get());
        assert_eq!(
            next.notes()
                .iter()
                .map(|n| (n.start, n.duration, n.key, n.velocity))
                .collect::<Vec<_>>(),
            [(0, 288, 48, 116), (576, 192, 55, 96), (2880, 288, 48, 96)]
        );
        let expected = next.notes().to_vec();
        let placed = next.commit(&mut ctl)?;
        let clips = ctl.project().track(id).unwrap().clips();
        assert_eq!(clips.len(), 2);
        assert_eq!(
            DocumentController::midi_grid(&clips[0])?.notes,
            BEAT.generate()?
        );
        assert_eq!(clips[1].id(), placed);
        assert_eq!(clips[1].start(), starter.end());
        assert_eq!(DocumentController::midi_grid(&clips[1])?.notes, expected);
        assert_eq!(ctl.undo_stack().undo_len(), depth + 1);
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(&original, ctl.project()));
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn preview_refuses_foreign_controller_and_edit_undo_with_same_snapshot() -> Result<()> {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = DocumentController::create(&folder.path().join("Source.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let id = ctl.add_forge_track("Gold Finch")?;
        let saved = folder.path().join("Ready.rizz");
        ctl.save_as(&saved)?;
        drop(ctl);
        let mut a = DocumentController::open(&saved, true)?;
        let mut b = DocumentController::open(&saved, true)?;
        let mask = BEAT.hit_mask()?;
        assert_eq!(a.document_revision(), b.document_revision());
        let foreign = BEAT.preview_append(&a, id, &mask, &[])?;
        let before = b.project().clone();
        assert!(foreign.commit(&mut b).is_err());
        assert!(Arc::ptr_eq(&before, b.project()));
        let stale = BEAT.preview_append(&a, id, &mask, &[])?;
        let before = a.project().clone();
        a.set_pan(id, 0.25)?;
        assert!(a.undo()?);
        assert!(Arc::ptr_eq(&before, a.project()));
        assert!(stale.commit(&mut a).is_err());
        assert!(Arc::ptr_eq(&before, a.project()));
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn p8_printed_and_stale_targets_refuse_and_preserve_arc_revision_and_redo() -> Result<()> {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = DocumentController::create(&folder.path().join("P8Refusal.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let frozen_track = ctl.project().tracks()[0].id();
        ctl.append_midi(frozen_track)?;
        let frozen_clip_obj = ctl.project().track(frozen_track).unwrap().clips()[0].clone();
        ctl.add_note(&frozen_clip_obj, 0, 60, 120)?;
        ctl.freeze_track(frozen_track)?;
        let frozen_clip = ctl.project().track(frozen_track).unwrap().clips()[0].id();

        let live = ctl.add_forge_track("Gold Finch")?;
        let mask = BEAT.hit_mask()?;
        let orig_clip = BEAT
            .preview_append(&ctl, live, &mask, &[])?
            .commit(&mut ctl)?;

        let drum_clip = ctl.add_drum_track()?;
        let drum_track = ctl
            .project()
            .tracks()
            .iter()
            .find(|t| t.clip(drum_clip).is_some())
            .unwrap()
            .id();

        let blank = ctl.project().clone();
        let strings_track = ctl.add_manifold_track(&blank)?;

        let locked_track = ctl.add_forge_track("Gold Finch")?;
        let locked_clip = BEAT
            .preview_append(&ctl, locked_track, &mask, &[])?
            .commit(&mut ctl)?;
        ctl.set_track_locked(locked_track, true)?;

        // Establish a non-empty redo stack before testing refusals.
        let stale_take = BEAT.preview_append(&ctl, live, &mask, &[])?;
        let stale_doc = ctl.project().clone();
        let stale_rev = ctl.document_revision();
        ctl.set_pan(live, 0.2)?;
        assert!(ctl.undo()?);
        assert!(ctl.undo_stack().redo_len() > 0);

        let before_doc = ctl.project().clone();
        let before_rev = ctl.document_revision();
        let before_undo = ctl.undo_stack().undo_len();
        let before_redo = ctl.undo_stack().redo_len();
        let assert_unchanged = |ctl: &DocumentController| {
            assert!(Arc::ptr_eq(&before_doc, ctl.project()));
            assert_eq!(ctl.document_revision(), before_rev);
            assert_eq!(ctl.undo_stack().undo_len(), before_undo);
            assert_eq!(ctl.undo_stack().redo_len(), before_redo);
        };

        // Printed Drum Rack target
        assert_eq!(
            target_refusal(&ctl, drum_track),
            Some(TargetRefusal::DrumRackPrint)
        );
        let err = BEAT
            .preview_append(&ctl, drum_track, &mask, &[])
            .err()
            .unwrap();
        assert!(err.to_string().contains("Drum Rack"));
        assert!(append_midi_variation(&mut ctl, drum_clip, before_rev, &before_doc).is_err());
        assert_unchanged(&ctl);

        // Printed Strings target
        assert_eq!(
            target_refusal(&ctl, strings_track),
            Some(TargetRefusal::StringsTrack)
        );
        let err = BEAT
            .preview_append(&ctl, strings_track, &mask, &[])
            .err()
            .unwrap();
        assert!(err.to_string().contains("Strings"));
        assert_unchanged(&ctl);

        // Frozen printed track
        assert_eq!(
            target_refusal(&ctl, frozen_track),
            Some(TargetRefusal::FrozenTrack)
        );
        let err = BEAT
            .preview_append(&ctl, frozen_track, &mask, &[])
            .err()
            .unwrap();
        assert!(err.to_string().contains("Frozen"));
        assert!(append_midi_variation(&mut ctl, frozen_clip, before_rev, &before_doc).is_err());
        assert_unchanged(&ctl);

        // Locked track
        assert_eq!(
            target_refusal(&ctl, locked_track),
            Some(TargetRefusal::LockedTrack)
        );
        let err = BEAT
            .preview_append(&ctl, locked_track, &mask, &[])
            .err()
            .unwrap();
        assert!(err.to_string().contains("locked"));
        assert!(append_midi_variation(&mut ctl, locked_clip, before_rev, &before_doc).is_err());
        assert_unchanged(&ctl);

        // Stale take commit and stale variation copy (edit+undo restored Arc, but revision advanced)
        let err = stale_take.commit(&mut ctl).err().unwrap();
        assert!(err.to_string().contains("Stale pattern target"));
        assert_unchanged(&ctl);

        let err = append_midi_variation(&mut ctl, orig_clip, stale_rev, &stale_doc)
            .err()
            .unwrap();
        assert!(err.to_string().contains("Stale pattern target"));
        assert_unchanged(&ctl);

        // Missing/removed clip ID
        let err = append_midi_variation(&mut ctl, ClipId::new(), before_rev, &before_doc)
            .err()
            .unwrap();
        assert!(err.to_string().contains("Stale pattern clip"));
        assert_unchanged(&ctl);

        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn p8_independent_variation_note_comparison_recommit_undo_redo_and_cold_reopen() -> Result<()> {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = DocumentController::create(&folder.path().join("P8Variation.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let track = ctl.add_forge_track("Gold Finch")?;
        let mut mask = BEAT.hit_mask()?;

        // Original pattern at bar 1
        let orig_id = BEAT
            .preview_append(&ctl, track, &mask, &[])?
            .commit(&mut ctl)?;
        let orig_notes = DocumentController::midi_grid(
            ctl.project().track(track).unwrap().clip(orig_id).unwrap(),
        )?
        .notes;
        assert_eq!(orig_notes, BEAT.generate()?);

        // Independent copy variation at bar 2 via append_midi_variation
        let before_copy = ctl.project().clone();
        let depth = ctl.undo_stack().undo_len();
        let rev = ctl.document_revision();
        let copy_id = append_midi_variation(&mut ctl, orig_id, rev, &before_copy)?;
        assert_ne!(copy_id, orig_id);
        assert_eq!(ctl.undo_stack().undo_len(), depth + 1);
        let copy_clip = ctl
            .project()
            .track(track)
            .unwrap()
            .clip(copy_id)
            .unwrap()
            .clone();
        assert_eq!(copy_clip.start().get(), 4 * TICKS_PER_BAR);
        assert_eq!(DocumentController::midi_grid(&copy_clip)?.notes, orig_notes);

        // Edit the copied variation: original clip and its metadata must stay untouched
        ctl.set_note_velocity(&copy_clip, 0, 61)?;
        let edited_copy_notes = DocumentController::midi_grid(
            ctl.project().track(track).unwrap().clip(copy_id).unwrap(),
        )?
        .notes;
        assert_eq!(edited_copy_notes[0].velocity, 61);
        assert_eq!(
            DocumentController::midi_grid(
                ctl.project().track(track).unwrap().clip(orig_id).unwrap()
            )?
            .notes,
            orig_notes
        );

        // Re-commit a newly edited Euclidean + arp draft at bar 3
        mask[1] = true;
        mask[6] = false;
        let arp = [None, Some(7), None, Some(12), None, None, None, None];
        let before_recommit = ctl.project().clone();
        let recommit_depth = ctl.undo_stack().undo_len();
        let take = BEAT.preview_append(&ctl, track, &mask, &arp)?;
        assert_eq!(take.start(), 8 * TICKS_PER_BAR);
        let expected_recommit = take.notes().to_vec();
        let recommit_id = take.commit(&mut ctl)?;
        assert_ne!(recommit_id, orig_id);
        assert_ne!(recommit_id, copy_id);
        assert_eq!(ctl.undo_stack().undo_len(), recommit_depth + 1);

        // One undo removes the re-committed variation and restores exact Arc; redo restores it
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(&before_recommit, ctl.project()));
        assert!(
            ctl.project()
                .track(track)
                .unwrap()
                .clip(recommit_id)
                .is_none()
        );
        assert!(ctl.redo()?);
        assert_eq!(
            DocumentController::midi_grid(
                ctl.project()
                    .track(track)
                    .unwrap()
                    .clip(recommit_id)
                    .unwrap()
            )?
            .notes,
            expected_recommit
        );

        // Cold reopen via save_copy: all 3 clips keep distinct identity & exact notes
        let cold_path = ctl.save_copy()?;
        drop(ctl);
        let reopened = DocumentController::open(&cold_path, true)?;
        let clips = reopened.project().track(track).unwrap().clips();
        assert_eq!(clips.len(), 3);
        assert_eq!(clips[0].id(), orig_id);
        assert_eq!(clips[1].id(), copy_id);
        assert_eq!(clips[2].id(), recommit_id);
        assert_eq!(DocumentController::midi_grid(&clips[0])?.notes, orig_notes);
        assert_eq!(
            DocumentController::midi_grid(&clips[1])?.notes,
            edited_copy_notes
        );
        assert_eq!(
            DocumentController::midi_grid(&clips[2])?.notes,
            expected_recommit
        );
        Ok(())
    }

    #[cfg(feature = "workspace-experimental")]
    #[test]
    fn p8_production_render_proves_original_vs_variation_without_retargeting() -> Result<()> {
        use crate::controller::export::{WavDepth, WavRange};

        fn wav_stats(bytes: &[u8]) -> (f32, f32) {
            // Standard 44-byte PCM16 WAV header followed by interleaved i16 samples.
            let data = &bytes[44..];
            let mut peak = 0.0_f32;
            let mut sum_sq = 0.0_f64;
            let mut count = 0usize;
            for &[lo, hi] in data.as_chunks::<2>().0 {
                let s = i16::from_le_bytes([lo, hi]) as f32 / 32768.0;
                peak = peak.max(s.abs());
                sum_sq += f64::from(s) * f64::from(s);
                count += 1;
            }
            let rms = if count > 0 {
                (sum_sq / count as f64).sqrt() as f32
            } else {
                0.0
            };
            (peak, rms)
        }

        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = DocumentController::create(&folder.path().join("P8Render.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let track = ctl.add_forge_track("Gold Finch")?;
        let mut mask = BEAT.hit_mask()?;

        // Commit original pattern at bar 1 and render bar 1 before any variation exists
        BEAT.preview_append(&ctl, track, &mask, &[])?
            .commit(&mut ctl)?;
        let bar1 = WavRange::Ticks(0, TICKS_PER_BAR);
        let orig_before_path = folder.path().join("orig_before.wav");
        ctl.export_wav_to(&orig_before_path, bar1, WavDepth::Pcm16)?;
        let orig_before = std::fs::read(&orig_before_path)?;

        // Commit an edited independent variation at the next free bar (bar 5, different rhythm + arp)
        mask[1] = true;
        mask[3] = false;
        let arp = [Some(7), Some(12), None, None, None, None, Some(5), None];
        let var_take = BEAT.preview_append(&ctl, track, &mask, &arp)?;
        let var_start = var_take.start();
        assert_eq!(var_start, 4 * TICKS_PER_BAR);
        var_take.commit(&mut ctl)?;
        let var_range = WavRange::Ticks(var_start, var_start + TICKS_PER_BAR);

        let orig_after_path = folder.path().join("orig_after.wav");
        let var_path = folder.path().join("variation.wav");
        ctl.export_wav_to(&orig_after_path, bar1, WavDepth::Pcm16)?;
        ctl.export_wav_to(&var_path, var_range, WavDepth::Pcm16)?;
        let orig_after = std::fs::read(&orig_after_path)?;
        let var_bytes = std::fs::read(&var_path)?;

        // Cold reopen via save_copy and render both bars again
        let cold_proj = ctl.save_copy()?;
        drop(ctl);
        let reopened = DocumentController::open(&cold_proj, true)?;
        let cold_orig_path = folder.path().join("cold_orig.wav");
        let cold_var_path = folder.path().join("cold_var.wav");
        reopened.export_wav_to(&cold_orig_path, bar1, WavDepth::Pcm16)?;
        reopened.export_wav_to(&cold_var_path, var_range, WavDepth::Pcm16)?;
        let cold_orig = std::fs::read(&cold_orig_path)?;
        let cold_var = std::fs::read(&cold_var_path)?;

        let (orig_peak, orig_rms) = wav_stats(&orig_before);
        let (var_peak, var_rms) = wav_stats(&var_bytes);
        let orig_hash = blake3::hash(&orig_before);
        let var_hash = blake3::hash(&var_bytes);
        eprintln!(
            "P8_RENDER orig_bytes={} orig_blake3={} orig_peak={:.5} orig_rms={:.5} var_bytes={} var_blake3={} var_peak={:.5} var_rms={:.5}",
            orig_before.len(),
            orig_hash,
            orig_peak,
            orig_rms,
            var_bytes.len(),
            var_hash,
            var_peak,
            var_rms
        );

        // Original bar 1 is bit-exact before variation, after variation, and after cold reopen
        assert_eq!(orig_before, orig_after);
        assert_eq!(orig_before, cold_orig);
        // Variation bar 2 is bit-exact across cold reopen and genuinely differs from original
        assert_eq!(var_bytes, cold_var);
        assert_ne!(orig_before, var_bytes);
        // Both bars rendered real non-silent audio
        assert!(orig_peak > 0.01 && orig_rms > 0.001);
        assert!(var_peak > 0.01 && var_rms > 0.001);
        Ok(())
    }
}
