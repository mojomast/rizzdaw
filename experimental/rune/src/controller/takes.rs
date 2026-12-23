//! Alternate MIDI take comparison. Candidates derive from the untouched source
//! clip snapshot; audition renders a speculative document without touching
//! the controller document or history; Apply publishes one reviewed candidate
//! through the ordinary note-edit path as a single undo entry.

use super::DocumentController;
use super::notes::Note;
use anyhow::{Context, Result, ensure};
use rizz_core::time::TICKS_PER_BAR as BAR;
use rizz_core::{Clip, ClipId, Document, TimeMap};
use rizz_engine::music::pattern::MAX_NOTES;
use rizz_media::DecodedBuffer;
use std::sync::Arc;

/// The three deterministic alternates offered for a selected MIDI take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TakeVariant {
    /// Move every attack by half a grid step, later when it fits, else earlier.
    Groove,
    /// Fold every pitch by one octave: up when it fits, otherwise down.
    Octave,
    /// Keep whole even-numbered attacks and drop the odd-numbered attacks.
    Thin,
}

impl TakeVariant {
    pub const ALL: [Self; 3] = [Self::Groove, Self::Octave, Self::Thin];

    pub fn label(self) -> &'static str {
        match self {
            Self::Groove => "Groove · half step",
            Self::Octave => "Octave · fold",
            Self::Thin => "Thin · drop off-beats",
        }
    }

    pub fn index(self) -> usize {
        match self {
            Self::Groove => 0,
            Self::Octave => 1,
            Self::Thin => 2,
        }
    }
}

type Candidate = std::result::Result<Vec<Note>, String>;

/// A snapshot-checked comparison of three alternates for one MIDI clip.
/// `original` and `revision` are the stale-source guard; nothing is written
/// until [`DocumentController::apply_alternate_take`].
#[derive(Clone)]
pub struct TakeComparison {
    original: Arc<Document>,
    revision: u64,
    source: Arc<Clip>,
    choices: [Candidate; 3],
    active: Option<TakeVariant>,
}

impl TakeComparison {
    pub fn labels(&self) -> [&'static str; 3] {
        TakeVariant::ALL.map(TakeVariant::label)
    }

    pub fn active(&self) -> Option<TakeVariant> {
        self.active
    }

    pub fn source_id(&self) -> ClipId {
        self.source.id()
    }

    pub fn matches(&self, doc: &Arc<Document>, revision: u64) -> bool {
        self.revision == revision && Arc::ptr_eq(&self.original, doc)
    }

    pub fn notes(&self, variant: TakeVariant) -> Option<&[Note]> {
        self.choices[variant.index()].as_deref().ok()
    }

    pub fn reason(&self, variant: TakeVariant) -> Option<&str> {
        self.choices[variant.index()]
            .as_ref()
            .err()
            .map(String::as_str)
    }

    /// Select an offered alternate. Unavailable or identical choices refuse
    /// without changing the active choice.
    pub fn choose(&mut self, variant: TakeVariant) -> Result<()> {
        if let std::result::Result::Err(reason) = &self.choices[variant.index()] {
            anyhow::bail!("{reason}");
        }
        self.active = Some(variant);
        Ok(())
    }
}

fn fits(note: Note, length: i64) -> bool {
    (0..length).contains(&note.start)
        && (1..=length - note.start).contains(&note.duration)
        && note.key <= 127
        && (1..=127).contains(&note.velocity)
}

fn canonical(notes: &[Note]) -> Vec<Note> {
    let mut out = notes.to_vec();
    out.sort_unstable_by_key(|note| (note.start, note.key, note.duration, note.velocity));
    out
}

fn validate(notes: &[Note], length: i64) -> std::result::Result<(), String> {
    if notes.is_empty() {
        return Err("Alternate take has no notes".into());
    }
    if notes.len() > MAX_NOTES {
        return Err("Alternate take is too large".into());
    }
    if notes.iter().any(|note| !fits(*note, length)) {
        return Err("Alternate take does not fit inside the clip".into());
    }
    Ok(())
}

