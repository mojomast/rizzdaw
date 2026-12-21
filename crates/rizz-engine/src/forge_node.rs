//! Worker-compiled Forge instrument. The host supplies absolute frame positions
//! (including wraps) and retains ownership of the node through retirement.
use rizz_core::{ConstantTempoMap, TimeMap};
use rizz_dsp::{
    forge::{
        Seed,
        env::{Adsr, Env, Envelope, Retrigger},
        filter::{Filter, FilterParams, Mode, PreparedLow, Prewarp, Zdf},
        lfo::{Clock, Frame, Lfo, LfoParams, Modulator, Origin, Rate, Shape},
        matrix::{Destination, Matrix, ModMatrix, Route, Source, Sources, TrackInput},
        osc::{Osc, OscParams, Oscillator, Warp},
        params::{DESCRIPTORS, Descriptor, ParamId, Registry, V1},
        tables::{CYCLE, TableBank, Tables},
        voice::{self, Fade, Gate, StealFade, VoiceId, VoiceManager, VoiceParams, Voices},
    },
    motion::{
        division::{Division, Feel},
        rate_pattern::{RatePattern, StepRate},
    },
};
use std::{
    array,
    hash::{DefaultHasher, Hash, Hasher},
    sync::Arc,
};

pub type Stereo = [f32; 2];
const SLOTS: usize = 32;

pub use crate::forge_score::CompiledNote;
pub mod lanes;

/// One bounded live event, offset in frames relative to the current render block.
/// The adapter owns MIDI identity and sustain policy; this node consumes only
/// deterministic lane gates through the same voice manager as compiled scores.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LiveEvent {
    pub sample: u32,
    pub gate: LiveGate,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LiveGate {
    NoteOn {
        lane: u8,
        key: u8,
        velocity: f32,
    },
    NoteOff {
        lane: u8,
    },
    /// Immediately retire every sounding voice with the normal transition fade.
    Panic,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    InvalidPatch,
    InvalidNote,
    TooManyNotes,
    OverlappingLane,
    ChaseWindowExceeded,
}

/// Pair the immutable DSP bank with a worker-computed identity. Hash the
/// complete recipe before V1 hides the frame count and builds its mip levels.
#[derive(Clone)]
pub struct Bank {
    tables: Arc<Tables>,
    content: blake3::Hash,
}

impl Bank {
    pub fn build(frames: &[[f32; CYCLE]]) -> Option<Self> {
        let tables = Tables::build(frames)?;
        let mut key = blake3::Hasher::new();
        for x in frames.iter().flatten() {
            key.update(&x.to_le_bytes());
        }
        Some(Self {
            tables,
            content: key.finalize(),
        })
    }

    /// Worker-local content identity of the generated source frames,
    /// independent of the bank's name or the address of its cached mip levels.
    /// This is a diagnostic/cache fingerprint only: FFT backend rounding can
    /// make frame bits non-portable, so it must never be serialized or accepted
    /// as recipe session identity.
    pub fn fingerprint(&self) -> blake3::Hash {
        self.content
    }
}

impl std::ops::Deref for Bank {
    type Target = Tables;
    fn deref(&self) -> &Tables {
        &self.tables
    }
}

/// Dense node-local IDs: 0/1 cutoff, 2/3 table position, 4/5 oscillator
/// level, 6 glide seconds. The registry adapter resolves these on the worker.
pub const CONTROLS: usize = rizz_dsp::forge::params::DESTINATIONS;
const ALL_TARGETS: u32 = (1 << CONTROLS) - 1;

/// Worker mapping for unprefixed registry keys. Reject `None` before building
/// a route; raw registry ordinals are not node-local IDs.
pub fn control_id(key: &str) -> Option<ParamId> {
    V1::destination(key)
}

/// M2 addresses add a namespace. Playback, authoring and print workers use
/// the same prefix of the v1 table, in exactly the order of `Patch::bases`.
pub struct Controls;
impl Registry for Controls {
    fn resolve(&self, key: &str) -> Option<ParamId> {
        control_id(key.strip_prefix("forge.")?)
    }
    fn descriptors(&self) -> &[Descriptor] {
        static TABLE: [Descriptor; CONTROLS] = {
            let keys = [
                "forge.filter1.cutoff",
                "forge.filter2.cutoff",
                "forge.osc1.pos",
                "forge.osc2.pos",
                "forge.osc1.level",
                "forge.osc2.level",
                "forge.glide.time",
            ];
            let mut table = [DESCRIPTORS[0]; CONTROLS];
            let mut i = 0;
            while i < CONTROLS {
                table[i] = Descriptor {
                    key: keys[i],
                    ..DESCRIPTORS[i]
                };
                i += 1;
            }
            table
        };
        &TABLE
    }
}

pub struct Patch {
    pub voices: VoiceParams,
    pub tables: [Bank; 2],
    pub oscillators: [OscParams; 2],
    pub levels: Stereo,
    pub filters: [FilterParams; 2],
    pub filter_enabled: [bool; 2],
    pub parallel: bool,
    pub envelopes: [Adsr; 3],
    pub retrigger: [Retrigger; 3],
    pub lfos: [LfoParams; 4],
    /// Off-thread compiled structural timing. Each voice supplies its own note anchor.
    pub patterns: [Option<Box<RatePattern>>; 4],
    /// Worker-owned plain base curves, in ticks until node preparation.
    pub automation: lanes::Lanes,
    pub rack: Option<lanes::RackInputs>,
    pub global: [bool; 4],
    pub macros: [f32; 8],
    pub routes: [Option<Route>; 16],
}

impl Patch {
    /// Worker-only example: transport triplet moving a resonant low-pass.
    pub fn wobble() -> Self {
        let frames = [
            array::from_fn(|i| 2. * i as f32 / CYCLE as f32 - 1.),
            array::from_fn(|i| (std::f32::consts::TAU * i as f32 / CYCLE as f32).sin()),
        ];
        let table = Bank::build(&frames).expect("finite two-frame bank");
        let mut p = Self::defaults([table.clone(), table]);
        p.voices.legato_only = true;
        for osc in &mut p.oscillators {
            osc.detune_cents = 15.;
            osc.spread = 0.85;
            osc.blend = 0.6;
            osc.random = 0.4;
        }
        p.oscillators[0].unison = 3;
        p.oscillators[1].pos = 1.;
        p.levels = [0.75, 0.25];
        p.filters[0].cutoff_hz = 800.;
        p.filters[0].resonance = 0.5;
        p.filters[1].cutoff_hz = 16000.;
        p.filter_enabled[1] = true;
        for env in &mut p.envelopes {
            env.decay_s = 0.12;
        }
        for lfo in &mut p.lfos {
            lfo.rate = Rate::Sync(Division::new(8, Feel::Triplet).expect("1/8T"));
        }
        p.global.fill(true);
        p.routes[0] = Some(Route {
            source: Source::Lfo(1),
            via: None,
            dest: ParamId(0),
            depth: 0.32,
        });
        p
    }

    /// V0 wire defaults, independent of the audition preset and bank recipes.
    pub(crate) fn defaults(tables: [Bank; 2]) -> Self {
        let osc = OscParams {
            pos: 0.,
            warp: Warp::None,
            amount: 0.,
            unison: 1,
            detune_cents: 10.,
            curve: 1.,
            spread: 0.5,
            blend: 0.5,
            random: 0.,
        };
        let filter = FilterParams {
            mode: Mode::Low,
            cascade: false,
            cutoff_hz: 1000.,
            resonance: 0.,
            drive_db: 0.,
            vowel: 0.,
            negative_feedback: false,
        };
        Self {
            voices: VoiceParams {
                mode: voice::Mode::Poly,
                polyphony: 32,
                glide_s: 0.,
                legato_only: false,
                constant_rate: false,
            },
            tables,
            oscillators: [osc; 2],
            levels: [0.5, 0.],
            filters: [filter; 2],
            filter_enabled: [true, false],
            parallel: false,
            envelopes: [Adsr {
                attack_s: 0.005,
                decay_s: 0.2,
                sustain: 0.8,
                release_s: 0.2,
                curves: [0.; 3],
            }; 3],
            retrigger: [Retrigger::Restart; 3],
            lfos: array::from_fn(|_| LfoParams {
                shape: Shape::Sine,
                rate: Rate::Sync(Division::new(4, Feel::Straight).expect("quarter note")),
                fine: 1.,
                phase_deg: 0.,
                origin: Origin::Transport,
                delay_bars: 0.,
                fade_bars: 0.,
                bipolar: true,
                width: 0.5,
                steps: [(0., 0.); 32],
                count: 2,
            }),
            patterns: array::from_fn(|_| None),
            automation: lanes::Lanes::default(),
            rack: None,
            global: [false; 4],
            macros: [0.; 8],
            routes: [None; 16],
        }
    }

    fn lfo(&self, i: usize, mut clock: Clock) -> f32 {
        let params = &self.lfos[i];
        if let Some(pattern) = &self.patterns[i] {
            clock.pattern = Some(pattern.phase(clock, params));
        }
        Lfo::value(clock, params)
    }

