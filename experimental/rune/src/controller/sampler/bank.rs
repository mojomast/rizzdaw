//! Verified engine-rate slices. Build, edit and retire `SliceBank` off the
//! callback. Keep `Voices` across blocks and borrow the installed bank only
//! while dispatching events and rendering the spans between them.

use super::{DocumentController, playback::Playback};
use crate::controller::MidiNote;
use anyhow::{Result, ensure};
use rizz_core::ClipId;
use std::{ops::Range, sync::Arc};
use uuid::Uuid;

const PADS: usize = 16;
const FIRST_KEY: u8 = 60;

fn slot(key: u8) -> Option<usize> {
    let index = usize::from(key.checked_sub(FIRST_KEY)?);
    (index < PADS).then_some(index)
}

struct Pad {
    range: Range<usize>,
    attack: Playback,
}

/// The permanent pad ID within a kit is its MIDI key (60..=75). A deleted
/// pad leaves a hole. Each immutable revision has a distinct playback ID,
/// even for a cut move that shares the same allocation and frame count.
pub struct SliceBank {
    revision: Uuid,
    rate: u32,
    pcm: Arc<Vec<[f32; 2]>>,
    pads: [Option<Pad>; PADS],
    choke: [u8; PADS],
}

impl DocumentController {
    /// Ranges are half-open stereo frame offsets from the start of `ticks`
    /// (or the trimmed clip) at `render_rate()`. Zero disables group choke.
    /// Run the returned job on a worker. Before installation the host must
    /// recheck session, document revision, selection and output rate.
    pub fn sampler_bank_job(
        &self,
        id: ClipId,
        ticks: Option<Range<i64>>,
        ranges: [Range<usize>; PADS],
        choke: [u8; PADS],
    ) -> Result<impl FnOnce() -> Result<SliceBank> + Send + 'static + use<>> {
        let pcm = self.sampler_pcm_job(id, ticks)?;
        let rate = self.render_rate();
        Ok(move || SliceBank::build(Arc::new(pcm()?), rate, ranges.map(Some), choke))
    }

    /// Same worker contract for the editor's native, selection-relative cuts.
    /// Match loop preview: project each edge onto the actual resident window
    /// independently, so adjacent pads always share exactly one boundary.
    pub fn sampler_native_bank_job(
        &self,
        id: ClipId,
        ticks: Option<Range<i64>>,
        ranges: [Range<usize>; PADS],
        choke: [u8; PADS],
    ) -> Result<impl FnOnce() -> Result<SliceBank> + Send + 'static + use<>> {
        let frames = self.sampler_selection(id, ticks.clone())?.1.len();
        ensure!(
            ranges.iter().all(|r| !r.is_empty() && r.end <= frames)
                && ranges.windows(2).all(|w| w[0].end <= w[1].start),
            "Choose ordered, non-overlapping slices inside the native selection"
        );
        let pcm = self.sampler_pcm_job(id, ticks)?;
        let rate = self.render_rate();
        Ok(move || {
            let pcm = pcm()?;
            // Both selections are bounded by MAX_FRAMES before multiplying.
            let project = |edge: usize| {
                ((edge as u64 * pcm.len() as u64 + frames as u64 / 2) / frames as u64) as usize
            };
            let mapped = ranges.map(|r| Some(project(r.start)..project(r.end)));
            SliceBank::build(Arc::new(pcm), rate, mapped, choke)
        })
    }
}

impl SliceBank {
    // The only initial PCM producer is sampler_pcm_job: verified media,
    // bounded finite samples, engine clock and channel layout already checked.
    fn build(
        pcm: Arc<Vec<[f32; 2]>>,
        rate: u32,
        ranges: [Option<Range<usize>>; PADS],
        choke: [u8; PADS],
    ) -> Result<Self> {
        let mut pads = std::array::from_fn(|_| None);
        let mut end = 0;
        for (i, range) in ranges.into_iter().enumerate() {
            let Some(range) = range else { continue };
            ensure!(
                range.start >= end,
                "Pad {} overlaps an earlier slice",
                i + 1
            );
            // Compile the unity-rate one-shot once. A key selects a pad;
            // higher keys must not transpose or shorten later hits.
            let key = FIRST_KEY + i as u8;
            let attack = Playback::new(&pcm, range.clone(), key, key, 0., None, 0)
                .map_err(anyhow::Error::msg)?;
            end = range.end;
            pads[i] = Some(Pad { range, attack });
        }
        ensure!(end != 0, "Keep at least one playable slice");
        Ok(Self {
            revision: Uuid::new_v4(),
            rate,
            pcm,
            pads,
            choke,
        })
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    pub fn frames(&self) -> usize {
        self.pcm.len()
    }

    /// For groove placement use both absolute edges, including any initial
    /// silence. Never derive the key by enumerating the remaining pads.
    pub fn pads(&self) -> impl Iterator<Item = (u8, Range<usize>)> + '_ {
        self.pads
            .iter()
            .enumerate()
            .filter_map(|(i, pad)| Some((FIRST_KEY + i as u8, pad.as_ref()?.range.clone())))
    }

