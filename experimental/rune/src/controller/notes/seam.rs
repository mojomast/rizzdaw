//! Explicit cross-clip paste. Plan against one document, then compile and
//! publish once. A held note cannot be split into two attacks at a seam.
use super::*;
use std::ops::Range;

struct Plan {
    next: Arc<Document>,
    first: Range<usize>,
    destinations: Vec<(i64, usize)>,
}

impl DocumentController {
    fn aligned_offset(&self, clip: &Clip) -> Result<i64> {
        self.midi_placement(clip)
            .and_then(|p| p.aligned_offset())
            .context("Paste across clips needs a tick-aligned source offset")
    }

    fn plan_across(&self, source: &Arc<Clip>, phrase: &[Note], at: i64) -> Result<Plan> {
        self.ensure_midi_batch_ready()?;
        let span = clipboard_span(phrase)?;
        let doc = self.project();
        let (index, track) = doc
            .tracks()
            .iter()
            .enumerate()
            .find(|(_, t)| t.clip(source.id()).is_some_and(|c| Arc::ptr_eq(c, source)))
            .context("MIDI clip changed · choose the paste point again")?;
        ensure!(!self.track_locked(track.id())?, "Unlock the track first");
        ensure!(
            track.native_instrument().is_none() || super::super::forge::live_midi(track),
            "Choose editable MIDI instead of a Forge print"
        );
        ensure!(
            self.midi_window(source).contains(&at),
            "Choose a paste point inside the clip"
        );
        let offset = self.aligned_offset(source)?;
        let start = source
            .start()
            .get()
            .checked_add(at - offset)
            .context("Paste time overflow")?;
        let earliest = span.start;
        let stop = start
            .checked_add(span.end - earliest)
            .context("Paste time overflow")?;
        // Keep document order intact. Check the entire span, including rests,
        // for gaps, overlaps, audio, locked clips and linked recipes.
        let mut path: Vec<_> = track
            .clips()
            .iter()
            .enumerate()
            .filter(|(_, c)| c.start().get() < stop && c.end().get() > start)
            .collect();
        path.sort_unstable_by_key(|(_, c)| c.start().get());
        ensure!(
            path.first().is_some_and(|(_, c)| Arc::ptr_eq(c, source)),
            "Paste point is covered by another clip"
        );
        // Validate in playback order, even for an unsorted clipboard. A
        // conflict in the pickup takes precedence over a later gap or trim.
        let mut attacks: Vec<_> = phrase.iter().copied().enumerate().collect();
        attacks.sort_by_key(|(_, n)| n.start);
        let mut remaining = attacks.as_mut_slice();
        let mut clips = track.clips().to_vec();
        let mut first = 0..0;
        let mut destinations = Vec::with_capacity(path.len());
        let mut cursor = start;
        for (slot, clip) in path {
            let origin = clip.start().get();
            ensure!(origin <= cursor, "Gap between clips at tick {cursor}");
            ensure!(
                destinations.is_empty() || origin == cursor,
                "Clips overlap at tick {origin}"
            );
            let mut grid = Self::editable_midi_grid(track, clip)
                .map_err(|err| anyhow::anyhow!("At tick {cursor}: {err}"))?;
            cursor = clip.end().get();
            let count = remaining.partition_point(|(_, n)| start + (n.start - earliest) < cursor);
            let (notes, rest) = remaining.split_at_mut(count);
            remaining = rest;
            destinations.push((origin, count));
            if notes.is_empty() {
                continue;
            }
            let offset = self
                .aligned_offset(clip)
                .map_err(|err| anyhow::anyhow!("At tick {origin}: {err}"))?;
            let window = self.midi_window(clip);
            let begin = grid.notes.len();
            // Score::place restarts a partially trimmed sustain at the
            // placement edge. A release exactly on that edge is silent.
            let existing: HashSet<_> = grid
                .notes
                .iter()
                .filter(|n| n.start + n.duration > offset)
                .map(|n| (n.start.max(offset), n.key))
                .collect();
            for (i, (_, note)) in notes.iter_mut().enumerate() {
                let tick = start + (note.start - earliest);
                ensure!(
                    tick + note.duration <= cursor,
                    "Note at tick {tick} crosses a clip boundary · shorten it first"
                );
                ensure!(
                    begin + i < MAX_NOTES,
                    "Pattern full at tick {tick} · paste fewer notes or free space within the {MAX_NOTES}-note limit"
                );
                note.start = (tick - origin)
                    .checked_add(offset)
                    .context("Source offset overflow")?;
                ensure!(
                    window.contains(&note.start) && note.fits(window.end.min(grid.bars * BAR)),
                    "Note at tick {tick} falls outside the played pattern · adjust the trim or paste point"
                );
                ensure!(
                    !existing.contains(&(note.start, note.key)),
                    "A note already starts at tick {tick} on pitch {}",
                    note.key
                );
            }
            notes.sort_unstable_by_key(|(order, _)| *order);
            grid.notes.extend(notes.iter().map(|(_, note)| *note));
            if destinations.len() == 1 {
                first = begin..grid.notes.len();
            }
            clips[slot] = grid.write(clip)?;
        }
        ensure!(
            cursor >= stop,
            "Phrase extends beyond the last clip at tick {cursor} · start earlier or add an adjacent MIDI clip"
        );
        let mut tracks = doc.tracks().to_vec();
        tracks[index] = Arc::new((**track).clone().with_clips(clips));
        Ok(Plan {
            next: Arc::new((**doc).clone().with_tracks(tracks)),
            first,
            destinations,
        })
    }

    /// Chronological (project clip start, inserted attacks), including clips
    /// crossed during a rest. Does not rebuild audio or touch history. Commit
    /// rechecks the placement and additionally compiles the new audio graph.
    pub fn preview_notes_across(
        &self,
        source: &Arc<Clip>,
        phrase: &[Note],
        at: i64,
    ) -> Result<Vec<(i64, usize)>> {
        Ok(self.plan_across(source, phrase, at)?.destinations)
    }

    /// `at` is a source tick on the selected clip. Return the newly added
    /// indices local to that clip and the number of changed clips. Never
    /// re-use indices from a second clip in the current piano-roll selection.
    pub fn paste_notes_across(
        &mut self,
        source: &Arc<Clip>,
        phrase: &[Note],
        at: i64,
    ) -> Result<(Range<usize>, usize)> {
        let plan = self.plan_across(source, phrase, at)?;
        self.publish_midi(plan.next, "Paste notes across clips")?;
        Ok((
            plan.first,
            plan.destinations.iter().filter(|(_, n)| *n != 0).count(),
        ))
    }
}