    fn valid_constants(&self) -> bool {
        let unit = |v: f32| (0.0..=1.).contains(&v);
        self.macros.iter().copied().all(unit)
            && self.oscillators.iter().all(|o| {
                (1..=16).contains(&o.unison)
                    && (0.25..=4.).contains(&o.curve)
                    && (0.0..=100.).contains(&o.detune_cents)
                    && [o.amount, o.spread, o.blend, o.random]
                        .into_iter()
                        .all(unit)
            })
            && self
                .filters
                .iter()
                .all(|f| unit(f.resonance) && unit(f.vowel) && (0.0..=36.).contains(&f.drive_db))
            && self.envelopes.iter().all(|e| {
                (0.0..=10.).contains(&e.attack_s)
                    && unit(e.sustain)
                    && [e.decay_s, e.release_s]
                        .iter()
                        .all(|v| (0.001..=20.).contains(v))
                    && e.curves.iter().all(|v| (-100.0..=100.).contains(v))
            })
            && self
                .lfos
                .iter()
                .zip(self.global)
                .enumerate()
                .all(|(i, (l, global))| {
                    let valid_rate = match l.rate {
                        Rate::Sync(_) => !matches!(l.origin, Origin::Free),
                        Rate::FreeHz(hz) => {
                            self.patterns[i].is_none() && (0.01..=40.).contains(&hz)
                        }
                    };
                    valid_rate
                        && (!global || matches!(l.origin, Origin::Transport))
                        && (0.5..=2.).contains(&l.fine)
                        && (0.0..=360.).contains(&l.phase_deg)
                        && [l.delay_bars, l.fade_bars]
                            .iter()
                            .all(|v| (0.0..=4.).contains(v))
                        && (0.01..=0.99).contains(&l.width)
                        && (1..=32).contains(&l.count)
                        && l.steps
                            .iter()
                            .all(|&(value, glide)| (-1.0..=1.).contains(&value) && unit(glide))
                })
    }

    // Worker only. This process-local key includes every control that can
    // step. Only the seven Matrix bases below may change across a live swap.
    fn hash_topology(&self, key: &mut DefaultHasher) {
        let v = self.voices;
        (
            v.mode as u8,
            v.polyphony,
            v.legato_only,
            v.constant_rate,
            self.parallel,
            self.filter_enabled,
            self.global,
        )
            .hash(key);
        for bank in &self.tables {
            bank.content.hash(key);
        }
        for o in self.oscillators {
            (o.warp as u8, o.unison).hash(key);
            [
                o.amount,
                o.detune_cents,
                o.curve,
                o.spread,
                o.blend,
                o.random,
            ]
            .map(f32::to_bits)
            .hash(key);
        }
        for f in self.filters {
            (f.mode as u8, f.cascade, f.negative_feedback).hash(key);
            [f.drive_db, f.resonance, f.vowel]
                .map(f32::to_bits)
                .hash(key);
        }
        for (e, mode) in self.envelopes.iter().zip(self.retrigger) {
            (mode as u8).hash(key);
            [e.attack_s, e.decay_s, e.sustain, e.release_s]
                .map(f32::to_bits)
                .hash(key);
            e.curves.map(f32::to_bits).hash(key);
        }
        for (i, l) in self.lfos.iter().enumerate() {
            if let Some(pattern) = &self.patterns[i] {
                (i, pattern.mode() as u8, pattern.len()).hash(key);
                for step in (0..pattern.len()).filter_map(|s| pattern.step(s)) {
                    (step.length.denominator(), step.length.feel() as u8).hash(key);
                    match step.rate {
                        StepRate::Hold => 0u8.hash(key),
                        StepRate::Sync(d) => (d.denominator(), d.feel() as u8).hash(key),
                    }
                }
            }
            (
                l.shape as u8,
                l.origin as u8,
                l.bipolar,
                l.count,
                l.width.to_bits(),
            )
                .hash(key);
            match l.rate {
                Rate::FreeHz(hz) => (0u8, hz.to_bits()).hash(key),
                Rate::Sync(d) => (1u8, d.denominator(), d.feel() as u8).hash(key),
            }
            [l.fine, l.phase_deg, l.delay_bars, l.fade_bars]
                .map(f64::to_bits)
                .hash(key);
            for (value, glide) in l.steps {
                (value.to_bits(), glide.to_bits()).hash(key);
            }
        }
        self.macros.map(f32::to_bits).hash(key);
        let source = |s| {
            (
                std::mem::discriminant(&s),
                match s {
                    Source::Lfo(i) | Source::Macro(i) | Source::Env(i) => i,
                    _ => 0,
                },
            )
        };
        for slot in self.routes {
            slot.map(|r| {
                (
                    source(r.source),
                    r.via.map(source),
                    r.dest.0,
                    r.depth.to_bits(),
                )
            })
            .hash(key);
        }
    }

    fn bases(&self) -> [f64; CONTROLS] {
        [
            self.filters[0].cutoff_hz,
            self.filters[1].cutoff_hz,
            self.oscillators[0].pos,
            self.oscillators[1].pos,
            self.levels[0],
            self.levels[1],
            self.voices.glide_s,
        ]
        .map(f64::from)
    }
}

struct Slot {
    pending: u32,
    pitch: f32,
    cycles: f64,
    id: Option<VoiceId>,
    seed: Seed,
    sources: Sources,
    env: [Env; 3],
    osc: [Osc; 2],
    filters: [[Zdf; 2]; 2],
    matrix: [Matrix; CONTROLS],
    values: [f32; CONTROLS],
    fade: Fade,
    last: Stereo,
    released: bool,
    pressure_override_lane: bool,
}

struct State {
    cutoff_bases: [LogBase; 2],
    last_targets: [Option<f64>; CONTROLS],
    // Include every slot gated since the last chase, even after release:
    // a steal residual may still be audible.
    used: usize,
    slots: Box<[Slot]>,
    voices: Voices,
    next: Option<i64>,
    cursor: usize,
    last: Stereo,
    transition: Fade,
    invalid: u64,
}

// One entry per cutoff. The 20..20000 bounds are immutable across compatible
// swaps. Cache only the first term of Matrix::resolve, never the offset or ramp.
#[derive(Default)]
struct LogBase {
    bits: u64,
    normalized: f64,
}

impl LogBase {
    #[inline]
    fn resolve(&mut self, dest: &Destination, base: f64, sum: f64) -> f64 {
        // The host already validated this positive base, so zero is an empty key.
        let ratio = dest.max / dest.min;
        if self.bits != base.to_bits() {
            self.normalized = (base / dest.min).ln() / ratio.ln();
            self.bits = base.to_bits();
        }
        let x = self.normalized + sum;
        if x >= 1. {
            dest.max
        } else {
            dest.min * ratio.powf(x.max(0.))
        }
    }
}

#[derive(Clone, Copy)]
struct Edge {
    at: i64,
    note: CompiledNote,
    on: bool,
}

#[derive(Default)]
struct Dependencies {
    low: Option<PreparedLow>,
    lfo: [bool; 4],
    // Positive tick period only for a routed, shared transport sine. Compiled
    // from this node's patch, never carried across a swap with voice state.
    sine_ticks: [f64; 4],
    env: [bool; 3],
    routes: [u16; CONTROLS],
    routed: u32,
    local: [bool; CONTROLS],
}

impl Dependencies {
    // Called only after source and destination validation. A local via
    // makes the entire sum local: never regroup routes across a clamp.
    fn compile(patch: &Patch) -> Self {
        let mut used = Self::default();
        if patch.filter_enabled == [true, false] {
            used.low = PreparedLow::prepare(patch.filters[0]);
        }
        used.env[0] = true;
        for (index, slot) in patch.routes.iter().enumerate() {
            let Some(route) = slot else { continue };
            let dest = usize::from(route.dest.0);
            used.routes[dest] |= 1 << index;
            used.routed |= 1 << dest;
            for source in std::iter::once(route.source).chain(route.via) {
                used.local[dest] |= match source {
                    Source::Lfo(n) => {
                        let i = usize::from(n - 1);
                        used.lfo[i] = true;
                        let l = &patch.lfos[i];
                        if patch.global[i]
                            && patch.patterns[i].is_none()
                            && matches!(l.origin, Origin::Transport)
                            && matches!(l.shape, Shape::Sine)
                            && l.bipolar
                            && l.fine == 1.
                            && l.phase_deg == 0.
                            && l.delay_bars == 0.
                            && l.fade_bars == 0.
                            && let Rate::Sync(division) = l.rate
                        {
                            used.sine_ticks[i] = division.ticks() as f64;
                        }
                        !patch.global[i]
                    }
                    Source::Env(n) => {
                        used.env[usize::from(n - 1)] = true;
                        true
                    }
                    Source::Macro(_) | Source::Constant => false,
                    _ => true,
                };
            }
        }
        used
    }
}

pub struct ForgeNode {
    dependencies: Dependencies,
    patch: Patch,
    automation: Vec<lanes::Curve>,
    map: ConstantTempoMap,
    targets: [Destination; CONTROLS],
    lanes: [Vec<CompiledNote>; SLOTS],
    edges: Vec<Edge>,
    compatibility: u64,
    transport_anchor_sample: i64,
    transport_anchor_tick: f64,
    transport_anchor_music: f64,
    transport_anchor_valid: bool,
    live_pressure_override_lanes: [bool; 32],
    state: Box<State>,
}