fn groove(notes: &[Note], length: i64, step: i64) -> std::result::Result<Vec<Note>, String> {
    let delta = (step / 2).max(1);
    for shift in [delta, -delta] {
        let Some(moved) = notes
            .iter()
            .map(|note| {
                let start = note.start.checked_add(shift)?;
                Some(Note { start, ..*note })
            })
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        if moved.iter().all(|note| fits(*note, length)) {
            return Ok(moved);
        }
    }
    Err("No room to shift this take".into())
}

fn octave(notes: &[Note]) -> Vec<Note> {
    notes
        .iter()
        .map(|note| {
            let key = if note.key <= 115 {
                note.key + 12
            } else {
                note.key - 12
            };
            Note { key, ..*note }
        })
        .collect()
}

fn thin(notes: &[Note]) -> Vec<Note> {
    let mut attacks: Vec<i64> = notes.iter().map(|note| note.start).collect();
    attacks.sort_unstable();
    attacks.dedup();
    notes
        .iter()
        .copied()
        .filter(|note| {
            attacks
                .binary_search(&note.start)
                .is_ok_and(|index| index.is_multiple_of(2))
        })
        .collect()
}

fn generate(
    variant: TakeVariant,
    notes: &[Note],
    length: i64,
    step: i64,
) -> std::result::Result<Vec<Note>, String> {
    match variant {
        TakeVariant::Groove => groove(notes, length, step),
        TakeVariant::Octave => Ok(octave(notes)),
        TakeVariant::Thin => Ok(thin(notes)),
    }
}

impl DocumentController {
    /// Derive three alternates from the current source clip. No edit, history
    /// entry or audio-plan change is made here.
    pub fn preview_alternate_takes(&self, source: &Arc<Clip>) -> Result<TakeComparison> {
        self.ensure_midi_batch_ready()?;
        let doc = self.project();
        let track = doc
            .tracks()
            .iter()
            .find(|track| track.clip(source.id()).is_some())
            .context("Clip removed · select it again")?;
        let clip = track
            .clip(source.id())
            .context("Clip removed · select it again")?;
        ensure!(
            Arc::ptr_eq(clip, source),
            "MIDI clip changed · select it again"
        );
        let grid = Self::editable_midi_grid(track, clip)?;
        ensure!(
            !grid.notes.is_empty(),
            "Draw a note before comparing alternate takes"
        );
        let length = grid.bars.checked_mul(BAR).context("Pattern too long")?;
        let window = self.midi_window(clip);
        let source_notes = canonical(&grid.notes);
        let mut choices: [Candidate; 3] =
            [Err(String::new()), Err(String::new()), Err(String::new())];
        let mut generated: Vec<(TakeVariant, Vec<Note>)> = Vec::new();
        for variant in TakeVariant::ALL {
            let candidate = generate(variant, &grid.notes, length, grid.step)
                .map(|notes| canonical(&notes))
                .and_then(|notes| {
                    validate(&notes, length)?;
                    // Trimmed/slipped clips still carry hidden source notes.
                    // Any note whose timing changed must play fully inside the
                    // clip's editable window, matching the ordinary note edits.
                    for note in &notes {
                        let timing_unchanged = source_notes
                            .iter()
                            .any(|source| (source.start, source.duration) == (note.start, note.duration));
                        if !timing_unchanged
                            && !(window.contains(&note.start)
                                && note.duration > 0
                                && note
                                    .start
                                    .checked_add(note.duration)
                                    .is_some_and(|end| end <= window.end))
                        {
                            return Err("Alternate timing falls outside the trimmed clip".into());
                        }
                    }
                    if notes == source_notes {
                        return Err("Same as the source take".into());
                    }
                    if let Some((other, previous)) = generated
                        .iter()
                        .find(|(_, previous)| previous.as_slice() == notes.as_slice())
                    {
                        return Err(format!("Same as the {} take", other.label()));
                    }
                    Ok(notes)
                });
            if let Ok(notes) = &candidate {
                generated.push((variant, notes.clone()));
            }
            choices[variant.index()] = candidate;
        }
        ensure!(
            choices.iter().any(|choice| choice.is_ok()),
            "No distinct alternate take for this clip"
        );
        let active = TakeVariant::ALL
            .into_iter()
            .find(|variant| choices[variant.index()].is_ok());
        Ok(TakeComparison {
            original: self.project().clone(),
            revision: self.document_revision(),
            source: Arc::clone(source),
            choices,
            active,
        })
    }

