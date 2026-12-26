//! Native polyphonic instrument adapter around the public Manifold
//! `manifold-pack-synth` plucked-string kernel.
//!
//! The crate owns voice allocation, ordered sample-offset events, portable
//! control state, note lifecycle and mixing. It does not copy or fork the
//! waveguide DSP: every audible voice is an upstream
//! [`manifold_pack_synth::plucked_string::PluckedString`] instance.
//!
//! Real-time contract: after [`PreparedInstrument::prepare`] returns,
//! [`PreparedInstrument::process_planar`] performs no heap allocation, locking,
//! file/network I/O, or unbounded work. Events are bounded to
//! [`MAX_EVENTS_PER_BLOCK`] per call and voice count is fixed by preparation.

use manifold_pack_synth::plucked_string::PluckedString;
use serde::{Deserialize, Serialize};
use std::error::Error;
use std::fmt;

/// Manifold node type implemented by this adapter.
pub const TYPE_ID: &str = "manifold/plucked-string";
/// Manifold kernel contract version implemented by this adapter.
pub const TYPE_VERSION: &str = "0.1.0";
/// Portable-state schema version.
pub const STATE_SCHEMA: u32 = 1;
/// Maximum timed events accepted in one audio block.
pub const MAX_EVENTS_PER_BLOCK: usize = 64;
/// Default maximum polyphony. Memory and CPU are reserved at prepare time.
pub const DEFAULT_MAX_VOICES: usize = 16;
/// Largest host block accepted by one prepared instance.
pub const MAX_BLOCK_FRAMES: usize = 8192;
/// Minimum supported output sample rate.
pub const MIN_SAMPLE_RATE: f32 = 8_000.0;
/// Maximum supported output sample rate.
pub const MAX_SAMPLE_RATE: f32 = 384_000.0;
/// Pitch-bend range accepted by the adapter, in semitones.
pub const PITCH_BEND_RANGE_SEMITONES: f32 = 2.0;
/// Fixed wrapper release time after note-off or pedal-up.
pub const RELEASE_SECONDS: f32 = 0.080;

/// Convert a fractional MIDI note number to Hz using twelve-tone equal
/// temperament. This conversion is part of the voice driver, not a saved knob.
#[inline]
pub fn midi_frequency_hz(pitch_midi: f32) -> f32 {
    440.0 * ((pitch_midi - 69.0) / 12.0).exp2()
}

/// Convert Hz to fractional MIDI note number.
#[inline]
pub fn frequency_midi_hz(freq_hz: f32) -> f32 {
    69.0 + 12.0 * (freq_hz / 440.0).log2()
}

/// Adapter expression and lifecycle capabilities.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Capabilities {
    /// Ordered sample-offset note/pedal/panic/reset/control events.
    pub sample_accurate_events: bool,
    /// Sustain-pedal hold and pedal-up release are supported.
    pub sustain_pedal: bool,
    /// Channel pitch bend is supported up to this absolute semitone range.
    pub pitch_bend_semitones: Option<f32>,
    /// Channel/polyphonic pressure is explicitly not implemented.
    pub pressure: bool,
    /// Modulation wheel is explicitly not implemented.
    pub mod_wheel: bool,
}

/// Runtime capabilities for interface v1.
pub const CAPABILITIES: Capabilities = Capabilities {
    sample_accurate_events: true,
    sustain_pedal: true,
    pitch_bend_semitones: Some(PITCH_BEND_RANGE_SEMITONES),
    pressure: false,
    mod_wheel: false,
};

/// Stable public control descriptor. Keys are plain finite f32 values, never
/// normalized host values. Kernel parameter zero (`freqHz`) and eight
/// (`trigger`) intentionally have no descriptor here because they are owned by
/// the voice driver.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ControlDescriptor {
    pub key: &'static str,
    pub kernel_id: u32,
    pub minimum: f32,
    pub maximum: f32,
    pub default: f32,
    pub initially_automatable: bool,
}

/// Canonical control descriptors in kernel-ID order.
pub const CONTROL_DESCRIPTORS: [ControlDescriptor; 7] = [
    ControlDescriptor {
        key: "decay",
        kernel_id: 1,
        minimum: 0.05,
        maximum: 20.0,
        default: 2.5,
        initially_automatable: true,
    },
    ControlDescriptor {
        key: "brightness",
        kernel_id: 2,
        minimum: 0.0,
        maximum: 1.0,
        default: 0.72,
        initially_automatable: true,
    },
    ControlDescriptor {
        key: "pickPosition",
        kernel_id: 3,
        minimum: 0.05,
        maximum: 0.95,
        default: 0.22,
        initially_automatable: false,
    },
    ControlDescriptor {
        key: "stiffness",
        kernel_id: 4,
        minimum: 0.0,
        maximum: 0.95,
        default: 0.12,
        initially_automatable: false,
    },
    ControlDescriptor {
        key: "bowPressure",
        kernel_id: 5,
        minimum: 0.0,
        maximum: 1.0,
        default: 0.0,
        initially_automatable: false,
    },
    ControlDescriptor {
        key: "stereoWidth",
        kernel_id: 6,
        minimum: 0.0,
        maximum: 1.0,
        default: 0.35,
        initially_automatable: false,
    },
    ControlDescriptor {
        key: "level",
        kernel_id: 7,
        minimum: 0.0,
        maximum: 2.0,
        default: 0.85,
        initially_automatable: false,
    },
];