impl ForgeNode {
    /// Compile once off the audio thread. On error use the whole-track backing.
    pub fn prepare(
        map: ConstantTempoMap,
        mut patch: Patch,
        notes: &[CompiledNote],
    ) -> Result<Self, Error> {
        if notes.len() > 4096 {
            return Err(Error::TooManyNotes);
        }
        let rate = map.sample_rate();
        if !(44100..=192000).contains(&rate) {
            return Err(Error::InvalidPatch);
        }
        let targets = array::from_fn(|i| {
            let desc = &DESCRIPTORS[i];
            Destination {
                id: ParamId(i as u16),
                min: f64::from(desc.min),
                max: f64::from(desc.max),
                taper: desc.taper,
                ramp_samples: (rate + 100) / 200,
            }
        });
        let valid = |s| match s {
            Source::Lfo(n) => (1..=4).contains(&n),
            Source::Env(n) => (1..=3).contains(&n),
            Source::Macro(n) => (1..=8).contains(&n),
            _ => true,
        };
        if !(1..=32).contains(&patch.voices.polyphony)
            || patch
                .bases()
                .iter()
                .zip(&targets)
                .any(|(base, d)| !(d.min..=d.max).contains(base))
            || !patch.valid_constants()
            || patch.routes.iter().flatten().any(|r| {
                usize::from(r.dest.0) >= CONTROLS
                    || !(-1.0..=1.).contains(&r.depth)
                    || !valid(r.source)
                    || r.via.is_some_and(|via| !valid(via))
            })
        {
            return Err(Error::InvalidPatch);
        }
        let automation = std::mem::take(&mut patch.automation)
            .compile(map, patch.rack.take())
            .ok_or(Error::InvalidPatch)?;
        let mut lanes: [Vec<CompiledNote>; SLOTS] = array::from_fn(|_| Vec::new());
        let mut edges = Vec::with_capacity(notes.len() * 2);
        for &note in notes {
            let lane = lanes
                .get_mut(usize::from(note.lane))
                .ok_or(Error::InvalidNote)?;
            if note.start < 0
                || note.start >= note.off
                || note.key > 127
                || !(1..=127).contains(&note.velocity)
            {
                return Err(Error::InvalidNote);
            }
            lane.push(note);
            edges.push(Edge {
                at: note.start,
                note,
                on: true,
            });
            edges.push(Edge {
                at: note.off,
                note,
                on: false,
            });
        }
        for lane in &mut lanes {
            lane.sort_unstable_by_key(|n| n.start);
            if lane.windows(2).any(|w| w[0].off > w[1].start) {
                return Err(Error::OverlappingLane);
            }
        }
        let mut key = DefaultHasher::new();
        lanes.hash(&mut key);
        patch.hash_topology(&mut key);
        edges.sort_unstable_by_key(|e| (e.at, e.on, e.note.lane));
        let slots = (0..patch.voices.polyphony)
            .map(|_| Slot {
                pending: 0,
                pitch: f32::NAN,
                cycles: 0.,
                id: None,
                seed: Seed {
                    note_tick: 0,
                    key: 0,
                },
                sources: Sources::default(),
                env: [Env::default(); 3],
                osc: array::from_fn(|_| Osc::default()),
                filters: array::from_fn(|_| array::from_fn(|_| Zdf::prepare(rate))),
                matrix: array::from_fn(|_| Matrix::default()),
                values: [0.; CONTROLS],
                fade: Fade::default(),
                last: [0.; 2],
                released: false,
                pressure_override_lane: false,
            })
            .collect();
        let state = Box::new(State {
            cutoff_bases: Default::default(),
            last_targets: [None; CONTROLS],
            used: 0,
            slots,
            voices: Voices::prepare(rate, patch.voices),
            next: None,
            cursor: 0,
            last: [0.; 2],
            transition: Fade::default(),
            invalid: 0,
        });
        Ok(Self {
            dependencies: Dependencies::compile(&patch),
            patch,
            automation,
            map,
            targets,
            lanes,
            edges,
            compatibility: key.finish(),
            transport_anchor_sample: 0,
            transport_anchor_tick: 0.,
            transport_anchor_music: 0.,
            transport_anchor_valid: false,
            live_pressure_override_lanes: [false; 32],
            state,
        })
    }

    /// Preflight before replaying the entire graph from origin, never just this node.
    pub fn check_prefix(rate: u32, frames: u64) -> Result<(), Error> {
        if frames > 600 * u64::from(rate) {
            Err(Error::ChaseWindowExceeded)
        } else {
            Ok(())
        }
    }

    /// Base-rate V1–V5 path only. Add any later oversampler/insert latency in the host.
    pub fn latency_frames(&self) -> u32 {
        0
    }

    /// Update the tempo used by a live, empty-score streaming node. Compiled
    /// score nodes keep their plan map because lanes and automation were
    /// resolved from it off-thread.
    pub fn set_live_tempo(&mut self, bpm: f64) {
        if !self.live_transport_eligible() {
            return;
        }
        if let Ok(tempo) = rizz_core::TempoBpm::new(bpm)
            && tempo != self.map.tempo()
            && let Ok(map) = ConstantTempoMap::new(tempo, self.map.sample_rate())
        {
            self.map = map;
        }
    }

    /// Anchor live musical time to an authoritative host transport position.
    /// `musical_position` is in quarter notes at `sample_position`. Reanchoring
    /// each host block preserves the project grid across tempo changes without
    /// accumulating floating-point transport drift.
    pub fn set_live_transport(&mut self, bpm: f64, sample_position: i64, musical_position: f64) {
        if !self.live_transport_eligible() || !musical_position.is_finite() {
            return;
        }
        let continuous = self.transport_anchor_valid
            && self.map.tempo().get() == bpm
            && (self.live_tick(sample_position) / 960. - musical_position).abs() <= 1e-9;
        self.set_live_tempo(bpm);
        if !continuous {
            self.transport_anchor_sample = sample_position;
            self.transport_anchor_music = musical_position;
            self.transport_anchor_tick = musical_position * 960.;
            self.transport_anchor_valid = true;
        }
    }

    fn live_transport_eligible(&self) -> bool {
        self.edges.is_empty() && self.automation.is_empty()
    }

    fn live_tick(&self, sample: i64) -> f64 {
        let rate = f64::from(self.map.sample_rate());
        let scale = self.map.tempo().get() * 960. / (60. * rate);
        if self.transport_anchor_valid {
            self.transport_anchor_tick
                + (sample as f64 - self.transport_anchor_sample as f64) * scale
        } else {
            sample as f64 * self.map.tempo().get() * 960. / (60. * rate)
        }
    }

    fn exact_anchored_tick_round(&self, sample: i64) -> Option<i64> {
        let (music_mant, music_exp) = decompose_finite(self.transport_anchor_music);
        let (tempo_mant, tempo_exp) = decompose_finite(self.map.tempo().get());
        let music_mant = music_mant.checked_mul(960)?;
        let delta = i128::from(sample).checked_sub(i128::from(self.transport_anchor_sample))?;
        let delta_mant = delta.checked_mul(tempo_mant)?.checked_mul(16)?;
        let exp = music_exp.min(tempo_exp);
        let music_coeff = checked_shl_signed(music_mant, music_exp - exp)?;
        let delta_coeff = checked_shl_signed(delta_mant, tempo_exp - exp)?;
        let rate = i128::from(self.map.sample_rate());
        let num = music_coeff.checked_mul(rate)?.checked_add(delta_coeff)?;
        let rounded = if exp >= 0 {
            div_round_half_away_i128(checked_shl_signed(num, exp)?, rate)?
        } else {
            div_round_half_away_i128(num, checked_shl_signed(rate, -exp)?)?
        };
        Some(rounded)
    }

    fn live_seed_tick(&self, sample: i64) -> i64 {
        if self.transport_anchor_valid {
            self.exact_anchored_tick_round(sample)
                .unwrap_or_else(|| self.live_tick(sample).round() as i64)
        } else {
            self.map.samples_to_ticks(rizz_core::Samples(sample)).get()
        }
    }
}

/// Preallocated host extensions. Methods run synchronously on the render thread.
/// Keep one instance per node and transfer compatible extension state alongside it.
pub trait Hooks {
    fn seek(&mut self, _frame: i64) {}
    fn gate(&mut self, _event: Gate) {}
    /// Current normalized performance controls: wheel [0,1], bend [-1,1],
    /// pressure [0,1]. Host adapters may interpolate these per sample.
    fn performance(&mut self) -> [f32; 3] {
        [0.; 3]
    }
    /// Adapter-local pressure parallel to host channel pressure. Live lanes
    /// explicitly marked plug-in-generated use this value while it is active;
    /// host lanes always keep [`Hooks::performance`].
    fn pressure_override(&mut self) -> Option<f32> {
        None
    }
    /// Supply exact plain automation bases and unclamped normalized offsets.
    fn controls(&mut self, _inputs: &mut [TrackInput; CONTROLS]) {}
    /// V6 may render oscillator two first, perform FM/ring and add sub/noise.
    fn oscillators(&mut self, frame: VoiceFrame<'_>) -> Stereo {
        let mut mix = [0.; 2];
        for (i, osc) in frame.osc.iter_mut().enumerate() {
            let mut params = frame.patch.oscillators[i];
            params.pos = frame.values[i + 2];
            if frame.values[i + 4] == 0. {
                osc.advance_silent(&frame.patch.tables[i], frame.cycles, params);
                continue;
            }
            let raw = osc.next(&frame.patch.tables[i], frame.cycles, params);
            for (sum, x) in mix.iter_mut().zip(raw) {
                *sum += frame.values[i + 4] * x;
            }
        }
        mix
    }
    /// V7 after summation, before transport transition. Host adds its latency.
    fn inserts(&mut self, _frame: i64, mix: Stereo) -> Stereo {
        mix
    }
}
impl Hooks for () {}

pub struct VoiceFrame<'a> {
    pub id: VoiceId,
    pub cycles: f64,
    pub patch: &'a Patch,
    pub values: &'a [f32; CONTROLS],
    pub osc: &'a mut [Osc; 2],
}

