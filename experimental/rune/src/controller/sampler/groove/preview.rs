//! Compile the actual editable rows once, then render only the supplied bank
//! on a worker. This has no connection to transport or the project mix.
use super::{DocumentController, MAX_FRAMES, SliceBank};
use anyhow::{Context, Result, ensure};
use rizz_core::{ClipId, TimeMap, TrackId};
use std::sync::Arc;

impl DocumentController {
    /// Frame zero is the take start. `gate` releases each press at the
    /// scheduled note-off; one-shots instead run to slice EOF (including
    /// tails beyond the take). Both respect A5 choke and retrigger.
    ///
    /// The caller selects the kit explicitly and must discard stale results
    /// after a session, document, bank or device-rate change. Never layer this
    /// preview over playback of the pattern or the original source.
    pub fn sampler_groove_preview_job(
        &self,
        track: TrackId,
        take: ClipId,
        bank: Arc<SliceBank>,
        gate: bool,
    ) -> Result<impl FnOnce() -> Result<Vec<[f32; 2]>> + Send + 'static + use<>> {
        let map = self.audio.plan.time_map();
        ensure!(bank.rate() == map.sample_rate(), "Rebuild the sampler bank");
        let owner = self
            .project()
            .track(track)
            .context("Groove track removed")?;
        let clip = owner.clip(take).context("Groove take removed")?;
        let notes = Self::editable_midi_grid(owner, clip)?.notes;
        ensure!(!notes.is_empty(), "Choose a take with pad notes");
        let placement = self.midi_placement(clip).context("Missing groove clock")?;
        let origin = map.ticks_to_samples(clip.start()).get();
        let relative = |frame: i64| -> Result<usize> {
            Ok(usize::try_from(
                frame.checked_sub(origin).context("Groove time overflow")?,
            )?)
        };
        let mut frames = relative(map.ticks_to_samples(clip.end()).get())?;
        let mut has_tail = false;
        let mut events = Vec::with_capacity(notes.len() * 2);
        for (row, note) in notes.iter().enumerate() {
            let (_, slice) = bank
                .pads()
                .find(|(key, _)| *key == note.key)
                .with_context(|| format!("No slice for MIDI key {}", note.key))?;
            // A clipped sustain cannot be restarted at its attack. Reject
            // partial or hidden rows until the host supports chasing voices.
            ensure!(
                matches!(
                    placement.played(note.start, note.duration),
                    Some((_, false))
                ),
                "Restore the full groove before previewing trimmed notes"
            );
            let span = placement
                .scheduled_frames(note.start, note.duration)
                .context("Groove note has no playable frames")?;
            let on = relative(span.start)?;
            let off = relative(span.end)?;
            ensure!(on < off, "Groove note disappears on the engine clock");
            events.push((on, true, row));
            if gate {
                events.push((off, false, row));
            } else {
                has_tail |= slice.len() > frames.saturating_sub(on);
            }
        }
        // Releases before attacks, then document order for simultaneous hits.
        events.sort_unstable();
        let mut voices = bank.voices();
        if has_tail {
            // Every attack is inside the take. Only the last surviving press
            // per key can extend it. Replay attacks without advancing PCM so
            // A5 itself resolves choke groups and same-frame retriggers.
            let mut last = [None; 128];
            for &(on, _, row) in &events {
                let note = notes[row];
                let press = voices
                    .note_on(&bank, note.key, note.velocity)
                    .context("Sampler rejected a groove attack")?;
                last[usize::from(note.key)] = Some((press, on));
            }
            for (key, slice) in bank.pads() {
                if let Some((press, on)) = last[usize::from(key)]
                    && voices.note_off(press)
                {
                    frames = frames.max(
                        on.checked_add(slice.len())
                            .context("Groove tail overflow")?,
                    );
                }
            }
        }
        ensure!(
            frames <= MAX_FRAMES,
            "Shorten the groove preview to 3,000,000 frames"
        );
        Ok(move || {
            let mut out = vec![[0.; 2]; frames];
            let mut presses = vec![None; notes.len()];
            let mut cursor = 0;
            for (frame, attack, row) in events {
                voices.render(&bank, &mut out[cursor..frame]);
                cursor = frame;
                if attack {
                    let note = notes[row];
                    let press = voices
                        .note_on(&bank, note.key, note.velocity)
                        .context("Sampler rejected a groove attack")?;
                    presses[row] = Some(press);
                } else if let Some(press) = presses[row].take() {
                    // A late release after choke, EOF or retrigger is benign.
                    voices.note_off(press);
                }
            }
            voices.render(&bank, &mut out[cursor..]);
            Ok(out)
        })
    }
}