fn descriptor(key: &str) -> Option<&'static ControlDescriptor> {
    CONTROL_DESCRIPTORS.iter().find(|entry| entry.key == key)
}

/// Seven portable plain-value controls.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ControlValues {
    pub decay: f32,
    pub brightness: f32,
    pub pick_position: f32,
    pub stiffness: f32,
    pub bow_pressure: f32,
    pub stereo_width: f32,
    pub level: f32,
}

impl Default for ControlValues {
    fn default() -> Self {
        Self {
            decay: 2.5,
            brightness: 0.72,
            pick_position: 0.22,
            stiffness: 0.12,
            bow_pressure: 0.0,
            stereo_width: 0.35,
            level: 0.85,
        }
    }
}

impl ControlValues {
    /// Validate finite in-range plain control values.
    pub fn validate(&self) -> Result<(), ControlError> {
        for entry in CONTROL_DESCRIPTORS.iter() {
            let value = self.get(entry.key).expect("descriptor key is complete");
            validate_control(entry, value)?;
        }
        Ok(())
    }

    /// Read a validated control by stable key.
    pub fn get(&self, key: &str) -> Option<f32> {
        match key {
            "decay" => Some(self.decay),
            "brightness" => Some(self.brightness),
            "pickPosition" => Some(self.pick_position),
            "stiffness" => Some(self.stiffness),
            "bowPressure" => Some(self.bow_pressure),
            "stereoWidth" => Some(self.stereo_width),
            "level" => Some(self.level),
            _ => None,
        }
    }

    /// Write a validated control by stable key.
    pub fn set(&mut self, key: &str, value: f32) -> Result<(), ControlError> {
        let entry = descriptor(key).ok_or(ControlError::UnknownKey)?;
        validate_control(entry, value)?;
        match entry.key {
            "decay" => self.decay = value,
            "brightness" => self.brightness = value,
            "pickPosition" => self.pick_position = value,
            "stiffness" => self.stiffness = value,
            "bowPressure" => self.bow_pressure = value,
            "stereoWidth" => self.stereo_width = value,
            "level" => self.level = value,
            _ => unreachable!("descriptor table is complete"),
        }
        Ok(())
    }

    fn as_kernel_array(&self) -> [(u32, f32); 7] {
        // Kernel level is a purely linear final output multiplication. Keep it
        // at unity and apply the portable level in the voice mix instead: this
        // is mathematically the same control mapping, but prevents a zero host
        // level from looking like silence to the kernel's internal idle cleanup
        // and erasing a ringing waveguide before level becomes nonzero again.
        [
            (1, self.decay),
            (2, self.brightness),
            (3, self.pick_position),
            (4, self.stiffness),
            (5, self.bow_pressure),
            (6, self.stereo_width),
            (7, 1.0),
        ]
    }
}

fn validate_control(entry: &ControlDescriptor, value: f32) -> Result<(), ControlError> {
    if !value.is_finite() {
        return Err(ControlError::NonFinite { key: entry.key });
    }
    if !(entry.minimum..=entry.maximum).contains(&value) {
        return Err(ControlError::OutOfRange {
            key: entry.key,
            value,
            minimum: entry.minimum,
            maximum: entry.maximum,
        });
    }
    Ok(())
}

/// Control validation failure.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ControlError {
    UnknownKey,
    NonFinite {
        key: &'static str,
    },
    OutOfRange {
        key: &'static str,
        value: f32,
        minimum: f32,
        maximum: f32,
    },
}

impl fmt::Display for ControlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::UnknownKey => write!(f, "unknown Manifold control key"),
            Self::NonFinite { key } => write!(f, "control {key} is not finite"),
            Self::OutOfRange {
                key,
                value,
                minimum,
                maximum,
            } => write!(
                f,
                "control {key} value {value} is outside {minimum}..={maximum}"
            ),
        }
    }
}
impl Error for ControlError {}

/// Preparation-time configuration. All allocation happens while constructing
/// a prepared instance with this config.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PrepareConfig {
    pub sample_rate: f32,
    pub max_frames: usize,
    pub max_voices: usize,
}

