//! Verified engine-rate slices. Build, edit and retire `SliceBank` off the
//! callback. Keep `Voices` across blocks and borrow the installed bank only
//! while dispatching events and rendering the spans between them.

use super::{DocumentController, MAX_FRAMES, playback::Playback};
use crate::controller::MidiNote;
use anyhow::{Result, ensure};
use rizz_core::ClipId;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::{ops::Range, sync::Arc};
use uuid::Uuid;

pub(super) mod admission;
#[cfg(test)]
mod admission_tests;

const PADS: usize = 16;
const FIRST_KEY: u8 = 60;
pub(super) type Ranges = [Option<Range<usize>>; PADS];

fn slot(key: u8) -> Option<usize> {
    let index = usize::from(key.checked_sub(FIRST_KEY)?);
    (index < PADS).then_some(index)
}

struct Pad {
    id: Uuid,
    range: Range<usize>,
    attack: Playback,
}

fn check_references(ranges: &Ranges, references: &[MidiNote]) -> Result<()> {
    for note in references {
        ensure!(
            slot(note.key).is_some_and(|i| ranges[i].is_some()),
            "MIDI key {} still needs its slice · move or remove its notes first",
            note.key
        );
    }
    Ok(())
}

fn check_native(region: &Range<usize>, ranges: &Ranges) -> Result<()> {
    ensure!(
        (16..=MAX_FRAMES).contains(&region.len()),
        "Unsupported native length"
    );
    let mut end = region.start;
    for range in ranges.iter().flatten() {
        ensure!(
            !range.is_empty() && range.start >= end && range.end <= region.end,
            "Choose ordered, non-overlapping slices inside the native selection"
        );
        end = range.end;
    }
    ensure!(end > region.start, "Keep at least one playable slice");
    Ok(())
}

/// For both bank and groove: absolute half-open source windows on each clock,
/// absolute native cuts in key order, returned cuts relative to engine PCM.
pub(super) fn project_native_ranges(
    native: &Range<usize>,
    native_rate: u32,
    pcm: &Range<usize>,
    rate: u32,
    ranges: &Ranges,
) -> Result<Ranges> {
    check_native(native, ranges)?;
    ensure!(
        (8_000..=192_000).contains(&native_rate)
            && (8_000..=192_000).contains(&rate)
            && (16..=MAX_FRAMES).contains(&pcm.len()),
        "Unsupported sampler rate or window"
    );
    // Round absolute source endpoints half up. Never scale a width or
    // stretch the selection to compensate for a different timeline origin.
    let den = u128::from(native_rate);
    let edge = |n: usize| usize::try_from((n as u128 * u128::from(rate) + den / 2) / den);
    ensure!(
        edge(native.start)? == pcm.start && edge(native.end)? == pcm.end,
        "Native selection does not match the engine PCM window"
    );
    let mut projected = std::array::from_fn(|_| None);
    let mut previous = (native.start, pcm.start);
    for (dst, range) in projected.iter_mut().zip(ranges) {
        let Some(range) = range else { continue };
        let start = if range.start == previous.0 {
            previous.1
        } else {
            edge(range.start)?
        };
        let end = if range.end == native.end {
            pcm.end
        } else {
            edge(range.end)?
        };
        ensure!(
            (range.start == previous.0 || start > previous.1) && end - start >= 16,
            "Slice or gap too short at the render rate"
        );
        *dst = Some(start - pcm.start..end - pcm.start);
        previous = (range.end, end);
    }
    ensure!(
        previous.0 == native.end || previous.1 < pcm.end,
        "Trailing gap too short at the render rate"
    );
    Ok(projected)
}

/// The permanent pad ID within a kit is its MIDI key (60..=75). A deleted
/// pad leaves a hole. Each immutable revision has a distinct playback ID,
/// even for a cut move that shares the same allocation and frame count.
pub struct SliceBank {
    revision: Uuid,
    installations: AtomicU64,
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
}

impl SliceBank {
    // Both workers verify media, channel layout and bounded finite PCM.
    fn build(
        pcm: Arc<Vec<[f32; 2]>>,
        rate: u32,
        ranges: [Option<Range<usize>>; PADS],
        choke: [u8; PADS],
    ) -> Result<Self> {
        Self::build_identified(pcm, rate, ranges, choke, [None; PADS])
    }

    fn build_identified(
        pcm: Arc<Vec<[f32; 2]>>,
        rate: u32,
        ranges: [Option<Range<usize>>; PADS],
        choke: [u8; PADS],
        ids: [Option<Uuid>; PADS],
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
            pads[i] = Some(Pad {
                id: ids[i].unwrap_or_else(Uuid::new_v4),
                range,
                attack,
            });
        }
        ensure!(end != 0, "Keep at least one playable slice");
        Ok(Self {
            revision: Uuid::new_v4(),
            installations: AtomicU64::new(0),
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

    /// Stable across boundary moves and re-projection, unlike playback revision.
    pub fn slice_id(&self, key: u8) -> Option<Uuid> {
        Some(self.pads.get(slot(key)?)?.as_ref()?.id)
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
        check_references(&ranges, references)?;
        let ids = self.pads.each_ref().map(|p| p.as_ref().map(|p| p.id));
        Self::build_identified(Arc::clone(&self.pcm), self.rate, ranges, self.choke, ids)
    }

    /// Create off callback, once per installation. Reuse across Stop/repress.
    /// Exhaustion leaves the new set silent instead of recycling a press ID.
    pub fn voices(&self) -> Voices {
        Voices {
            revision: self.revision,
            installation: self
                .installations
                .try_update(Relaxed, Relaxed, |n| n.checked_add(1))
                .ok(),
            serial: 0,
            slots: [None; PADS],
        }
    }
}

/// Return this token on release. A delayed key-up must not cut a new press
/// of the same key after a retrigger, choke, Stop or reinstallation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Press {
    revision: Uuid,
    installation: u64,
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
    installation: Option<u64>,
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
        let installation = self.installation?;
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
            installation,
            serial,
            key,
        })
    }

    pub fn note_off(&mut self, press: Press) -> bool {
        let Some(target) = slot(press.key).and_then(|i| self.slots.get_mut(i)) else {
            return false;
        };
        if self.revision != press.revision
            || self.installation != Some(press.installation)
            || !target.is_some_and(|v| v.serial == press.serial)
        {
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