impl Slot {
    fn gate(&mut self, event: Gate, patch: &Patch, rate: u32) {
        let (note, trigger) = match event {
            Gate::Start { id, note, stolen } => {
                if stolen.is_some() {
                    self.fade.replace(self.last, rate);
                }
                self.id = Some(id);
                self.released = false;
                self.matrix = array::from_fn(|_| Matrix::default());
                self.pending = ALL_TARGETS;
                self.env = [Env::default(); 3];
                for filter in self.filters.iter_mut().flatten() {
                    filter.reset();
                }
                for osc in &mut self.osc {
                    osc.reset(note.seed);
                }
                (note, true)
            }
            Gate::Retarget {
                note, retrigger, ..
            } => (note, retrigger),
            Gate::Release(_) => {
                self.released = true;
                for env in &mut self.env {
                    env.gate_off();
                }
                return;
            }
            Gate::None => return,
        };
        self.seed = note.seed;
        self.sources.note(note);
        if trigger {
            for (env, mode) in self.env.iter_mut().zip(patch.retrigger) {
                env.gate_on(mode);
            }
        }
    }

    fn local_sources(&mut self, patch: &Patch, frame: &ControlFrame, used: &Dependencies) {
        self.sources.macros = patch.macros;
        self.sources.lfo = frame.shared;
        self.sources.wheel = frame.performance[0];
        self.sources.bend = frame.performance[1];
        self.sources.pressure = if self.pressure_override_lane {
            frame.pressure_override.unwrap_or(frame.performance[2])
        } else {
            frame.performance[2]
        };
        for i in 0..4 {
            if used.lfo[i] && !patch.global[i] {
                self.sources.lfo[i] = patch.lfo(
                    i,
                    Clock {
                        seed: self.seed,
                        voice_start: self.seed.note_tick,
                        ..frame.clock
                    },
                );
            }
        }
        for i in 1..3 {
            if used.env[i] {
                self.sources.env[i] = self.env[i].next(patch.envelopes[i], frame.rate);
            }
        }
    }

    #[inline]
    fn modulate(
        &mut self,
        patch: &Patch,
        targets: &[Destination; CONTROLS],
        frame: &ControlFrame,
        used: &Dependencies,
        shared: &[Option<f64>; CONTROLS],
        changed: u32,
    ) {
        self.sources.env[0] = self.env[0].next(patch.envelopes[0], frame.rate);
        if used.local.contains(&true) {
            self.local_sources(patch, frame, used);
        }
        // Each gate starts with all destinations pending. Keep ticking every
        // interrupted ramp through step N, even on a constant input plateau.
        let mut work = changed | self.pending;
        self.pending = 0;
        while work != 0 {
            let i = work.trailing_zeros() as usize;
            work &= work - 1;
            self.values[i] = if let Some(value) = shared[i] {
                let plain = self.matrix[i].smooth(&targets[i], value);
                if !self.matrix[i].settled(&targets[i]) {
                    self.pending |= 1 << i;
                }
                plain as f32
            } else {
                self.matrix[i].evaluate(&targets[i], frame.inputs[i], &patch.routes, |s| {
                    self.sources.read(s)
                }) as f32
            };
        }
    }

    fn filter(&mut self, patch: &Patch, raw: Stereo, warp: &mut [Prewarp; 2]) -> Stereo {
        let mut params = patch.filters;
        params[0].cutoff_hz = self.values[0];
        params[1].cutoff_hz = self.values[1];
        let a = if patch.filter_enabled[0] {
            Zdf::process_pair_shared(&mut self.filters[0], raw, params[0], &mut warp[0])
        } else {
            raw
        };
        if !patch.filter_enabled[1] {
            a
        } else if patch.parallel && patch.filter_enabled[0] {
            let b = Zdf::process_pair_shared(&mut self.filters[1], raw, params[1], &mut warp[1]);
            array::from_fn(|ch| 0.5 * (a[ch] + b[ch]))
        } else {
            Zdf::process_pair_shared(&mut self.filters[1], a, params[1], &mut warp[1])
        }
    }
}

struct ControlFrame {
    clock: Clock,
    rate: u32,
    performance: [f32; 3],
    pressure_override: Option<f32>,
    inputs: [TrackInput; CONTROLS],
    shared: [f32; 4],
}

fn decompose_finite(value: f64) -> (i128, i32) {
    if value == 0. {
        return (0, 0);
    }
    let bits = value.to_bits();
    let negative = bits >> 63 != 0;
    let raw_exp = ((bits >> 52) & 0x7ff) as i32;
    let frac = bits & ((1u64 << 52) - 1);
    let (mut mant, mut exp) = if raw_exp == 0 {
        (frac, -1074)
    } else {
        (frac | (1u64 << 52), raw_exp - 1075)
    };
    let tz = mant.trailing_zeros();
    mant >>= tz;
    exp += tz as i32;
    let mant = i128::from(mant);
    (if negative { -mant } else { mant }, exp)
}

fn checked_shl_signed(value: i128, shift: i32) -> Option<i128> {
    let shift = u32::try_from(shift).ok()?;
    if shift >= 127 {
        return if value == 0 { Some(0) } else { None };
    }
    value.checked_mul(1i128 << shift)
}

fn div_round_half_away_i128(num: i128, den: i128) -> Option<i64> {
    if den <= 0 {
        return None;
    }
    let q = num / den;
    let r = num % den;
    let twice = r.unsigned_abs().checked_mul(2)?;
    // Host musical positions are binary64 approximations of a musical time.
    // Treat residues within a nanotick of an exact half-tick as the intended
    // tie; otherwise equivalent block-split anchors can fall on either side of
    // the rounding boundary and change the deterministic voice seed.
    let tie_slack = (den as u128) / 500_000_000;
    let near_tie = twice.abs_diff(den as u128) <= tie_slack;
    let rounded = if twice > den as u128 || near_tie {
        q.checked_add(num.signum())?
    } else {
        q
    };
    i64::try_from(rounded).ok()
}

impl ForgeNode {
    fn edge(&mut self, e: Edge, hooks: &mut impl Hooks) {
        let n = e.note;
        let event = if e.on {
            self.state.voices.on(
                n.lane,
                Seed {
                    note_tick: n.note_tick,
                    key: n.key,
                },
                f32::from(n.velocity) / 127.,
            )
        } else {
            self.state.voices.off(n.lane)
        };
        self.apply_gate(event, hooks);
    }

    /// Mark one live adapter lane as plug-in-generated audition playback.
    /// RenderState owns lane allocation; ForgeNode only carries the resulting
    /// pressure-input ownership into the voice slot that receives the gate.
    pub fn set_live_pressure_override_lane(&mut self, lane: u8, generated: bool) {
        if let Some(slot) = self.live_pressure_override_lanes.get_mut(usize::from(lane)) {
            *slot = generated;
        }
    }

    fn apply_gate(&mut self, event: Gate, hooks: &mut impl Hooks) {
        let pressure_override_lane = match event {
            Gate::Start { note, .. } | Gate::Retarget { note, .. } => {
                Some(self.live_pressure_override_lanes[usize::from(note.lane).min(31)])
            }
            _ => None,
        };
        let id = match event {
            Gate::Start { id, .. } | Gate::Retarget { id, .. } | Gate::Release(id) => id,
            Gate::None => return,
        };
        let index = usize::from(id.slot);
        self.state.used = self.state.used.max(index + 1);
        if let Some(generated) = pressure_override_lane {
            self.state.slots[index].pressure_override_lane = generated;
        }
        self.state.slots[index].gate(event, &self.patch, self.map.sample_rate());
        hooks.gate(event);
    }

    fn live_gate(&mut self, gate: LiveGate, at: i64, hooks: &mut impl Hooks) {
        let event = match gate {
            LiveGate::NoteOn {
                lane,
                key,
                velocity,
            } => {
                // Live MIDI has no score note identity. Use the canonical
                // exact transport conversion rather than the floating-point
                // anchored modulation clock; anchor splitting must not change
                // deterministic per-note oscillator scatter across block sizes.
                let note_tick = self.live_seed_tick(at);
                self.state
                    .voices
                    .on(lane, Seed { note_tick, key }, velocity)
            }
            LiveGate::NoteOff { lane } => self.state.voices.off(lane),
            LiveGate::Panic => {
                self.panic();
                return;
            }
        };
        self.apply_gate(event, hooks);
    }

    /// Apply already converted live gates without advancing time. Hosts use
    /// this only for zero-frame control flushes; normal rendering consumes
    /// gates sample-accurately through `render_live`.
    pub fn apply_live_events(&mut self, events: &[LiveEvent]) {
        for event in events {
            self.live_gate(event.gate, 0, &mut ());
        }
    }

    /// Retire all live voices without reallocating or altering compiled-score
    /// storage. Host adapters use this for deactivate/reset transitions.
    pub fn reset_live(&mut self) {
        self.panic();
    }

    /// Hard retirement for host all-sound-off/panic. Storage is reused in
    /// place; the output transition uses the same bounded fade as a live seek.
    fn panic(&mut self) {
        let rate = self.map.sample_rate();
        let state = &mut *self.state;
        state.transition.replace(state.last, rate);
        state.voices = Voices::prepare(rate, self.patch.voices);
        state.used = 0;
        self.live_pressure_override_lanes = [false; 32];
        for slot in &mut state.slots {
            slot.id = None;
            slot.fade = Fade::default();
            slot.last = [0.; 2];
            slot.pressure_override_lane = false;
        }
    }