impl PrepareConfig {
    pub fn new(sample_rate: f32, max_frames: usize) -> Self {
        Self {
            sample_rate,
            max_frames,
            max_voices: DEFAULT_MAX_VOICES,
        }
    }

    pub fn with_max_voices(mut self, max_voices: usize) -> Self {
        self.max_voices = max_voices;
        self
    }
}

/// Invalid preparation input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrepareError {
    InvalidSampleRate,
    InvalidMaxFrames,
    InvalidVoiceCount,
}

impl fmt::Display for PrepareError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidSampleRate => write!(f, "invalid sample rate"),
            Self::InvalidMaxFrames => write!(f, "invalid maximum frame count"),
            Self::InvalidVoiceCount => write!(f, "invalid voice count"),
        }
    }
}
impl Error for PrepareError {}

/// One ordered event in a block. Offsets are relative to the first output
/// frame and must be nondecreasing in input order.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimedEvent {
    pub sample_offset: u32,
    pub event: InstrumentEvent,
}

impl TimedEvent {
    pub const fn new(sample_offset: u32, event: InstrumentEvent) -> Self {
        Self {
            sample_offset,
            event,
        }
    }
}

/// Host-neutral instrument event. Occurrence IDs are stable host-generated
/// note identities; a note-off targets exactly one occurrence, never a shared
/// pitch lane.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum InstrumentEvent {
    NoteOn {
        occurrence_id: u64,
        pitch_midi: f32,
        velocity: f32,
    },
    /// Start a bowed note using the upstream continuous bow-pressure input
    /// only; no pluck burst is generated. Velocity linearly scales this
    /// voice's bow pressure for the life of the occurrence.
    BowNoteOn {
        occurrence_id: u64,
        pitch_midi: f32,
        velocity: f32,
    },
    NoteOff {
        occurrence_id: u64,
    },
    SetControl {
        key: &'static str,
        value: f32,
    },
    PitchBend {
        semitones: f32,
    },
    SustainPedal {
        down: bool,
    },
    /// Explicitly recognized and refused: pressure is not implemented.
    Pressure {
        value: f32,
    },
    /// Explicitly recognized and refused: modulation wheel is not implemented.
    ModWheel {
        value: f32,
    },
    /// Immediate all-sound-off at this sample offset.
    Panic,
    /// Reset voice/runtime state at this sample offset while retaining the
    /// current portable control values.
    Reset,
}

/// Per-block processing report. Counts are deterministic adapter diagnostics;
/// they are not host automation or musical state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProcessReport {
    pub frames: usize,
    pub events_applied: usize,
    pub notes_started: usize,
    pub notes_released: usize,
    pub voices_stolen: usize,
    pub voices_active_at_end: usize,
}

/// Processing validation failure. Construction is allocation-free.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ProcessError {
    OutputLengthMismatch {
        left: usize,
        right: usize,
    },
    TooManyFrames {
        frames: usize,
        maximum: usize,
    },
    TooManyEvents {
        events: usize,
        maximum: usize,
    },
    UnorderedEvents {
        index: usize,
    },
    EventOutOfRange {
        index: usize,
        offset: u32,
        frames: usize,
    },
    InvalidOccurrenceId {
        index: usize,
    },
    DuplicateOccurrenceId {
        index: usize,
        occurrence_id: u64,
    },
    InvalidPitch {
        index: usize,
        pitch_midi: f32,
    },
    UnsupportedPitch {
        index: usize,
        pitch_midi: f32,
        frequency_hz: f32,
    },
    InvalidVelocity {
        index: usize,
        velocity: f32,
    },
    InvalidControl {
        index: usize,
    },
    InvalidPitchBend {
        index: usize,
        semitones: f32,
    },
    UnsupportedPitchBend {
        index: usize,
        semitones: f32,
    },
    UnsupportedPressure {
        index: usize,
    },
    UnsupportedModWheel {
        index: usize,
    },
}

