//! Single-owner live Forge instrument for Studio.
//!
//! Prepare a replacement on a worker. Transfer ownership to the audio lane at
//! a block boundary and send the old instrument back for **off-thread drop**.
//! If retirement has no room, defer the swap. No shared renderer, lock, or
//! unsafe generation access is needed. This is independent of score playback.
//!
//! Bridge UI/MIDI via a bounded queue of copyable [`Event`]s. Pass a sorted
//! slice to [`StudioInstrument::process`] or [`StudioInstrument::process_following`]
//! every callback, including empty slices through releases. Split large callbacks
//! into prepared-size chunks, rebasing event offsets; mix the returned planar
//! scratch into the monitor.
//! If the producer loses an event, signal overflow out of band (e.g. atomic
//! flag), discard stale queued events and call [`StudioInstrument::panic`]
//! on the audio lane. Never rely on enqueueing a final key-up in a full queue.

use crate::{
    forge_live::{
        AdapterEvent, BEND, ControlHook, ForgeLiveError, PRESSURE, RenderState, SUSTAIN, WHEEL,
        patch_parameters, push_adapter,
    },
    forge_node::{
        ForgeNode, Hooks,
        lanes::{Lanes, RackInputs},
    },
    forge_patch::RecipeBanks,
    music_rack::MusicRack,
    rack::macro_lanes,
};
use rizz_core::{ConstantTempoMap, NativeInstrumentSlot, TempoBpm, Track};

pub const MAX_FRAMES: usize = 4096;
pub const MAX_EVENTS: usize = crate::forge_live::MAX_HOST_EVENTS;

/// `sample` is a zero-based offset in this block. Match key-up by channel
/// (0..16), pitch (0..128) **and** nonnegative ID. Give overlapping presses
/// distinct IDs; reuse of a still-held ID retriggers that key. For an input
/// without IDs use a constant ID per source. Zero velocity means key-up.
/// Sustain and performance sources are instrument-wide, as in Forge live.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    NoteOn {
        sample: u32,
        channel: u8,
        pitch: u8,
        note_id: i32,
        velocity: f32,
    },
    NoteOff {
        sample: u32,
        channel: u8,
        pitch: u8,
        note_id: i32,
    },
    Sustain {
        sample: u32,
        on: bool,
    },
    /// Unit-range pressure, available to the patch matrix.
    Pressure {
        sample: u32,
        value: f32,
    },
    /// Unit-range modulation wheel.
    Wheel {
        sample: u32,
        value: f32,
    },
    /// Bipolar -1..=1, corresponding to ±2 semitones.
    Bend {
        sample: u32,
        value: f32,
    },
    /// Key-up for all held notes, respecting the pedal.
    AllNotesOff {
        sample: u32,
    },
    /// Clear voices, pedal and performance controls with the node's 1 ms fade.
    Panic {
        sample: u32,
    },
}

impl Event {
    pub fn sample(self) -> u32 {
        match self {
            Self::NoteOn { sample, .. }
            | Self::NoteOff { sample, .. }
            | Self::Sustain { sample, .. }
            | Self::Pressure { sample, .. }
            | Self::Wheel { sample, .. }
            | Self::Bend { sample, .. }
            | Self::AllNotesOff { sample }
            | Self::Panic { sample } => sample,
        }
    }