    #[inline]
    fn controls(&self, sample: i64, hooks: &mut impl Hooks) -> ControlFrame {
        let rate = self.map.sample_rate();
        let bpm = self.map.tempo().get();
        let clock = Clock {
            frame: Some(Frame {
                absolute: sample,
                sample_rate: rate,
            }),
            tick: self.live_tick(sample),
            bpm,
            pattern: None,
            voice_start: 0,
            seed: Seed {
                note_tick: 0,
                key: 0,
            },
        };
        let shared = array::from_fn(|i| {
            if !self.dependencies.lfo[i] || !self.patch.global[i] {
                return 0.;
            }
            let period = self.dependencies.sine_ticks[i];
            if period > 0. && sample >= 0 {
                // The map gives finite nonnegative ticks. With zero anchor and
                // phase, unit fine and an open gate, only the division remains.
                // Sine never snaps; exact integers subtract to positive zero.
                let raw = clock.tick / period;
                let frac = raw - raw.floor();
                (std::f64::consts::TAU * frac).sin().clamp(-1., 1.) as f32
            } else {
                self.patch.lfo(i, clock)
            }
        });
        let mut bases = self.patch.bases();
        // Absolute sample lookup also covers loop wraps and chase. Leave
        // offsets, taper and smoothing to the existing M2 / voice path.
        for curve in &self.automation {
            curve.apply(sample, &mut bases);
        }
        let mut inputs = bases.map(|base_plain| TrackInput {
            sample,
            base_plain,
            offset: 0.,
        });
        hooks.controls(&mut inputs);
        // Matrix preserves the exact base at zero offset. Enforce the host
        // contract here without clipping any finite normalized contributions.
        for ((input, d), fallback) in inputs.iter_mut().zip(&self.targets).zip(bases) {
            if !(d.min..=d.max).contains(&input.base_plain) {
                input.base_plain = fallback;
            }
            if !input.offset.is_finite() {
                input.offset = 0.;
            }
        }
        ControlFrame {
            clock,
            rate,
            performance: hooks.performance(),
            pressure_override: hooks.pressure_override(),
            inputs,
            shared,
        }
    }

    fn sample(&mut self, at: i64, hooks: &mut impl Hooks, mut refresh: u32) -> Stereo {
        while let Some(&edge) = self.edges.get(self.state.cursor)
            && edge.at == at
        {
            self.edge(edge, hooks);
            self.state.cursor += 1;
        }
        let frame = self.controls(at, hooks);
        // ±2 semitones is the adapter-independent live pitch-bend range. A
        // zero default preserves every compiled-score bit exactly.
        self.state.voices.pitch_bend(frame.performance[1] * 2.);
        // Only the instantaneous targets are shared. A newly gated voice
        // starts at the current value, while older voices continue ramping.
        let state = &mut *self.state;
        let mut changed = 0;
        while refresh != 0 {
            let i = refresh.trailing_zeros() as usize;
            refresh &= refresh - 1;
            let last = &mut state.last_targets[i];
            if self.dependencies.local[i] {
                changed |= 1 << i;
                continue;
            }
            let input = frame.inputs[i];
            let read = |s| match s {
                Source::Lfo(n) => frame.shared[usize::from(n - 1)],
                Source::Macro(n) => self.patch.macros[usize::from(n - 1)],
                _ => 1.,
            };
            // Low bits first preserves slot order, including cancellation.
            let mut sum = input.offset;
            let mut mask = self.dependencies.routes[i];
            while mask != 0 {
                let index = mask.trailing_zeros() as usize;
                mask &= mask - 1;
                if let Some(r) = self.patch.routes[index] {
                    let delta = f64::from(read(r.source))
                        * f64::from(r.depth)
                        * f64::from(r.via.map_or(1., read));
                    if delta.is_finite() {
                        sum += delta;
                    }
                }
            }
            let value = if sum == 0. || sum.is_nan() {
                Some(input.base_plain)
            } else if let Some(cache) = state.cutoff_bases.get_mut(i) {
                Some(cache.resolve(&self.targets[i], input.base_plain, sum))
            } else {
                Matrix::resolve(&self.targets[i], input.base_plain, sum)
            };
            if value.is_none() || value.map(f64::to_bits) != last.map(f64::to_bits) {
                changed |= 1 << i;
                *last = value;
            }
        }
        for slot in &mut state.slots[..state.used] {
            if let Some(id) = slot.id {
                // A new gate marks every control pending, including the
                // first sample following chase's temporary zero glide.
                let update_glide = (slot.pending | changed) & (1 << 6) != 0;
                slot.modulate(
                    &self.patch,
                    &self.targets,
                    &frame,
                    &self.dependencies,
                    &state.last_targets,
                    changed,
                );
                if update_glide {
                    state.voices.glide(id, slot.values[6]);
                }
            }
        }
        // Edges have consumed the previous mixed sample. Each occupied slot
        // visits once, so its storage can hold dry audio until feedback.
        // Equal targets need not mean equal ramps. Match the actual smoothed
        // Hz inside each filter, with one scratch entry per stage this sample.
        let mut warp = [Prewarp::default(), Prewarp::default()];
        let mut low = self.dependencies.low.as_ref().map(PreparedLow::frame);
        state.voices.advance(|id, pitch, gain| {
            let j = usize::from(id.slot);
            let slot = &mut state.slots[j];
            if slot.pitch != pitch {
                slot.pitch = pitch;
                slot.cycles =
                    440. * 2f64.powf((f64::from(pitch) - 69.) / 12.) / f64::from(frame.rate);
            }
            let raw = hooks.oscillators(VoiceFrame {
                id,
                cycles: slot.cycles,
                patch: &self.patch,
                values: &slot.values,
                osc: &mut slot.osc,
            });
            let amp = 0.16 * gain * slot.sources.env[0];
            let safe = clean(raw, &mut state.invalid);
            let filtered = if let Some(stage) = &mut low {
                stage.process(&mut slot.filters[0], safe, slot.values[0])
            } else {
                slot.filter(&self.patch, safe, &mut warp)
            };
            slot.last = clean(filtered.map(|x| x * amp), &mut state.invalid);
        });
        // Feedback is a second pass. Residuals survive ENV1 finish and even
        // immediate reuse of a freed slot, until the last fade sample.
        let mut sum = [0.; 2];
        for slot in &mut state.slots[..state.used] {
            let audio = if let Some(id) = slot.id {
                let level = slot.sources.env[0];
                let finished = slot.released && level == 0.;
                state.voices.feedback(id, level, finished);
                if finished {
                    slot.id = None;
                }
                slot.last
            } else {
                [0.; 2]
            };
            slot.last = slot.fade.mix(audio);
            for (out, value) in sum.iter_mut().zip(slot.last) {
                *out += value;
            }
        }
        let inserted = clean(
            hooks.inserts(at, clean(sum, &mut state.invalid)),
            &mut state.invalid,
        );
        state.last = clean(state.transition.mix(inserted), &mut state.invalid);
        state.last
    }

    pub fn cutoff_hz(&self, slot: usize) -> f32 {
        self.state.slots.get(slot).map_or(0., |s| s.values[0])
    }

    pub fn invalid_samples(&self) -> u64 {
        self.state.invalid
    }

    /// After the final off, even a silent held voice or a steal residual
    /// prevents a worker from padding the remainder with digital silence.
    /// The hook owner must check its insert state independently.
    pub fn has_pending_tail(&self) -> bool {
        self.state
            .slots
            .iter()
            .any(|slot| slot.id.is_some() || slot.last != [0.; 2])
    }

    /// Call on a prelinked same-device pair. Swap storage, never drop it.
    /// A different score or topology chases on the next frame instead.
    pub fn transfer_from(&mut self, old: &mut Self) -> bool {
        if self.map != old.map || self.compatibility != old.compatibility {
            self.state.last = old.state.last;
            self.state.next = Some(-1);
            return false;
        }
        std::mem::swap(&mut self.state, &mut old.state);
        true
    }

    /// Live jump only. Exactly one binary search per lane, then at most 32
    /// gates in chronological order. No prefix render, even on repeated wraps.
    fn chase(&mut self, at: i64, hooks: &mut impl Hooks) {
        let rate = self.map.sample_rate();
        let state = &mut *self.state;
        state.transition.replace(state.last, rate);
        state.voices = Voices::prepare(rate, self.patch.voices);
        state.used = 0;
        for slot in &mut state.slots {
            slot.id = None;
            slot.fade = Fade::default();
            slot.last = [0.; 2];
        }
        hooks.seek(at);
        state.cursor = self.edges.partition_point(|e| e.at < at);
        let mut held = [None; SLOTS];
        for (entry, lane) in held.iter_mut().zip(&self.lanes) {
            let index = lane.partition_point(|n| n.off <= at);
            *entry = lane.get(index).copied().filter(|n| n.start < at);
        }
        held.sort_unstable_by_key(|n| n.map(|n| (n.start, n.lane)));
        for note in held.into_iter().flatten() {
            self.edge(Edge { at, note, on: true }, hooks);
        }
        // Settle the final held pitch before a real edge at T can retarget it.
        // This advances only the inline glide state, never the sample clock or DSP.
        let state = &mut *self.state;
        for slot in &mut state.slots {
            let Some(id) = slot.id else { continue };
            // No output existed between synthetic attacks. Only the transport
            // transition should fade these survivors; real T steals follow.
            slot.fade = Fade::default();
            state.voices.glide(id, 0.);
            for (env, p) in slot.env.iter_mut().zip(self.patch.envelopes) {
                // Resolve the two ADSR stage boundaries in constant work.
                // A logical unit clock makes both segments zero frames.
                let instant = Adsr {
                    attack_s: 0.,
                    decay_s: 0.001,
                    ..p
                };
                env.next(instant, 1);
                env.next(instant, 1);
            }
        }
        state.voices.advance(|_, _, _| {});
    }