impl fmt::Display for ProcessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::OutputLengthMismatch { left, right } => {
                write!(f, "output channel lengths differ: {left} vs {right}")
            }
            Self::TooManyFrames { frames, maximum } => {
                write!(f, "block has {frames} frames, maximum {maximum}")
            }
            Self::TooManyEvents { events, maximum } => {
                write!(f, "block has {events} events, maximum {maximum}")
            }
            Self::UnorderedEvents { index } => write!(f, "event {index} is out of order"),
            Self::EventOutOfRange {
                index,
                offset,
                frames,
            } => write!(
                f,
                "event {index} offset {offset} is outside {frames} frames"
            ),
            Self::InvalidOccurrenceId { index } => {
                write!(f, "event {index} has occurrence ID zero")
            }
            Self::DuplicateOccurrenceId {
                index,
                occurrence_id,
            } => write!(
                f,
                "event {index} duplicates active occurrence ID {occurrence_id}"
            ),
            Self::InvalidPitch { index, pitch_midi } => {
                write!(f, "event {index} pitch {pitch_midi} is not finite")
            }
            Self::UnsupportedPitch {
                index,
                pitch_midi,
                frequency_hz,
            } => write!(
                f,
                "event {index} pitch {pitch_midi} / {frequency_hz} Hz is outside the supported range"
            ),
            Self::InvalidVelocity { index, velocity } => {
                write!(f, "event {index} velocity {velocity} is outside 0..=1")
            }
            Self::InvalidControl { index } => write!(f, "event {index} has an invalid control"),
            Self::InvalidPitchBend { index, semitones } => write!(
                f,
                "event {index} pitch bend {semitones} is outside ±{PITCH_BEND_RANGE_SEMITONES} semitones"
            ),
            Self::UnsupportedPitchBend { index, semitones } => write!(
                f,
                "event {index} pitch bend {semitones} would move an active or incoming voice outside the supported range"
            ),
            Self::UnsupportedPressure { index } => {
                write!(f, "event {index} uses unsupported pressure input")
            }
            Self::UnsupportedModWheel { index } => {
                write!(f, "event {index} uses unsupported modulation-wheel input")
            }
        }
    }
}
impl Error for ProcessError {}

/// Exact core portable state fixture.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PortableState {
    schema: u32,
    type_id: String,
    version: String,
    values: ControlValues,
}

/// Portable-state failure.
#[derive(Debug, Clone, PartialEq)]
pub enum StateError {
    Malformed(String),
    WrongSchema(u32),
    WrongType(String),
    WrongVersion(String),
    InvalidControls(ControlError),
}

impl fmt::Display for StateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed(message) => write!(f, "malformed portable state: {message}"),
            Self::WrongSchema(schema) => write!(f, "unsupported portable-state schema {schema}"),
            Self::WrongType(type_id) => write!(f, "unsupported portable-state type {type_id}"),
            Self::WrongVersion(version) => {
                write!(f, "unsupported portable-state version {version}")
            }
            Self::InvalidControls(error) => write!(f, "invalid portable controls: {error}"),
        }
    }
}
impl Error for StateError {}

struct Voice {
    kernel: PluckedString,
    scratch_l: Vec<f32>,
    scratch_r: Vec<f32>,
    active: bool,
    occurrence_id: u64,
    pitch_midi: f32,
    base_frequency_hz: f32,
    start_order: u64,
    held: bool,
    sustained: bool,
    release_left: usize,
    gain: f32,
    release_step: f32,
    bow_pressure_scale: f32,
}

impl Voice {
    fn new(sample_rate: f32, max_frames: usize) -> Self {
        Self {
            kernel: PluckedString::new(sample_rate, manifold_pack_synth::plucked_string::DEFAULTS),
            scratch_l: vec![0.0; max_frames],
            scratch_r: vec![0.0; max_frames],
            active: false,
            occurrence_id: 0,
            pitch_midi: 69.0,
            base_frequency_hz: 440.0,
            start_order: 0,
            held: false,
            sustained: false,
            release_left: 0,
            gain: 0.0,
            release_step: 0.0,
            bow_pressure_scale: 1.0,
        }
    }
}

/// Prepared RT-safe polyphonic Manifold plucked-string instrument.
///
/// Constructing this type performs all heap allocation. The prepared value is
/// deliberately neither `Sync` nor thread-safe; hosts own cross-thread
/// publication and must call methods from one render owner at a time.
pub struct PreparedInstrument {
    sample_rate: f32,
    max_frames: usize,
    voices: Vec<Voice>,
    controls: ControlValues,
    sustain_down: bool,
    pitch_bend_semitones: f32,
    next_start_order: u64,
    release_samples: usize,
}

impl PreparedInstrument {
    /// Allocate and prepare an instrument off the audio thread.
    pub fn prepare(config: PrepareConfig) -> Result<Self, PrepareError> {
        if !config.sample_rate.is_finite()
            || !(MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE).contains(&config.sample_rate)
        {
            return Err(PrepareError::InvalidSampleRate);
        }
        if config.max_frames == 0 || config.max_frames > MAX_BLOCK_FRAMES {
            return Err(PrepareError::InvalidMaxFrames);
        }
        if config.max_voices == 0 || config.max_voices > 32 {
            return Err(PrepareError::InvalidVoiceCount);
        }
        let mut voices = Vec::with_capacity(config.max_voices);
        for _ in 0..config.max_voices {
            voices.push(Voice::new(config.sample_rate, config.max_frames));
        }
        let release_samples = ((config.sample_rate * RELEASE_SECONDS).round() as usize).max(1);
        Ok(Self {
            sample_rate: config.sample_rate,
            max_frames: config.max_frames,
            voices,
            controls: ControlValues::default(),
            sustain_down: false,
            pitch_bend_semitones: 0.0,
            next_start_order: 1,
            release_samples,
        })
    }