    pub fn ranges(&self) -> [Option<Range<usize>>; PADS] {
        self.pads
            .each_ref()
            .map(|p| p.as_ref().map(|p| p.range.clone()))
    }

    /// Worker-side replacement. Supply all notes bound to this kit. Explicit
    /// `None` removes that pad only; invalid edits leave the prior bank usable.
    pub fn recut(
        &self,
        ranges: [Option<Range<usize>>; PADS],
        references: &[MidiNote],
    ) -> Result<Self> {
        for note in references {
            ensure!(
                slot(note.key).is_some_and(|i| ranges[i].is_some()),
                "MIDI key {} still needs its slice · move or remove its notes first",
                note.key
            );
        }
        Self::build(Arc::clone(&self.pcm), self.rate, ranges, self.choke)
    }

    /// Start one voice set per installation. Reuse it across Stop/repress.
    pub fn voices(&self) -> Voices {
        Voices {
            revision: self.revision,
            serial: 0,
            slots: [None; PADS],
        }
    }
}

/// Return this token on release. A delayed key-up must not cut a new press
/// of the same key after a retrigger, choke, Stop or bank revision change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Press {
    revision: Uuid,
    serial: u64,
    key: u8,
}

#[derive(Clone, Copy)]
struct Voice {
    cursor: Playback,
    remaining: usize,
    gain: f32,
    serial: u64,
}

/// One monophonic slot per key, at most sixteen simultaneous voices.
/// No PCM ownership, reference counting or destructors on the callback.
pub struct Voices {
    revision: Uuid,
    serial: u64,
    slots: [Option<Voice>; PADS],
}

impl Voices {
    /// Velocity 1..=127, linear amplitude. Translate MIDI velocity-zero
    /// releases to `note_off` with the original press token in the host.
    pub fn note_on(&mut self, bank: &SliceBank, key: u8, velocity: u8) -> Option<Press> {
        if self.revision != bank.revision || !(1..=127).contains(&velocity) {
            return None;
        }
        let i = slot(key)?;
        let pad = bank.pads.get(i)?.as_ref()?;
        let serial = self.serial.checked_add(1)?;
        let group = *bank.choke.get(i)?;
        if group != 0 {
            for (other, slot) in bank.choke.iter().zip(&mut self.slots) {
                if *other == group {
                    *slot = None;
                }
            }
        }
        *self.slots.get_mut(i)? = Some(Voice {
            cursor: pad.attack,
            remaining: pad.range.len(),
            gain: f32::from(velocity) / 127.,
            serial,
        });
        self.serial = serial;
        Some(Press {
            revision: self.revision,
            serial,
            key,
        })
    }

    pub fn note_off(&mut self, press: Press) -> bool {
        let Some(target) = slot(press.key).and_then(|i| self.slots.get_mut(i)) else {
            return false;
        };
        if self.revision != press.revision || !target.is_some_and(|v| v.serial == press.serial) {
            return false;
        }
        *target = None;
        true
    }

    pub fn stop(&mut self) {
        self.slots.fill(None);
    }

    /// Overwrite a caller-owned stereo span. Split at event frames. The
    /// host mixes this output once; final device limiting belongs downstream.
    pub fn render(&mut self, bank: &SliceBank, out: &mut [[f32; 2]]) {
        out.fill([0.; 2]);
        if self.revision != bank.revision {
            self.stop();
            return;
        }
        for slot in &mut self.slots {
            let Some(voice) = slot else { continue };
            for dst in out.iter_mut().take(voice.remaining) {
                let Some([left, right]) = voice.cursor.next_frame(&bank.pcm) else {
                    voice.remaining = 0;
                    break;
                };
                dst[0] += left * voice.gain;
                dst[1] += right * voice.gain;
                voice.remaining -= 1;
            }
            if voice.remaining == 0 {
                *slot = None;
            }
        }
    }
}

#[cfg(test)]
mod tests;