    /// Overwrite planar outputs. A negative position means stopped. Exact
    /// offline ranges must feed the full prefix from zero through this API.
    pub fn render(&mut self, positions: &[i64], left: &mut [f32], right: &mut [f32]) {
        // Both plain and rack automation can change otherwise unrouted bases
        // between frames. Only static patches can skip those target reads.
        let refresh = if self.automation.is_empty() {
            self.dependencies.routed
        } else {
            ALL_TARGETS
        };
        self.render_block(positions, (left, right), &mut (), refresh, &[], true);
    }

    pub fn render_with(
        &mut self,
        positions: &[i64],
        left: &mut [f32],
        right: &mut [f32],
        hooks: &mut impl Hooks,
    ) {
        // Host automation can change any input on any frame.
        self.render_block(positions, (left, right), hooks, ALL_TARGETS, &[], true);
    }

    /// Render a streaming instrument block. `positions` are the host/project
    /// clock used for transport-synced modulation, but discontinuities do not
    /// chase or retire live voices. Events must be sorted by sample offset;
    /// excess or out-of-block events are ignored by the caller-owned adapter.
    pub fn render_live(
        &mut self,
        positions: &[i64],
        events: &[LiveEvent],
        left: &mut [f32],
        right: &mut [f32],
        hooks: &mut impl Hooks,
    ) {
        self.render_block(positions, (left, right), hooks, ALL_TARGETS, events, false);
    }

    fn render_block(
        &mut self,
        positions: &[i64],
        output: (&mut [f32], &mut [f32]),
        hooks: &mut impl Hooks,
        subsequent: u32,
        live_events: &[LiveEvent],
        chase_jumps: bool,
    ) {
        let (left, right) = output;
        left.fill(0.);
        right.fill(0.);
        // Always compare every base on the first running sample. A compatible
        // plan swap or a preceding host block may have left different targets.
        let mut refresh = ALL_TARGETS;
        let mut live = 0;
        for (index, ((&at, l), r)) in positions.iter().zip(left).zip(right).enumerate() {
            while let Some(event) = live_events.get(live)
                && event.sample as usize <= index
            {
                self.live_gate(event.gate, at, hooks);
                live += 1;
            }
            if at < 0 && chase_jumps {
                self.state.next = Some(-1);
                self.state.last = [0.; 2];
                continue;
            }
            if chase_jumps && self.state.next.unwrap_or(0) != at {
                self.chase(at, hooks);
            }
            self.state.next = at.checked_add(1);
            [*l, *r] = self.sample(at, hooks, refresh);
            refresh = subsequent;
        }
    }
}

fn clean(frame: Stereo, count: &mut u64) -> Stereo {
    frame.map(|x| {
        if !x.is_finite() {
            *count = count.saturating_add(1);
            0.
        } else if x.is_subnormal() {
            0.
        } else {
            x
        }
    })
}

#[cfg(test)]
mod sine_oracle;

#[cfg(test)]
mod direct_oracle;

#[cfg(test)]
mod tests {
    use super::*;
    use rizz_core::{TempoBpm, Ticks};

    #[test]
    fn prepared_low_matches_generic_through_release_chase_and_plan_changes() {
        let map = ConstantTempoMap::new(TempoBpm::DEFAULT, 48000).unwrap();
        let notes = array::from_fn::<_, 4, _>(|i| {
            let start = if i == 3 { 137 } else { 0 };
            CompiledNote {
                start,
                off: start + 640,
                lane: i as u8,
                key: [24, 31, 36, 40][i],
                velocity: 100,
                note_tick: start / 25,
            }
        });
        let node = |cutoff, resonance| {
            let mut patch = Patch::wobble();
            patch.filter_enabled = [true, false];
            patch.filters[0].cutoff_hz = cutoff;
            patch.filters[0].resonance = resonance;
            patch.oscillators[0].unison = 1;
            patch.oscillators[0].pos = 0.5;
            patch.levels = [0.45, 0.];
            ForgeNode::prepare(map, patch, &notes).unwrap()
        };
        let make = |cutoff, resonance| {
            let fast = node(cutoff, resonance);
            assert!(fast.dependencies.low.is_some());
            let mut generic = node(cutoff, resonance);
            generic.dependencies.low = None;
            [fast, generic]
        };
        let mut first = make(800., 0.35);
        let mut edit = make(2300., 0.35);
        let mut changed = make(2300., 0.7);
        let compare = |[fast, generic]: &mut [ForgeNode; 2], start: i64| {
            let at = array::from_fn::<_, 257, _>(|i| start + i as i64);
            let (mut l, mut r, mut a, mut b) = ([0.; 257], [0.; 257], [0.; 257], [0.; 257]);
            fast.render(&at, &mut l, &mut r);
            generic.render(&at, &mut a, &mut b);
            assert_eq!(l.map(f32::to_bits), a.map(f32::to_bits));
            assert_eq!(r.map(f32::to_bits), b.map(f32::to_bits));
            assert!(l.iter().any(|x| x.abs() > 0.0001));
            assert_eq!((fast.invalid_samples(), generic.invalid_samples()), (0, 0));
        };
        crate::alloc_guard::assert_no_alloc(|| {
            compare(&mut first, 0);
            for (dst, src) in edit.iter_mut().zip(&mut first) {
                assert!(dst.transfer_from(src));
            }
            compare(&mut edit, 257);
            compare(&mut edit, 514);
            compare(&mut edit, 771);
            compare(&mut edit, 51);
            for (dst, src) in changed.iter_mut().zip(&mut edit) {
                assert!(!dst.transfer_from(src));
            }
            compare(&mut changed, 308);
        });
    }

    #[test]
    fn live_stream_is_sample_accurate_block_independent_and_jump_safe() {
        let map = ConstantTempoMap::new(TempoBpm::DEFAULT, 48000).unwrap();
        let make = || ForgeNode::prepare(map, Patch::wobble(), &[]).unwrap();
        let render = |block: usize| {
            let mut node = make();
            let mut left = vec![0.; 256];
            let mut right = vec![0.; 256];
            let on = [LiveEvent {
                sample: 1,
                gate: LiveGate::NoteOn {
                    lane: 0,
                    key: 60,
                    velocity: 1.,
                },
            }];
            let positions: Vec<_> = (0..256).collect();
            crate::alloc_guard::assert_no_alloc(|| {
                for start in (0..256).step_by(block) {
                    let end = start + block;
                    node.render_live(
                        &positions[start..end],
                        if start == 0 { &on } else { &[] },
                        &mut left[start..end],
                        &mut right[start..end],
                        &mut (),
                    );
                }
            });
            assert!(left.iter().any(|x| x.abs() > 0.001));
            (left, right)
        };
        let wide = render(256);
        for block in [32, 64, 128] {
            assert_eq!(render(block), wide, "block {block}");
        }

        let mut jumped = make();
        let positions: Vec<_> = (0..128).chain(1000..1128).collect();
        let on = [LiveEvent {
            sample: 1,
            gate: LiveGate::NoteOn {
                lane: 0,
                key: 60,
                velocity: 1.,
            },
        }];
        let mut left = vec![0.; 256];
        let mut right = vec![0.; 256];
        crate::alloc_guard::assert_no_alloc(|| {
            jumped.render_live(
                &positions[..128],
                &on,
                &mut left[..128],
                &mut right[..128],
                &mut (),
            );
            jumped.render_live(
                &positions[128..],
                &[],
                &mut left[128..],
                &mut right[128..],
                &mut (),
            );
        });
        assert!(jumped.state.slots[0].id.is_some());

        let panic = [LiveEvent {
            sample: 0,
            gate: LiveGate::Panic,
        }];
        let positions: Vec<_> = (2000..2128).collect();
        jumped.render_live(
            &positions,
            &panic,
            &mut left[..128],
            &mut right[..128],
            &mut (),
        );
        assert!(jumped.state.slots.iter().all(|slot| slot.id.is_none()));
    }

    #[test]
    fn negative_preroll_positions_still_deliver_live_gates() {
        let map = ConstantTempoMap::new(TempoBpm::DEFAULT, 48000).unwrap();
        let mut node = ForgeNode::prepare(map, Patch::wobble(), &[]).unwrap();
        let positions: Vec<_> = (-128..0).collect();
        let on = [LiveEvent {
            sample: 1,
            gate: LiveGate::NoteOn {
                lane: 0,
                key: 60,
                velocity: 1.,
            },
        }];
        let mut left = vec![0.; 128];
        let mut right = vec![0.; 128];
        node.render_live(&positions, &on, &mut left, &mut right, &mut ());
        assert!(node.state.slots[0].id.is_some());
        assert!(left.iter().chain(&right).any(|x| x.abs() > 0.001));

        let positions: Vec<_> = (0..128).collect();
        node.render_live(&positions, &[], &mut left, &mut right, &mut ());
        assert!(left.iter().chain(&right).any(|x| x.abs() > 0.001));
    }