    /// Runtime capability flags.
    pub const fn capabilities(&self) -> Capabilities {
        CAPABILITIES
    }

    /// Exact unclamped upstream fundamental frequency range at the prepared
    /// sample rate.
    pub fn supported_freq_range_hz(&self) -> (f32, f32) {
        PluckedString::supported_freq_range_hz(self.sample_rate)
    }

    /// Exact unbent pitch range supported by the upstream waveguide as
    /// fractional MIDI notes. A current nonzero bend narrows the immediately
    /// playable range; use [`Self::playable_pitch_range_midi`] for that domain.
    pub fn supported_pitch_range_midi(&self) -> (f32, f32) {
        let (minimum, maximum) = self.supported_freq_range_hz();
        (frequency_midi_hz(minimum), frequency_midi_hz(maximum))
    }

    /// Exact fractional-MIDI attack domain under the currently pending pitch
    /// bend. Note-on validation uses this effective domain rather than the
    /// unbent kernel domain, so a pre-existing bend cannot silently clamp.
    pub fn playable_pitch_range_midi(&self) -> (f32, f32) {
        let (minimum, maximum) = self.supported_freq_range_hz();
        let bend_factor = (self.pitch_bend_semitones / 12.0).exp2();
        (
            frequency_midi_hz(minimum / bend_factor),
            frequency_midi_hz(maximum / bend_factor),
        )
    }

    /// Validate one pitch without rendering, accounting for the currently
    /// pending pitch bend. Returns the effective bent frequency on success.
    pub fn validate_pitch(&self, pitch_midi: f32) -> Result<f32, ProcessError> {
        self.validate_effective_pitch(usize::MAX, pitch_midi, self.pitch_bend_semitones)
    }

    fn frequency_supported(&self, frequency_hz: f32) -> bool {
        let (minimum, maximum) = self.supported_freq_range_hz();
        (minimum..=maximum).contains(&frequency_hz)
    }

    fn validate_effective_pitch(
        &self,
        index: usize,
        pitch_midi: f32,
        bend_semitones: f32,
    ) -> Result<f32, ProcessError> {
        if !pitch_midi.is_finite() {
            return Err(ProcessError::InvalidPitch { index, pitch_midi });
        }
        let frequency_hz = bent_frequency(midi_frequency_hz(pitch_midi), bend_semitones);
        if !self.frequency_supported(frequency_hz) {
            return Err(ProcessError::UnsupportedPitch {
                index,
                pitch_midi,
                frequency_hz,
            });
        }
        Ok(frequency_hz)
    }

    /// Current portable control values.
    pub fn controls(&self) -> ControlValues {
        self.controls
    }

    /// Set one control outside the render stream. Hosts normally prefer
    /// sample-offset `SetControl` events for render-time changes.
    pub fn set_control(&mut self, key: &str, value: f32) -> Result<(), ControlError> {
        self.controls.set(key, value)?;
        self.apply_controls_to_voices();
        Ok(())
    }

    /// Encode the exact schema-1 portable core state.
    pub fn encode_state(&self) -> String {
        serde_json::to_string(&PortableState {
            schema: STATE_SCHEMA,
            type_id: TYPE_ID.to_owned(),
            version: TYPE_VERSION.to_owned(),
            values: self.controls,
        })
        .expect("portable state serialization cannot fail")
    }

    /// Apply schema-1 portable control state. Unknown versions/types and
    /// invalid values are refused before mutation.
    pub fn apply_state(&mut self, encoded: &str) -> Result<(), StateError> {
        let state: PortableState = serde_json::from_str(encoded)
            .map_err(|error| StateError::Malformed(error.to_string()))?;
        if state.schema != STATE_SCHEMA {
            return Err(StateError::WrongSchema(state.schema));
        }
        if state.type_id != TYPE_ID {
            return Err(StateError::WrongType(state.type_id));
        }
        if state.version != TYPE_VERSION {
            return Err(StateError::WrongVersion(state.version));
        }
        state
            .values
            .validate()
            .map_err(StateError::InvalidControls)?;
        self.controls = state.values;
        self.apply_controls_to_voices();
        Ok(())
    }

    /// Fixed voice count reserved at prepare time.
    pub fn max_voices(&self) -> usize {
        self.voices.len()
    }

    /// Fixed maximum block size reserved at prepare time.
    pub fn max_frames(&self) -> usize {
        self.max_frames
    }