    fn valid(self) -> bool {
        let key = |channel, pitch, id| channel < 16 && pitch < 128 && id >= 0;
        match self {
            Self::NoteOn {
                channel,
                pitch,
                note_id,
                velocity,
                ..
            } => key(channel, pitch, note_id) && (0.0..=1.0).contains(&velocity),
            Self::NoteOff {
                channel,
                pitch,
                note_id,
                ..
            } => key(channel, pitch, note_id),
            Self::Pressure { value, .. } | Self::Wheel { value, .. } => {
                (0.0..=1.0).contains(&value)
            }
            Self::Bend { value, .. } => (-1.0..=1.0).contains(&value),
            _ => true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessError {
    InvalidBlock,
    InvalidEvent,
    Overflow,
}

/// Sparse plain-value overrides in Forge control order. Default clears all edits.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LiveBases([Option<f32>; 7]);

impl LiveBases {
    /// Compare validated editor snapshots without compiling oscillator tables
    /// or serializing the entire patch on each pointer movement.
    pub fn between(original: &serde_json::Value, draft: &serde_json::Value) -> Option<Self> {
        use rizz_dsp::forge::params::DESCRIPTORS;
        let mut result = Self::default();
        for (index, dst) in result.0.iter_mut().enumerate() {
            let descriptor = &DESCRIPTORS[index];
            let read = |patch: &serde_json::Value| match patch.get("set")?.get(descriptor.key) {
                Some(value) => descriptor.denormalize(value.as_f64()?).map(|v| v as f32),
                None => Some(descriptor.default),
            };
            let after = read(draft)?;
            if after != read(original)? {
                *dst = Some(after);
            }
        }
        Some(result)
    }
}

/// Move this small handle, never clone or share its render state.
pub struct StudioInstrument {
    render: Box<RenderState>,
    node_bases: bool,
    live_bases: LiveBases,
}

enum Clock<'a> {
    Free,
    Rolling(&'a [i64]),
    Stopped(i64),
}

// The score node owns the exact plain bases (including logarithmic ranges).
// A full host ControlHook would overwrite all seven with patch parameters.
struct PerformanceOnly([f32; 3], LiveBases);

impl Hooks for PerformanceOnly {
    fn controls(&mut self, inputs: &mut [rizz_dsp::forge::matrix::TrackInput; 7]) {
        let LiveBases(values) = &self.1;
        for (input, &value) in inputs.iter_mut().zip(values) {
            if let Some(plain) = value {
                input.base_plain = f64::from(plain);
                input.offset = 0.;
            }
        }
    }

    fn performance(&mut self) -> [f32; 3] {
        self.0
    }
}

fn track_rack(track: &Track, follow: bool) -> Result<Option<RackInputs>, String> {
    // Keep the same neutral instrument-chain constraint as BoundSource::live_midi.
    // RackInputs also validates the mappings, stages and direct lane conflicts.
    let Some(rack) = MusicRack::read(track)? else {
        return RackInputs::read(track);
    };
    if rack.bypass {
        return RackInputs::read(track).map(|_| None);
    }
    let [chain] = rack.chains.as_slice() else {
        return Err("Layered racks cannot drive Forge MIDI".into());
    };
    if chain.mute
        || chain.gain_db != 0.
        || chain.pan != 0.
        || chain.keys != [0, 127]
        || chain.velocities != [1, 127]
        || chain.transpose != 0
        || chain.swing != 0.
    {
        return Err("Expected a neutral Forge macro rack".into());
    }
    // With no macro lanes the canonical rack compiler uses each manual value
    // as a constant. Project onto a worker-local copy only when necessary.
    if follow || macro_lanes::Lanes::read(track)?.lanes.is_empty() {
        return RackInputs::read(track);
    }
    let fields = macro_lanes::Lanes::default().apply(track)?;
    RackInputs::read(&track.clone().with_passthrough(fields))
}

fn enabled_patch(track: &Track) -> Result<&str, ForgeLiveError> {
    track
        .native_instrument()
        .filter(|slot| {
            slot.enabled && slot.patch_json.len() <= NativeInstrumentSlot::MAX_PATCH_BYTES
        })
        .map(|slot| slot.patch_json.as_str())
        .ok_or(ForgeLiveError::InvalidPatch)
}

impl StudioInstrument {
    /// Worker only. Bind expanded v1 JSON, build tables, and allocate all
    /// storage before publication. The initial clock runs at the default BPM.
    pub fn prepare(
        patch_json: &str,
        sample_rate: u32,
        max_frames: usize,
    ) -> Result<Self, ForgeLiveError> {
        Self::prepare_with_bases(
            patch_json,
            None,
            Lanes::default(),
            sample_rate,
            max_frames,
            TempoBpm::DEFAULT,
        )
    }

    /// Worker only. Snapshot the enabled native instrument and the manual
    /// Forge rack bases. No score, automation playback or track FX are run.
    pub fn prepare_for_track(
        track: &Track,
        sample_rate: u32,
        max_frames: usize,
    ) -> Result<Self, ForgeLiveError> {
        let patch = enabled_patch(track)?;
        let rack = track_rack(track, false).map_err(|_| ForgeLiveError::InvalidPatch)?;
        Self::prepare_with_bases(
            patch,
            rack,
            Lanes::default(),
            sample_rate,
            max_frames,
            TempoBpm::DEFAULT,
        )
    }

    /// Worker only. Compile a direct instrument's rack and plain automation at
    /// the project tempo, without scheduling its clips. Reprepare on tempo edits.
    pub fn prepare_following(
        track: &Track,
        sample_rate: u32,
        max_frames: usize,
        bpm: f64,
    ) -> Result<Self, ForgeLiveError> {
        let patch = enabled_patch(track)?;
        if !crate::forge_score::live_midi(track) {
            return Err(ForgeLiveError::InvalidPatch);
        }
        let tempo = TempoBpm::new(bpm).map_err(|_| ForgeLiveError::InvalidPatch)?;
        let rack = track_rack(track, true).map_err(|_| ForgeLiveError::InvalidPatch)?;
        let lanes = Lanes::read(track).map_err(|_| ForgeLiveError::InvalidPatch)?;
        lanes
            .check_instrument(
                track
                    .native_instrument()
                    .ok_or(ForgeLiveError::InvalidPatch)?,
            )
            .map_err(|_| ForgeLiveError::InvalidPatch)?;
        Self::prepare_with_bases(patch, rack, lanes, sample_rate, max_frames, tempo)
    }

    fn prepare_with_bases(
        patch_json: &str,
        rack: Option<RackInputs>,
        lanes: Lanes,
        sample_rate: u32,
        max_frames: usize,
        tempo: TempoBpm,
    ) -> Result<Self, ForgeLiveError> {
        if !(1..=MAX_FRAMES).contains(&max_frames) {
            return Err(ForgeLiveError::InvalidPatch);
        }
        let map =
            ConstantTempoMap::new(tempo, sample_rate).map_err(|_| ForgeLiveError::InvalidPatch)?;
        let mut patch = RecipeBanks::default()
            .bind(patch_json)
            .map_err(|_| ForgeLiveError::InvalidPatch)?;
        let node_bases = rack.is_some() || !lanes.lanes.is_empty();
        patch.rack = rack;
        patch.automation = lanes;
        let node = ForgeNode::prepare(map, patch, &[]).map_err(|_| ForgeLiveError::InvalidPatch)?;
        let mut render = Box::new(RenderState::prepared(node, max_frames));
        render.automation.initial = patch_parameters(patch_json);
        Ok(Self {
            render,
            node_bases,
            live_bases: LiveBases::default(),
        })
    }

    /// Replace the preview at a callback boundary without restarting voices.
    pub fn set_live_bases(&mut self, bases: LiveBases) {
        self.live_bases = bases;
    }

    /// Optional project clock anchor for the next sample. Live voices survive
    /// jumps. Without anchors the instrument free-runs, including when stopped.
    pub fn set_transport(&mut self, bpm: f64, sample: i64, quarter_notes: f64) {
        if TempoBpm::new(bpm).is_ok()
            && quarter_notes.is_finite()
            && let Some(node) = &mut self.render.node
        {
            node.set_live_transport(bpm, sample, quarter_notes);
            self.render.frame = sample;
        }
    }

    /// Audio-side proof that event-free rendering will produce silence until
    /// new input. Keep the instrument and its controls; process the next input
    /// block normally. Skipping freezes the free-running frame, so supply the
    /// current transport on restart if continuous musical time is required.
    /// Downstream monitor effects must drain their own tails independently.
    pub fn is_idle(&self) -> bool {
        // All gates are consumed synchronously by segment or release_all.
        // live_events is scratch from the last segment, not a future queue.
        // Both held and pedal-owned keys retain their lane until release.
        let render = &*self.render;
        render.adapter_events.is_empty()
            && render.lanes.lane_key.iter().all(|&key| key == u16::MAX)
            && render.node.as_ref().is_some_and(ForgeNode::studio_idle)
    }

    /// Release even pedal-held keys at the next sample, keeping envelope tails.
    pub fn release_all(&mut self) {
        let render = &mut *self.render;
        render.adapter_events.clear();
        push_adapter(
            render,
            AdapterEvent::Sustain {
                sample: 0,
                on: false,
            },
        );
        push_adapter(render, AdapterEvent::AllNotesOff { sample: 0 });
        render.merge_and_convert(1);
        render.apply_merged_live_events();
        render.adapter_events.clear();
        render.automation.initial[SUSTAIN] = 0.;
    }

    /// Audio-side emergency stop (also suitable for focus loss or queue loss).
    /// Continue processing for the canonical 1 ms transition to silence.
    pub fn panic(&mut self) {
        let render = &mut *self.render;
        render.adapter_events.clear();
        render.live_events.clear();
        render.lanes.clear();
        render.lanes.sustain = false;
        render.automation.initial[SUSTAIN] = 0.;
        render.automation.initial[PRESSURE] = 0.;
        render.automation.initial[WHEEL] = 0.;
        render.automation.initial[BEND] = 0.5;
        if let Some(node) = &mut render.node {
            node.reset_live();
        }
    }

    /// Overwrite equal-length stereo planes. Supply at most [`MAX_EVENTS`]
    /// events in nondecreasing offset order, strictly before the block end.
    /// Equal offsets preserve input order. A malformed or overflowing batch is
    /// rejected as a whole and triggers panic so a lost off cannot strand a key.
    /// A valid-size rejected block still renders the short panic fade.
    pub fn process(
        &mut self,
        events: &[Event],
        left: &mut [f32],
        right: &mut [f32],
    ) -> Result<(), ProcessError> {
        self.process_block(events, None, left, right)
    }

    /// As [`Self::process`], with one arrangement sample per output frame.
    /// Nonnegative positions may jump without retriggering held notes. Negative
    /// positions let the live clock run on while lanes stay at `stopped_at`.
    pub fn process_following(
        &mut self,
        events: &[Event],
        positions: &[i64],
        stopped_at: i64,
        left: &mut [f32],
        right: &mut [f32],
    ) -> Result<(), ProcessError> {
        self.process_block(events, Some((positions, stopped_at)), left, right)
    }

    fn process_block(
        &mut self,
        events: &[Event],
        following: Option<(&[i64], i64)>,
        left: &mut [f32],
        right: &mut [f32],
    ) -> Result<(), ProcessError> {
        let frames = left.len();
        if frames != right.len()
            || frames > self.render.positions.len()
            || match following {
                Some((positions, _)) => positions.len() != frames,
                None => self.render.frame.checked_add(frames as i64).is_none(),
            }
        {
            self.panic();
            left.fill(0.);
            right.fill(0.);
            return Err(ProcessError::InvalidBlock);
        }
        let error = if events.len() > MAX_EVENTS {
            Some(ProcessError::Overflow)
        } else if events
            .iter()
            .any(|e| !e.valid() || e.sample() as usize >= frames)
            || !events.is_sorted_by_key(|e| e.sample())
        {
            Some(ProcessError::InvalidEvent)
        } else {
            None
        };
        let mut events = if error.is_some() {
            self.panic();
            [].iter()
        } else {
            events.iter()
        }
        .peekable();

        // Split on event boundaries so MIDI control steps never interpolate
        // backward from the next callback. Gates within a group all have offset
        // zero, but are seeded at the actual sample by the canonical renderer.
        let mut start = 0;
        while start < frames {
            while let Some(&event) = events.next_if(|e| e.sample() as usize == start) {
                self.queue(event);
            }
            let end = events.peek().map_or(frames, |e| e.sample() as usize);
            if let Some((positions, stopped_at)) = following {
                // A loop or seek is just a different position inside a rolling run.
                for run in positions[start..end].chunk_by(|a, b| a.is_negative() == b.is_negative())
                {
                    let clock = if run.first().is_some_and(|&at| at < 0) {
                        Clock::Stopped(stopped_at)
                    } else {
                        Clock::Rolling(run)
                    };
                    let next = start + run.len();
                    self.segment(clock, &mut left[start..next], &mut right[start..next]);
                    start = next;
                }
            } else {
                self.segment(Clock::Free, &mut left[start..end], &mut right[start..end]);
                start = end;
            }
        }
        error.map_or(Ok(()), Err)
    }

    fn queue(&mut self, event: Event) {
        let gate = match event {
            Event::NoteOn {
                channel,
                pitch,
                note_id,
                velocity,
                ..
            } if velocity > 0. => AdapterEvent::NoteOn {
                sample: 0,
                channel,
                pitch,
                note_id,
                velocity,
            },
            Event::NoteOn {
                channel,
                pitch,
                note_id,
                ..
            }
            | Event::NoteOff {
                channel,
                pitch,
                note_id,
                ..
            } => AdapterEvent::NoteOff {
                sample: 0,
                channel,
                pitch,
                note_id,
            },
            Event::Sustain { on, .. } => AdapterEvent::Sustain { sample: 0, on },
            Event::AllNotesOff { .. } => AdapterEvent::AllNotesOff { sample: 0 },
            Event::Panic { .. } => return self.panic(),
            Event::Wheel { value, .. } => {
                self.render.automation.initial[WHEEL] = f64::from(value);
                return;
            }
            Event::Pressure { value, .. } => {
                self.render.automation.initial[PRESSURE] = f64::from(value);
                return;
            }
            Event::Bend { value, .. } => {
                self.render.automation.initial[BEND] = (f64::from(value) + 1.) * 0.5;
                return;
            }
        };
        push_adapter(&mut self.render, gate);
    }

    fn segment(&mut self, clock: Clock<'_>, left: &mut [f32], right: &mut [f32]) {
        let render = &mut *self.render;
        render.merge_and_convert(left.len() as i32);
        render.adapter_events.clear();
        // The shared runtime seeds every block from its parameter bank. Here
        // sustain is a MIDI edge, so carry its resulting level across segments.
        render.automation.initial[SUSTAIN] = f64::from(render.lanes.sustain);
        if matches!(clock, Clock::Free)
            && !self.node_bases
            && self.live_bases == LiveBases::default()
        {
            render.render_live_block(render.frame, left, right);
        } else if let Some(node) = &mut render.node {
            // Continue free-running from the last rolling frame, never from a
            // negative transport marker or the stationary automation cursor.
            let positions: &[i64] = match clock {
                Clock::Rolling(run) => {
                    if let Some(last) = run.last() {
                        render.frame = last.saturating_add(1);
                    }
                    run
                }
                Clock::Free | Clock::Stopped(_) => {
                    let scratch = &mut render.positions[..left.len()];
                    for position in scratch.iter_mut() {
                        *position = render.frame;
                        render.frame = render.frame.saturating_add(1);
                    }
                    scratch
                }
            };
            let mut hook = PerformanceOnly(
                ControlHook::new(&render.automation).performance(),
                self.live_bases,
            );
            if let Clock::Stopped(at) = clock {
                node.render_live_held(positions, &render.live_events, left, right, &mut hook, at);
            } else {
                node.render_live(positions, &render.live_events, left, right, &mut hook);
            }
        }
    }
}

#[cfg(test)]
mod follow_tests;
#[cfg(test)]
mod idle_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod track_tests;