    #[test]
    fn live_gates_crossing_project_zero_are_block_independent() {
        let map = ConstantTempoMap::new(TempoBpm::DEFAULT, 48000).unwrap();
        let positions: Vec<_> = (-64..64).collect();
        let on = [LiveEvent {
            sample: 1,
            gate: LiveGate::NoteOn {
                lane: 0,
                key: 60,
                velocity: 1.,
            },
        }];
        let render = |split: bool| {
            let mut node = ForgeNode::prepare(map, Patch::wobble(), &[]).unwrap();
            let mut left = vec![0.; 128];
            let mut right = vec![0.; 128];
            if split {
                node.render_live(
                    &positions[..64],
                    &on,
                    &mut left[..64],
                    &mut right[..64],
                    &mut (),
                );
                node.render_live(
                    &positions[64..],
                    &[],
                    &mut left[64..],
                    &mut right[64..],
                    &mut (),
                );
            } else {
                node.render_live(&positions, &on, &mut left, &mut right, &mut ());
            }
            (left, right)
        };
        let wide = render(false);
        assert!(wide.0.iter().chain(&wide.1).any(|x| x.abs() > 0.001));
        assert_eq!(render(true), wide);
    }

    #[test]
    fn live_transport_anchor_integrates_tempo_changes() {
        let map = ConstantTempoMap::new(TempoBpm::DEFAULT, 48000).unwrap();
        let mut node = ForgeNode::prepare(map, Patch::wobble(), &[]).unwrap();
        node.set_live_transport(240., 48000, 1.0);
        assert!((node.live_tick(48000) - 960.).abs() < 1e-9);
        assert!((node.live_tick(49000) - 1040.).abs() < 1e-9);
        node.set_live_transport(120., 49000, 1.0833333333333333);
        assert!((node.live_tick(50000) - 1080.).abs() < 1e-6);
    }

    #[test]
    fn live_note_seed_is_exact_and_independent_of_anchor_splitting() {
        let map = ConstantTempoMap::new(TempoBpm::DEFAULT, 48000).unwrap();
        let make = |sample, music| {
            let mut node = ForgeNode::prepare(map, Patch::wobble(), &[]).unwrap();
            node.set_live_transport(120., sample, music);
            node
        };
        let mut wide = make(0, 0.);
        let mut split = make(512, 512. * 120. / (60. * 48000.));
        let gate = LiveGate::NoteOn {
            lane: 0,
            key: 60,
            velocity: 1.,
        };
        wide.live_gate(gate, 768, &mut ());
        split.live_gate(gate, 768, &mut ());
        assert_eq!(
            wide.state.slots[0].seed.note_tick,
            split.state.slots[0].seed.note_tick
        );
        assert_eq!(wide.state.slots[0].seed.note_tick, 31);
    }

    #[test]
    fn live_note_seed_integrates_anchored_tempo_changes() {
        let map = ConstantTempoMap::new(TempoBpm::DEFAULT, 48000).unwrap();
        let mut node = ForgeNode::prepare(map, Patch::wobble(), &[]).unwrap();
        node.set_live_transport(240., 48000, 1.0);
        node.live_gate(
            LiveGate::NoteOn {
                lane: 0,
                key: 60,
                velocity: 1.,
            },
            49000,
            &mut (),
        );
        assert_eq!(node.state.slots[0].seed.note_tick, 1040);
    }

    #[test]
    fn live_note_seed_half_tick_is_independent_of_anchor_splitting() {
        let map = ConstantTempoMap::new(TempoBpm::new(108.).unwrap(), 48000).unwrap();
        let mut first = ForgeNode::prepare(map, Patch::wobble(), &[]).unwrap();
        first.set_live_transport(108., 0, 0.);
        first.live_gate(
            LiveGate::NoteOn {
                lane: 0,
                key: 60,
                velocity: 1.,
            },
            125,
            &mut (),
        );

        let mut split = ForgeNode::prepare(map, Patch::wobble(), &[]).unwrap();
        split.set_live_transport(108., 100, 0.00375);
        split.live_gate(
            LiveGate::NoteOn {
                lane: 0,
                key: 60,
                velocity: 1.,
            },
            125,
            &mut (),
        );

        assert_eq!(first.state.slots[0].seed.note_tick, 5);
        assert_eq!(
            split.state.slots[0].seed.note_tick,
            first.state.slots[0].seed.note_tick
        );
    }

    #[test]
    fn continuous_reanchors_retain_the_original_segment_anchor() {
        let tempo = TempoBpm::new(140.).unwrap();
        let map = ConstantTempoMap::new(tempo, 48000).unwrap();
        let mut node = ForgeNode::prepare(map, Patch::wobble(), &[]).unwrap();
        node.set_live_transport(140., 0, 0.);
        node.set_live_transport(140., 64, 64. * 140. / (60. * 48000.));
        assert_eq!(node.transport_anchor_sample, 0);
        node.live_gate(
            LiveGate::NoteOn {
                lane: 0,
                key: 60,
                velocity: 1.,
            },
            75,
            &mut (),
        );
        assert_eq!(node.state.slots[0].seed.note_tick, 4);
    }

    #[test]
    fn tempo_change_reanchors_instead_of_extending_the_old_slope() {
        let tempo = TempoBpm::new(120.).unwrap();
        let map = ConstantTempoMap::new(tempo, 48000).unwrap();
        let mut node = ForgeNode::prepare(map, Patch::wobble(), &[]).unwrap();
        node.set_live_transport(120., 0, 0.);
        node.set_live_transport(140., 64, 64. * 120. / (60. * 48000.));
        assert_eq!(node.transport_anchor_sample, 64);
        node.live_gate(
            LiveGate::NoteOn {
                lane: 0,
                key: 60,
                velocity: 1.,
            },
            75,
            &mut (),
        );
        assert_eq!(node.state.slots[0].seed.note_tick, 3);
    }

    #[test]
    fn unanchored_live_tick_preserves_native_rounding_order() {
        let tempo = TempoBpm::new(108.).unwrap();
        let map = ConstantTempoMap::new(tempo, 48000).unwrap();
        let node = ForgeNode::prepare(map, Patch::wobble(), &[]).unwrap();
        assert_eq!(node.live_tick(400000), 14400.);
    }

    #[test]
    fn compiled_score_nodes_keep_their_plan_tempo_map() {
        let map = ConstantTempoMap::new(TempoBpm::DEFAULT, 48000).unwrap();
        let note = CompiledNote {
            start: 0,
            off: 100,
            lane: 0,
            key: 60,
            velocity: 100,
            note_tick: 0,
        };
        let mut node = ForgeNode::prepare(map, Patch::wobble(), &[note]).unwrap();
        node.set_live_tempo(240.);
        node.set_live_transport(240., 0, 0.);
        assert_eq!(node.map.tempo(), TempoBpm::DEFAULT);
        assert!(!node.transport_anchor_valid);
    }

    #[test]
    fn live_pitch_bend_uses_shared_voice_path() {
        struct Bend;
        impl Hooks for Bend {
            fn performance(&mut self) -> [f32; 3] {
                [0., 0.5, 0.]
            }
        }
        let map = ConstantTempoMap::new(TempoBpm::DEFAULT, 48000).unwrap();
        let make = || ForgeNode::prepare(map, Patch::wobble(), &[]).unwrap();
        let positions: Vec<_> = (0..256).collect();
        let on = [LiveEvent {
            sample: 0,
            gate: LiveGate::NoteOn {
                lane: 0,
                key: 60,
                velocity: 1.,
            },
        }];
        let mut plain = make();
        let mut bent = make();
        let mut a = vec![0.; 256];
        let mut b = vec![0.; 256];
        let mut ar = vec![0.; 256];
        let mut br = vec![0.; 256];
        plain.render_live(&positions, &on, &mut a, &mut ar, &mut ());
        bent.render_live(&positions, &on, &mut b, &mut br, &mut Bend);
        assert_ne!(a, b);
    }

    #[test]
    fn pressure_override_applies_only_to_marked_live_lanes_and_resets() {
        struct Pressure(Option<f32>);
        impl Hooks for Pressure {
            fn performance(&mut self) -> [f32; 3] {
                [0., 0., 0.25]
            }
            fn pressure_override(&mut self) -> Option<f32> {
                self.0
            }
        }

        let mut patch = Patch::wobble();
        patch.routes.fill(None);
        patch.routes[0] = Some(Route {
            source: Source::Pressure,
            via: None,
            dest: ParamId(4),
            depth: 1.,
        });
        let map = ConstantTempoMap::new(TempoBpm::DEFAULT, 48000).unwrap();
        let mut node = ForgeNode::prepare(map, patch, &[]).unwrap();
        node.set_live_pressure_override_lane(1, true);
        for (lane, key) in [(0, 60), (1, 64)] {
            node.live_gate(
                LiveGate::NoteOn {
                    lane,
                    key,
                    velocity: 1.,
                },
                0,
                &mut (),
            );
        }
        let mut hook = Pressure(Some(0.75));
        node.sample(0, &mut hook, ALL_TARGETS);
        assert_eq!(node.state.slots[0].sources.pressure, 0.25);
        assert_eq!(node.state.slots[1].sources.pressure, 0.75);

        hook.0 = None;
        node.sample(1, &mut hook, ALL_TARGETS);
        assert_eq!(node.state.slots[0].sources.pressure, 0.25);
        assert_eq!(node.state.slots[1].sources.pressure, 0.25);
    }