    /// Build the speculative document for one candidate. Nothing is committed.
    fn staged_document(
        &self,
        comparison: &TakeComparison,
        notes: &[Note],
    ) -> Result<Arc<Document>> {
        let doc = self.project().clone();
        let mut tracks = doc.tracks().to_vec();
        let track_index = tracks
            .iter()
            .position(|track| {
                track
                    .clips()
                    .iter()
                    .any(|clip| Arc::ptr_eq(clip, &comparison.source))
            })
            .context("Track changed · compare the takes again")?;
        let mut clips = tracks[track_index].clips().to_vec();
        let clip_index = clips
            .iter()
            .position(|clip| Arc::ptr_eq(clip, &comparison.source))
            .context("MIDI clip changed · compare the takes again")?;
        let mut grid = Self::editable_midi_grid(&tracks[track_index], &clips[clip_index])?;
        grid.notes = notes.to_vec();
        let rewritten = grid.write(&clips[clip_index])?;
        clips[clip_index] = rewritten;
        let track = tracks[track_index].clone();
        tracks[track_index] = Arc::new((*track).clone().with_clips(clips));
        Ok(Arc::new((*doc).clone().with_tracks(tracks)))
    }

    /// Render one alternate through the real offline engine. The live
    /// document, undo stack and source clip remain unchanged.
    pub fn audition_alternate_take(
        &self,
        comparison: &TakeComparison,
        variant: TakeVariant,
    ) -> Result<Arc<DecodedBuffer>> {
        ensure!(
            comparison.matches(self.project(), self.document_revision()),
            "Source changed · compare the takes again"
        );
        let notes = comparison
            .notes(variant)
            .context("That alternate is unavailable · choose another take")?
            .to_vec();
        let candidate = self.staged_document(comparison, &notes)?;
        let rate = self.render_rate();
        let media = rizz_engine::MediaCacheProvider::new(self.audio.cache.clone());
        let processors = rizz_engine::DspProcessorFactory::new();
        let plan = rizz_engine::compile(
            candidate.as_ref(),
            &media,
            &processors,
            &rizz_engine::NoPlugins,
            rizz_engine::EngineConfig::new(rate, 512),
        )
        .map_err(|report| {
            anyhow::anyhow!("Audition cannot compile this project: {:?}", report.errors)
        })?;
        for warning in &plan.report().warnings {
            ensure!(
                !matches!(
                    warning.kind,
                    rizz_engine::CompileIssueKind::MediaUnavailable
                        | rizz_engine::CompileIssueKind::DeviceUnavailable
                        | rizz_engine::CompileIssueKind::SynthBudgetExceeded
                ),
                "Audition unavailable: {}",
                warning.message
            );
        }
        let first = self
            .audio
            .map
            .ticks_to_samples(comparison.source.start())
            .get();
        let last = self
            .audio
            .map
            .ticks_to_samples(comparison.source.end())
            .get();
        ensure!(
            first >= 0 && last > first,
            "Alternate take is outside the playable clock"
        );
        let cap = i64::from(rate) * 16;
        let span = (last - first).min(cap);
        let tail = i64::from(rate) / 2;
        let frames = usize::try_from(span + tail).context("Audition is too long")?;
        let mut renderer = rizz_engine::OfflineRenderer::new(Arc::new(plan), 512)?;
        renderer.start_at(first);
        let mut left = vec![0.0_f32; frames];
        let mut right = vec![0.0_f32; frames];
        renderer.render_into(&mut left, &mut right);
        ensure!(
            left.iter()
                .chain(right.iter())
                .all(|sample| sample.is_finite()),
            "Audition produced non-finite audio"
        );
        ensure!(
            left.iter()
                .chain(right.iter())
                .any(|sample| sample.abs() > 1e-5),
            "Audition is silent · unmute the track or check the instrument"
        );
        let buffer = DecodedBuffer::new(vec![left, right], rate)
            .context("Audition produced an invalid buffer")?;
        Ok(Arc::new(buffer))
    }