    /// Process one block with ordered sample-offset events into exactly matched
    /// planar stereo output slices. Existing output is overwritten for valid
    /// calls. Invalid input is rejected before any rendering or mutation.
    pub fn process_planar(
        &mut self,
        events: &[TimedEvent],
        output: [&mut [f32]; 2],
    ) -> Result<ProcessReport, ProcessError> {
        let [out_l, out_r] = output;
        let frames = out_l.len();
        if frames != out_r.len() {
            return Err(ProcessError::OutputLengthMismatch {
                left: frames,
                right: out_r.len(),
            });
        }
        if frames > self.max_frames {
            return Err(ProcessError::TooManyFrames {
                frames,
                maximum: self.max_frames,
            });
        }
        self.validate_events(events, frames)?;

        out_l[..frames].fill(0.0);
        out_r[..frames].fill(0.0);

        let mut report = ProcessReport {
            frames,
            ..ProcessReport::default()
        };
        let mut event_index = 0usize;
        let mut position = 0usize;
        while position < frames {
            while event_index < events.len()
                && events[event_index].sample_offset as usize == position
            {
                self.apply_event(events[event_index].event, &mut report);
                report.events_applied += 1;
                event_index += 1;
            }
            let next_position = if event_index < events.len() {
                events[event_index].sample_offset as usize
            } else {
                frames
            };
            if next_position > position {
                self.render_segment(position, next_position, out_l, out_r);
            }
            position = next_position;
        }
        report.voices_active_at_end = self.voices.iter().filter(|voice| voice.active).count();
        Ok(report)
    }

    fn validate_events(&self, events: &[TimedEvent], frames: usize) -> Result<(), ProcessError> {
        if events.len() > MAX_EVENTS_PER_BLOCK {
            return Err(ProcessError::TooManyEvents {
                events: events.len(),
                maximum: MAX_EVENTS_PER_BLOCK,
            });
        }
        let mut previous = 0u32;
        let mut validation_bend = self.pitch_bend_semitones;
        let mut prior_voices_live = self.voices.iter().any(|voice| voice.active);
        let mut batch_base_frequencies = [0.0f32; MAX_EVENTS_PER_BLOCK];
        let mut batch_count = 0usize;
        for (index, timed) in events.iter().enumerate() {
            if index > 0 && timed.sample_offset < previous {
                return Err(ProcessError::UnorderedEvents { index });
            }
            previous = timed.sample_offset;
            if timed.sample_offset as usize >= frames {
                return Err(ProcessError::EventOutOfRange {
                    index,
                    offset: timed.sample_offset,
                    frames,
                });
            }
            match timed.event {
                InstrumentEvent::NoteOn {
                    occurrence_id,
                    pitch_midi,
                    velocity,
                }
                | InstrumentEvent::BowNoteOn {
                    occurrence_id,
                    pitch_midi,
                    velocity,
                } => {
                    if occurrence_id == 0 {
                        return Err(ProcessError::InvalidOccurrenceId { index });
                    }
                    if events[..index].iter().any(|prior| {
                        matches!(
                            prior.event,
                            InstrumentEvent::NoteOn {
                                occurrence_id: prior_id,
                                ..
                            } | InstrumentEvent::BowNoteOn {
                                occurrence_id: prior_id,
                                ..
                            } if prior_id == occurrence_id
                        )
                    }) || self
                        .voices
                        .iter()
                        .any(|voice| voice.active && voice.occurrence_id == occurrence_id)
                    {
                        return Err(ProcessError::DuplicateOccurrenceId {
                            index,
                            occurrence_id,
                        });
                    }
                    self.validate_effective_pitch(index, pitch_midi, validation_bend)?;
                    if !velocity.is_finite() || velocity <= 0.0 || velocity > 1.0 {
                        return Err(ProcessError::InvalidVelocity { index, velocity });
                    }
                    batch_base_frequencies[batch_count] = midi_frequency_hz(pitch_midi);
                    batch_count += 1;
                }
                InstrumentEvent::NoteOff { occurrence_id } => {
                    if occurrence_id == 0 {
                        return Err(ProcessError::InvalidOccurrenceId { index });
                    }
                }
                InstrumentEvent::SetControl { key, value } => {
                    let Some(entry) = descriptor(key) else {
                        return Err(ProcessError::InvalidControl { index });
                    };
                    if validate_control(entry, value).is_err() {
                        return Err(ProcessError::InvalidControl { index });
                    }
                }
                InstrumentEvent::PitchBend { semitones } => {
                    if !semitones.is_finite() || semitones.abs() > PITCH_BEND_RANGE_SEMITONES {
                        return Err(ProcessError::InvalidPitchBend { index, semitones });
                    }
                    let active_would_clamp = prior_voices_live
                        && self.voices.iter().any(|voice| {
                            voice.active
                                && !self.frequency_supported(bent_frequency(
                                    voice.base_frequency_hz,
                                    semitones,
                                ))
                        });
                    let incoming_would_clamp =
                        batch_base_frequencies[..batch_count]
                            .iter()
                            .any(|&base_frequency| {
                                !self.frequency_supported(bent_frequency(base_frequency, semitones))
                            });
                    if active_would_clamp || incoming_would_clamp {
                        return Err(ProcessError::UnsupportedPitchBend { index, semitones });
                    }
                    validation_bend = semitones;
                }
                InstrumentEvent::Pressure { .. } => {
                    return Err(ProcessError::UnsupportedPressure { index });
                }
                InstrumentEvent::ModWheel { .. } => {
                    return Err(ProcessError::UnsupportedModWheel { index });
                }
                InstrumentEvent::SustainPedal { .. } => {}
                InstrumentEvent::Panic => {
                    prior_voices_live = false;
                    batch_count = 0;
                }
                InstrumentEvent::Reset => {
                    prior_voices_live = false;
                    batch_count = 0;
                    validation_bend = 0.0;
                }
            }
        }
        Ok(())
    }