    #[test]
    fn automated_log_base_cache_matches_uncached_matrix_bits() {
        let map = ConstantTempoMap::new(TempoBpm::DEFAULT, 48000).unwrap();
        let mut patch = Patch::wobble();
        patch.routes.fill(None);
        let mut node = ForgeNode::prepare(map, patch, &[]).unwrap();
        struct Bases(f64, f64);
        impl Hooks for Bases {
            fn controls(&mut self, inputs: &mut [TrackInput; CONTROLS]) {
                inputs[0].base_plain = self.0;
                inputs[0].offset = self.1;
                inputs[1].base_plain = 4321.;
                inputs[1].offset = -self.1;
                inputs[2].base_plain = -0.;
            }
        }
        crate::alloc_guard::assert_no_alloc(|| {
            for (at, base) in [20., 4321., 4321_f64.next_up(), 20000., 800., 20.]
                .into_iter()
                .enumerate()
            {
                for sum in [-1.5, -0.05, 0., 0.123, 1.5] {
                    node.sample(at as i64, &mut Bases(base, sum), ALL_TARGETS);
                    for (i, (value, offset)) in [(base, sum), (4321., -sum), (-0., 0.)]
                        .into_iter()
                        .enumerate()
                    {
                        let expected = Matrix::resolve(&node.targets[i], value, offset).unwrap();
                        assert_eq!(
                            node.state.last_targets[i].unwrap().to_bits(),
                            expected.to_bits()
                        );
                    }
                }
            }
        });
    }

    #[test]
    fn released_high_slot_keeps_steal_residual_while_low_slot_restarts() {
        let mut patch = Patch::wobble();
        patch.envelopes[0].release_s = 0.001;
        let mut notes: Vec<_> = (0..32)
            .map(|lane| CompiledNote {
                lane,
                start: 0,
                off: 100,
                key: 36 + lane,
                velocity: 90,
                note_tick: 0,
            })
            .collect();
        notes.push(CompiledNote {
            lane: 0,
            start: 148,
            off: 400,
            key: 60,
            velocity: 80,
            note_tick: 6,
        });
        let map = ConstantTempoMap::new(TempoBpm::DEFAULT, 48000).unwrap();
        let mut node = ForgeNode::prepare(map, patch, &notes).unwrap();
        crate::alloc_guard::assert_no_alloc(|| {
            for at in 0..147 {
                node.sample(at, &mut (), ALL_TARGETS);
            }
            // Seed an independent residual one frame before release finishes.
            assert!(node.state.slots[31].id.is_some());
            node.state.slots[31].fade.replace([1., -0.5], 48000);
            node.sample(147, &mut (), ALL_TARGETS);
            assert!(node.state.slots[31].id.is_none());
            node.sample(148, &mut (), ALL_TARGETS);
            assert!(node.state.slots[0].id.is_some());
            assert_eq!(node.state.slots[31].last, [46. / 48., -23. / 48.]);
            for at in 149..195 {
                node.sample(at, &mut (), ALL_TARGETS);
            }
            assert_eq!(node.state.slots[31].last, [0.; 2]);
        });
    }

    #[test]
    fn shared_targets_match_individual_ramps_across_chase_and_local_via() {
        struct Motion;
        impl Hooks for Motion {
            fn controls(&mut self, inputs: &mut [TrackInput; CONTROLS]) {
                let at = inputs[0].sample;
                inputs[0].offset = if at < 90 { 0.12 } else { -0.08 };
                inputs[5].base_plain = if at < 140 { 0. } else { 0.6 };
                inputs[2].offset = if at % 70 < 30 { 0.1 } else { 0. };
                inputs[1].offset = -0.125;
                inputs[6].base_plain = 0.003;
            }
        }
        let make = |rate, parallel| {
            let mut p = Patch::wobble();
            p.parallel = parallel;
            p.envelopes[0].release_s = 0.005;
            p.routes[4] = Some(Route {
                source: Source::Constant,
                via: None,
                dest: ParamId(1),
                depth: 0.125,
            });
            p.routes[5] = Some(Route {
                source: Source::Lfo(1),
                via: Some(Source::Key),
                dest: ParamId(4),
                depth: 0.15,
            });
            p.global[2] = false;
            p.lfos[2].origin = Origin::Note;
            p.routes[1] = Some(Route {
                source: Source::Lfo(3),
                via: Some(Source::Env(3)),
                dest: ParamId(4),
                depth: 0.2,
            });
            p.routes[2] = Some(Route {
                source: Source::Constant,
                via: Some(Source::Velocity),
                dest: ParamId(4),
                depth: -0.1,
            });
            p.routes[3] = Some(Route {
                source: Source::Macro(1),
                via: Some(Source::Lfo(1)),
                dest: ParamId(0),
                depth: 0.3,
            });
            p.macros[0] = 0.4;
            let a = CompiledNote {
                start: 0,
                off: 900,
                lane: 0,
                key: 48,
                velocity: 90,
                note_tick: 0,
            };
            ForgeNode::prepare(
                ConstantTempoMap::new(TempoBpm::DEFAULT, rate).unwrap(),
                p,
                &[
                    a,
                    CompiledNote {
                        start: 112,
                        lane: 1,
                        key: 52,
                        velocity: 60,
                        note_tick: 4,
                        ..a
                    },
                ],
            )
            .unwrap()
        };
        for (rate, parallel, split) in [(44100, false, 360), (48000, true, 379)] {
            let mut fast = make(rate, parallel);
            let mut swapped = make(rate, parallel);
            let mut reference = make(rate, parallel);
            reference.dependencies.local.fill(true);
            reference.dependencies.env.fill(true);
            reference.dependencies.lfo.fill(true);
            let times: Vec<_> = (0..450).chain(190..1300).collect();
            let mut expected = vec![0.; times.len()];
            let mut actual = expected.clone();
            let mut right = actual.clone();
            let mut expected_right = actual.clone();
            crate::alloc_guard::assert_no_alloc(|| {
                reference.render_with(&times, &mut expected, &mut expected_right, &mut Motion);
                fast.render_with(
                    &times[..split],
                    &mut actual[..split],
                    &mut right[..split],
                    &mut Motion,
                );
                // Oscillator two has completed N-1 steps of its five ms opening.
                assert!(swapped.transfer_from(&mut fast));
                swapped.render_with(
                    &times[split..],
                    &mut actual[split..],
                    &mut right[split..],
                    &mut Motion,
                );
            });
            assert!(expected.iter().any(|x| x.abs() > 0.001));
            assert!(
                expected
                    .iter()
                    .zip(&expected_right)
                    .any(|(l, r)| (l - r).abs() > 1e-5)
            );
            assert!(!swapped.has_pending_tail());
            for (a, b) in actual
                .iter()
                .chain(&right)
                .zip(expected.iter().chain(&expected_right))
            {
                assert_eq!(a.to_bits(), b.to_bits());
            }
        }
    }

    #[test]
    fn patterned_oscillator_restarts_on_notes_and_invalidates_changed_topology() {
        let map = ConstantTempoMap::new(TempoBpm::new(140.).unwrap(), 48000).unwrap();
        let make = |rate| {
            let mut patch = Patch::wobble();
            patch.lfos[0].shape = Shape::Square;
            patch.lfos[0].rate = Rate::Sync(Division::new(4, Feel::Straight).unwrap());
            let value = serde_json::json!({"steps":[{"length":"1/4", "rate":rate}]});
            patch.patterns[0] = Some(Box::new(
                crate::modulators::rate_pattern(&value, "lfo1.pattern").unwrap(),
            ));
            patch
        };
        let mut original = ForgeNode::prepare(map, make("1/8T"), &[]).unwrap();
        let mut same = ForgeNode::prepare(map, make("1/8T"), &[]).unwrap();
        let mut changed = ForgeNode::prepare(map, make("1/8"), &[]).unwrap();
        let mut local = make("1/8T");
        local.global[0] = false;
        local.lfos[0].origin = Origin::Note;
        crate::alloc_guard::assert_no_alloc(|| {
            assert_eq!(original.controls(6856, &mut ()).shared[0], -1.);
            let frame = original.controls(6857, &mut ());
            assert_eq!(frame.shared[0], 1.);
            let mut clock = frame.clock;
            clock.seed.note_tick = 80;
            assert_eq!(local.lfo(0, clock), -1.);
            assert!(same.transfer_from(&mut original));
            assert!(!changed.transfer_from(&mut same));
        });
        local.lfos[0].rate = Rate::FreeHz(4.);
        assert!(ForgeNode::prepare(map, local, &[]).is_err());
    }

    #[test]
    fn rounded_grid_edges_and_eight_bar_wrap() {
        let map = ConstantTempoMap::new(TempoBpm::new(140.).unwrap(), 48000).unwrap();
        let mut patch = Patch::wobble();
        patch.lfos[0].shape = Shape::Square;
        let n = ForgeNode::prepare(map, patch, &[]).unwrap();
        let tick = |t| map.ticks_to_samples(Ticks(t)).get();
        let value = |at| n.controls(at, &mut ()).shared[0];
        assert_eq!(tick(320), 6857);
        assert!(value(6856) < 0. && value(6857) > 0.);
        assert_eq!(value(tick(8 * 3840)), value(0));
    }

    #[test]
    fn chase_excludes_released_and_replays_boundary_once() {
        let map = ConstantTempoMap::new(TempoBpm::DEFAULT, 48000).unwrap();
        let first = CompiledNote {
            lane: 0,
            start: 0,
            off: 100,
            key: 60,
            velocity: 64,
            note_tick: -10,
        };
        let mut n = ForgeNode::prepare(
            map,
            Patch::wobble(),
            &[
                first,
                CompiledNote {
                    lane: 1,
                    off: 200,
                    ..first
                },
                CompiledNote {
                    start: 100,
                    off: 200,
                    key: 65,
                    ..first
                },
            ],
        )
        .unwrap();
        n.render(&[100], &mut [0.], &mut [0.]);
        assert_eq!(n.state.slots.iter().filter(|s| s.id.is_some()).count(), 2);
        assert_eq!(n.state.slots[0].sources.env[0], 0.8);
        assert_eq!(n.state.slots[1].seed.key, 65);
        assert!(n.state.slots[1].sources.env[0] < 0.01);
    }
}