    /// Publish the currently selected alternate as one undoable note edit.
    /// Refuses a stale source snapshot/revision or a choice identical to the
    /// source without touching history.
    pub fn apply_alternate_take(&mut self, comparison: &TakeComparison) -> Result<()> {
        ensure!(
            comparison.matches(self.project(), self.document_revision()),
            "Source changed · compare the takes again"
        );
        self.ensure_midi_batch_ready()?;
        let variant = comparison
            .active()
            .context("Choose an alternate take first")?;
        let notes = comparison
            .notes(variant)
            .context("That alternate is unavailable · choose another take")?
            .to_vec();
        let source = Arc::clone(&comparison.source);
        self.change_midi(&source, "Apply alternate take", move |grid| {
            let before = canonical(&grid.notes);
            let after = canonical(&notes);
            ensure!(
                before != after,
                "Nothing changed · that take already matches the source"
            );
            grid.notes = notes;
            Ok(true)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controller::DocumentController;
    use rizz_core::TrackId;
    use rizzdaw_cli::Staging;

    fn current_clip(ctl: &DocumentController, track: TrackId, id: ClipId) -> Arc<Clip> {
        ctl.project()
            .track(track)
            .unwrap()
            .clip(id)
            .unwrap()
            .clone()
    }

    fn song() -> Result<(Staging, DocumentController, TrackId, ClipId)> {
        let dir = Staging::new(&std::env::temp_dir())?;
        let path = DocumentController::create(&dir.path().join("Seed.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let track = ctl.project().tracks()[0].id();
        let id = ctl.append_midi_bars(track, 1)?;
        for (start, key, velocity) in [(0, 60, 96), (0, 64, 88), (480, 67, 100), (960, 72, 92)] {
            let clip = current_clip(&ctl, track, id);
            ctl.add_note(&clip, start, key, velocity)?;
        }
        Ok((dir, ctl, track, id))
    }

    #[test]
    fn three_distinct_takes_audition_without_editing_and_apply_is_one_undo() -> Result<()> {
        let (_dir, mut ctl, track, id) = song()?;
        let source = current_clip(&ctl, track, id);
        let original_notes = DocumentController::midi_grid(&source)?.notes;
        let before = ctl.project().clone();
        let revision = ctl.document_revision();
        let depth = ctl.undo_stack().undo_len();
        let mut preview = ctl.preview_alternate_takes(&source)?;
        assert!(preview.matches(&before, revision));
        assert_eq!(preview.source_id(), id);
        assert_eq!(preview.labels().len(), 3);
        assert!(Arc::ptr_eq(&before, ctl.project()));
        assert_eq!(ctl.document_revision(), revision);
        assert_eq!(ctl.undo_stack().undo_len(), depth);

        let mut candidates = Vec::new();
        for variant in TakeVariant::ALL {
            let notes = preview.notes(variant).expect("three offered").to_vec();
            assert_ne!(notes, original_notes, "{variant:?}");
            for other in &candidates {
                assert_ne!(&notes, other, "{variant:?} duplicates an earlier take");
            }
            candidates.push(notes);
        }
        assert_eq!(candidates.len(), 3);

        // Audition all three through the real offline engine. Source content,
        // snapshot, revision and undo depth never move.
        let mut renders: Vec<Arc<DecodedBuffer>> = Vec::new();
        for variant in TakeVariant::ALL {
            let buffer = ctl.audition_alternate_take(&preview, variant)?;
            assert!(buffer.frames() > 0);
            let peak = buffer
                .channel(0)
                .iter()
                .map(|sample| sample.abs())
                .fold(0.0_f32, f32::max);
            assert!(peak > 0.001, "{variant:?} audition should be audible");
            for other in &renders {
                assert!(
                    buffer
                        .channel(0)
                        .iter()
                        .zip(other.channel(0))
                        .any(|(&a, &b)| (a - b).abs() > 1e-4),
                    "{variant:?} audition should differ"
                );
            }
            renders.push(buffer);
        }
        assert!(Arc::ptr_eq(&before, ctl.project()));
        assert_eq!(ctl.document_revision(), revision);
        assert_eq!(ctl.undo_stack().undo_len(), depth);
        assert_eq!(
            DocumentController::midi_grid(&source)?.notes,
            original_notes
        );

        preview.choose(TakeVariant::Octave)?;
        assert_eq!(preview.active(), Some(TakeVariant::Octave));
        let applied = preview.notes(TakeVariant::Octave).unwrap().to_vec();
        ctl.apply_alternate_take(&preview)?;
        let after = current_clip(&ctl, track, id);
        assert_eq!(DocumentController::midi_grid(&after)?.notes, applied);
        assert_eq!(ctl.undo_stack().undo_len(), depth + 1);
        assert_eq!(ctl.document_revision(), revision + 1);

        // A used preview is stale, including after undo restores the pointer.
        assert!(ctl.apply_alternate_take(&preview).is_err());
        assert!(
            ctl.audition_alternate_take(&preview, TakeVariant::Octave)
                .is_err()
        );
        let applied_doc = ctl.project().clone();

        // Cold reopen reads the exact applied notes from the saved project.
        let reopened = DocumentController::open(ctl.save_copy()?, true)?;
        let reopened_clip = current_clip(&reopened, track, id);
        assert_eq!(
            DocumentController::midi_grid(&reopened_clip)?.notes,
            applied
        );
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(&before, ctl.project()));
        assert!(ctl.redo()?);
        assert!(Arc::ptr_eq(&applied_doc, ctl.project()));
        Ok(())
    }

    #[test]
    fn stale_and_identical_choices_are_refused_without_changing_history() -> Result<()> {
        let dir = Staging::new(&std::env::temp_dir())?;
        let path = DocumentController::create(&dir.path().join("Seed.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let track = ctl.project().tracks()[0].id();
        let id = ctl.append_midi_bars(track, 1)?;
        for key in [60, 64] {
            let clip = current_clip(&ctl, track, id);
            ctl.add_note(&clip, 0, key, 96)?;
        }
        let source = current_clip(&ctl, track, id);
        let before = ctl.project().clone();
        let revision = ctl.document_revision();
        let base_depth = ctl.undo_stack().undo_len();

        // One attack cannot be thinned: the third choice is identical to the
        // source and must be refused rather than silently offered.
        let mut preview = ctl.preview_alternate_takes(&source)?;
        assert!(preview.notes(TakeVariant::Groove).is_some());
        assert!(preview.notes(TakeVariant::Octave).is_some());
        assert!(preview.notes(TakeVariant::Thin).is_none());
        assert!(
            preview
                .reason(TakeVariant::Thin)
                .is_some_and(|reason| reason.contains("source"))
        );
        assert!(preview.choose(TakeVariant::Thin).is_err());
        assert_eq!(preview.active(), Some(TakeVariant::Groove));
        assert!(
            ctl.audition_alternate_take(&preview, TakeVariant::Thin)
                .is_err()
        );
        assert!(Arc::ptr_eq(&before, ctl.project()));
        assert_eq!(ctl.document_revision(), revision);
        assert_eq!(ctl.undo_stack().undo_len(), base_depth);

        // Editing the source after preview refuses both audition and Apply.
        ctl.add_note(&source, 480, 67, 100)?;
        let edited = ctl.project().clone();
        let edited_revision = ctl.document_revision();
        assert!(edited_revision > revision);
        let edited_depth = ctl.undo_stack().undo_len();
        assert!(
            ctl.audition_alternate_take(&preview, TakeVariant::Octave)
                .is_err()
        );
        assert!(ctl.apply_alternate_take(&preview).is_err());
        assert!(Arc::ptr_eq(&edited, ctl.project()));
        assert_eq!(ctl.document_revision(), edited_revision);
        assert_eq!(ctl.undo_stack().undo_len(), edited_depth);

        // Undo restores the exact snapshot pointer, but the revision advanced.
        // The old preview stays stale and cannot apply or audition.
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(&before, ctl.project()));
        assert_ne!(ctl.document_revision(), revision);
        assert!(!preview.matches(ctl.project(), ctl.document_revision()));
        assert!(
            ctl.audition_alternate_take(&preview, TakeVariant::Octave)
                .is_err()
        );
        assert!(ctl.apply_alternate_take(&preview).is_err());
        assert!(Arc::ptr_eq(&before, ctl.project()));
        assert_eq!(ctl.undo_stack().undo_len(), base_depth);
        Ok(())
    }

    #[test]
    fn trimmed_clip_rejects_groove_timing_outside_window_and_keeps_other_takes() -> Result<()> {
        let dir = Staging::new(&std::env::temp_dir())?;
        let path = DocumentController::create(&dir.path().join("Trimmed.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let track = ctl.project().tracks()[0].id();
        let id = ctl.append_midi_bars(track, 1)?;
        let clip = current_clip(&ctl, track, id);
        let length = DocumentController::midi_grid(&clip)?.bars * BAR;
        let near_end = length - 420;
        for (start, key) in [(0, 60), (near_end, 62)] {
            let clip = current_clip(&ctl, track, id);
            ctl.add_note(&clip, start, key, 96)?;
        }
        ctl.trim_clip(id, rizz_core::edit::TrimEdge::End, -240)?;
        let source = current_clip(&ctl, track, id);
        let window = ctl.midi_window(&source);
        assert_eq!(window, 0..length - 240);
        let before = ctl.project().clone();
        let revision = ctl.document_revision();
        let depth = ctl.undo_stack().undo_len();

        let mut preview = ctl.preview_alternate_takes(&source)?;
        // +120 moves the near-end note inside the pattern length but past the
        // trimmed window end; -120 pushes the 0-start note negative. Groove
        // must refuse rather than apply hidden timing.
        assert!(preview.notes(TakeVariant::Groove).is_none());
        assert!(
            preview
                .reason(TakeVariant::Groove)
                .is_some_and(|reason| reason.contains("trimmed clip")),
            "{:?}",
            preview.reason(TakeVariant::Groove)
        );
        assert!(preview.choose(TakeVariant::Groove).is_err());
        assert!(preview.notes(TakeVariant::Octave).is_some());
        assert!(preview.notes(TakeVariant::Thin).is_some());
        assert!(Arc::ptr_eq(&before, ctl.project()));
        assert_eq!(ctl.document_revision(), revision);
        assert_eq!(ctl.undo_stack().undo_len(), depth);

        preview.choose(TakeVariant::Octave)?;
        ctl.apply_alternate_take(&preview)?;
        let after = current_clip(&ctl, track, id);
        let applied = DocumentController::midi_grid(&after)?.notes;
        assert_eq!(
            applied,
            preview.notes(TakeVariant::Octave).expect("octave take").to_vec()
        );
        assert_eq!(ctl.undo_stack().undo_len(), depth + 1);
        Ok(())
    }
}