    fn apply_controls_to_voices(&mut self) {
        let controls = self.controls;
        for voice in &mut self.voices {
            if voice.active {
                for (id, value) in controls.as_kernel_array() {
                    let value = if id == 5 {
                        value * voice.bow_pressure_scale
                    } else {
                        value
                    };
                    voice.kernel.set_parameter(id, value);
                }
            }
        }
    }

    fn apply_event(&mut self, event: InstrumentEvent, report: &mut ProcessReport) {
        match event {
            InstrumentEvent::NoteOn {
                occurrence_id,
                pitch_midi,
                velocity,
            } => {
                let stolen = self.start_voice(occurrence_id, pitch_midi, velocity, false);
                report.notes_started += 1;
                report.voices_stolen += usize::from(stolen);
            }
            InstrumentEvent::BowNoteOn {
                occurrence_id,
                pitch_midi,
                velocity,
            } => {
                let stolen = self.start_voice(occurrence_id, pitch_midi, velocity, true);
                report.notes_started += 1;
                report.voices_stolen += usize::from(stolen);
            }
            InstrumentEvent::NoteOff { occurrence_id } => {
                if let Some(voice) = self
                    .voices
                    .iter_mut()
                    .find(|voice| voice.active && voice.occurrence_id == occurrence_id)
                {
                    voice.held = false;
                    if self.sustain_down {
                        voice.sustained = true;
                    } else {
                        start_release(voice, self.release_samples);
                        report.notes_released += 1;
                    }
                }
            }
            InstrumentEvent::SetControl { key, value } => {
                // Validation ran before mutation. If internal consistency is ever
                // violated, fail inertly rather than panicking in the render path.
                if self.controls.set(key, value).is_ok() {
                    self.apply_controls_to_voices();
                }
            }
            InstrumentEvent::PitchBend { semitones } => {
                self.pitch_bend_semitones = semitones;
                for voice in &mut self.voices {
                    if voice.active {
                        voice
                            .kernel
                            .set_parameter(0, bent_frequency(voice.base_frequency_hz, semitones));
                    }
                }
            }
            InstrumentEvent::SustainPedal { down } => {
                let was_down = self.sustain_down;
                self.sustain_down = down;
                if was_down && !down {
                    for voice in &mut self.voices {
                        if voice.active && voice.sustained {
                            voice.sustained = false;
                            start_release(voice, self.release_samples);
                            report.notes_released += 1;
                        }
                    }
                }
            }
            InstrumentEvent::Pressure { .. } | InstrumentEvent::ModWheel { .. } => {
                // Validation refuses these expressions before rendering. Keep the
                // render path inert rather than relying on a panic-only invariant.
            }
            InstrumentEvent::Panic => {
                for voice in &mut self.voices {
                    voice.active = false;
                }
            }
            InstrumentEvent::Reset => {
                // Inactive voices are never rendered and are fully reset lazily
                // before reuse, so reset is bounded voice bookkeeping rather than
                // a large waveguide scrub inside the audio callback.
                for voice in &mut self.voices {
                    voice.active = false;
                }
                self.sustain_down = false;
                self.pitch_bend_semitones = 0.0;
            }
        }
    }

    fn start_voice(
        &mut self,
        occurrence_id: u64,
        pitch_midi: f32,
        velocity: f32,
        bowed: bool,
    ) -> bool {
        let index = self.select_voice_index();
        let stolen = self.voices[index].active;
        let base_frequency_hz = midi_frequency_hz(pitch_midi);
        let controls = self.controls;
        let order = self.next_start_order;
        self.next_start_order = self.next_start_order.wrapping_add(1);
        let bend = self.pitch_bend_semitones;
        let bow_pressure_scale = if bowed { velocity } else { 1.0 };
        let voice = &mut self.voices[index];
        voice.kernel.reset();
        for (id, value) in controls.as_kernel_array() {
            let value = if id == 5 {
                value * bow_pressure_scale
            } else {
                value
            };
            voice.kernel.set_parameter(id, value);
        }
        voice
            .kernel
            .set_parameter(0, bent_frequency(base_frequency_hz, bend));
        if !bowed {
            voice.kernel.pluck(velocity);
        }
        voice.active = true;
        voice.occurrence_id = occurrence_id;
        voice.pitch_midi = pitch_midi;
        voice.base_frequency_hz = base_frequency_hz;
        voice.start_order = order;
        voice.held = true;
        voice.sustained = false;
        voice.release_left = 0;
        voice.gain = 1.0;
        voice.release_step = 0.0;
        voice.bow_pressure_scale = bow_pressure_scale;
        stolen
    }

    fn select_voice_index(&self) -> usize {
        if let Some(index) = self.voices.iter().position(|voice| !voice.active) {
            return index;
        }
        let mut selected = 0usize;
        let mut best_key = (u8::MAX, u64::MAX);
        for (index, voice) in self.voices.iter().enumerate() {
            // Released voices are stolen before held/sustained voices; inside
            // each class the oldest start order wins. Index order is the final
            // deterministic tie-breaker.
            let class = if voice.release_left != 0 {
                0
            } else if voice.sustained {
                1
            } else {
                2
            };
            let key = (class, voice.start_order);
            if index == 0 || key < best_key {
                selected = index;
                best_key = key;
            }
        }
        selected
    }

    fn render_segment(&mut self, start: usize, end: usize, out_l: &mut [f32], out_r: &mut [f32]) {
        let frames = end - start;
        let output_level = self.controls.level;
        for voice in &mut self.voices {
            if !voice.active {
                continue;
            }
            let Voice {
                kernel,
                scratch_l,
                scratch_r,
                active,
                release_left,
                gain,
                release_step,
                ..
            } = voice;
            kernel.process_planar(
                None,
                None,
                [&mut scratch_l[..frames], &mut scratch_r[..frames]],
            );
            let mut current_gain = *gain;
            // Keep the existing gain ramp, but use an integer deadline: f32
            // subtraction can leave nonzero gain after the last release frame.
            let releasing = *release_left != 0;
            let audible = if releasing {
                frames.min(*release_left)
            } else {
                frames
            };
            for frame in 0..audible {
                let sample_gain = current_gain * output_level;
                out_l[start + frame] += scratch_l[frame] * sample_gain;
                out_r[start + frame] += scratch_r[frame] * sample_gain;
                if releasing {
                    current_gain = (current_gain - *release_step).max(0.0);
                }
            }
            *gain = current_gain;
            if releasing {
                *release_left -= audible;
                if *release_left == 0 {
                    *active = false;
                    *gain = 0.0;
                }
            }
        }
    }
}

fn start_release(voice: &mut Voice, release_samples: usize) {
    if voice.release_left != 0 {
        return;
    }
    voice.release_left = release_samples.max(1);
    voice.held = false;
    voice.sustained = false;
    voice.release_step = voice.gain / voice.release_left as f32;
}

#[inline]
fn bent_frequency(base_frequency_hz: f32, semitones: f32) -> f32 {
    base_frequency_hz * (semitones / 12.0).exp2()
}

/// Original factory preset metadata. JSON payloads are compile-time fixtures,
/// so preset application requires no runtime file access.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactoryPreset {
    pub name: &'static str,
    pub state_json: &'static str,
}

/// Five original interface-v1 presets. They deliberately exercise distinct
/// decay/brightness/pick/stiffness/bow/stereo/level combinations.
pub const FACTORY_PRESETS: [FactoryPreset; 5] = [
    FactoryPreset {
        name: "Nylon Bloom",
        state_json: include_str!("../presets/nylon-bloom.json"),
    },
    FactoryPreset {
        name: "Bright Wire",
        state_json: include_str!("../presets/bright-wire.json"),
    },
    FactoryPreset {
        name: "Deep Hollow",
        state_json: include_str!("../presets/deep-hollow.json"),
    },
    FactoryPreset {
        name: "Glass Bow",
        state_json: include_str!("../presets/glass-bow.json"),
    },
    FactoryPreset {
        name: "Velvet Bow",
        state_json: include_str!("../presets/velvet-bow.json"),
    },
];

/// Apply an original factory preset by exact name.
pub fn apply_factory_preset(
    instrument: &mut PreparedInstrument,
    name: &str,
) -> Result<(), StateError> {
    let preset = FACTORY_PRESETS
        .iter()
        .find(|preset| preset.name == name)
        .ok_or_else(|| StateError::Malformed(format!("unknown factory preset {name}")))?;
    instrument.apply_state(preset.state_json)
}

#[cfg(test)]
mod tests;
