//! The render plan and the plan compiler (SPEC §2.1, §3.5, R-RT-02,
//! R-ENG-01..05, R-ENG-07).
//!
//! A [`RenderPlan`] is an immutable, preallocated description of everything
//! the audio thread needs. Building one may allocate; executing one must not.
//! Mutable real-time state (device instances, smoothers, delay lines, scratch
//! buffers) lives inside the plan in an [`RtCell`] that only the engine which
//! *claimed* the plan touches (see [`RenderPlan::claim`]).

use std::cell::UnsafeCell;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use rizz_core::params::{ParamDesc, ParamScale, ParamUnit};
use rizz_core::plugin_api::PluginProcessor;
use rizz_core::processor::{ParamBlock, Processor};
use rizz_core::time::{ConstantTempoMap, TimeMap};
use rizz_core::validate::{Issue, IssueKind, Location, Severity, validate};
use rizz_core::{
    BuiltinKind, ClipId, DeviceId, DeviceKind, DeviceSlot, Document, FadeShape, PluginInstanceId,
    Ticks, TrackId,
};

use crate::adapters::{
    MediaBuffer, MediaProvider, PluginCheckoutError, PluginProvider, ProcessorFactory,
};
use crate::clip_index::{ClipIndex, ClipLookup};
use crate::config::EngineConfig;
use crate::mix::{Graph, Role, dsp::Channel, v2::Tap};
use crate::rt::{LinearSmoother, MeterAcc, PositionHistory, StereoDelay};

// ---------------------------------------------------------------------------
// Mixer parameters (fast parameter path, §2.1)
// ---------------------------------------------------------------------------

/// Volume values at or below this are silence (`-inf` dB cannot be stored in
/// a [`ParamBlock`], which ignores non-finite writes).
pub const VOLUME_FLOOR_DB: f32 = -150.0;

const VOLUME_DESC: ParamDesc = ParamDesc {
    key: "volume_db",
    name: "Volume",
    unit: ParamUnit::Db,
    min: VOLUME_FLOOR_DB,
    max: 6.0,
    default: 0.0,
    scale: ParamScale::Db,
    smoothing_ms: 20.0,
    choices: &[],
};

const PAN_DESC: ParamDesc = ParamDesc {
    key: "pan",
    name: "Pan",
    unit: ParamUnit::Pan,
    min: -1.0,
    max: 1.0,
    default: 0.0,
    scale: ParamScale::Linear,
    smoothing_ms: 20.0,
    choices: &[],
};

/// Track mixer parameter table: slot [`MIX_VOLUME_SLOT`] = `volume_db`,
/// slot [`MIX_PAN_SLOT`] = `pan` (R-ENG-03, R-DSP-05).
pub const TRACK_MIX_PARAMS: &[ParamDesc] = &[VOLUME_DESC, PAN_DESC];
/// Master mixer parameter table: slot [`MIX_VOLUME_SLOT`] = `volume_db`.
pub const MASTER_MIX_PARAMS: &[ParamDesc] = &[VOLUME_DESC];
/// Volume slot index in the mixer blocks.
pub const MIX_VOLUME_SLOT: usize = 0;
/// Pan slot index in the track mixer block.
pub const MIX_PAN_SLOT: usize = 1;

/// Mute/solo changes ramp over this many milliseconds.
const AUDIBLE_RAMP_MS: f32 = 5.0;

/// dB → linear with the [`VOLUME_FLOOR_DB`] floor.
#[must_use]
pub(crate) fn volume_to_linear(db: f32) -> f32 {
    if !db.is_finite() || db <= VOLUME_FLOOR_DB {
        0.0
    } else {
        10f32.powf(db / 20.0)
    }
}

fn volume_param(db: f32) -> f32 {
    if db.is_finite() {
        db.clamp(VOLUME_FLOOR_DB, 6.0)
    } else {
        VOLUME_FLOOR_DB
    }
}

// ---------------------------------------------------------------------------
// Compile report
// ---------------------------------------------------------------------------

/// What a compile finding is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompileIssueKind {
    /// The engine configuration is out of range (see [`EngineConfig::is_valid`]).
    InvalidConfig,
    /// A document validation finding (see [`rizz_core::validate`]).
    Validation,
    /// A clip's media is not in the pool or not decoded; the clip is silent.
    MediaUnavailable,
    /// A supported synth pattern exceeds the render budget and needs its backing media.
    SynthBudgetExceeded,
    /// A clip's source range was clamped to the media length (§3.2).
    SourceClamped,
    /// A device could not be created; it passes audio through.
    DeviceUnavailable,
    /// A live or retiring plan owns this plugin. Retry after its release,
    /// recompiling against the last submitted plan, not the rejected draft.
    ProcessorBusy(PluginInstanceId),
    /// Media has more than two channels; only channels 1 and 2 play.
    ExtraChannelsIgnored,
}

/// One compile finding.
#[derive(Debug, Clone, PartialEq)]
pub struct CompileIssue {
    /// Kind.
    pub kind: CompileIssueKind,
    /// Human-readable description (what happened and what to do).
    pub message: String,
}

/// Errors and warnings from [`compile`] (§8).
///
/// `compile` returns `Err(report)` when `errors` is non-empty; otherwise the
/// warnings are available from [`RenderPlan::report`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CompileReport {
    /// Problems that prevented building a plan.
    pub errors: Vec<CompileIssue>,
    /// Problems worked around (silent clips, pass-through devices, …).
    pub warnings: Vec<CompileIssue>,
}

impl CompileReport {
    fn warn(&mut self, kind: CompileIssueKind, message: String) {
        self.warnings.push(CompileIssue { kind, message });
    }
    fn error(&mut self, kind: CompileIssueKind, message: String) {
        self.errors.push(CompileIssue { kind, message });
    }
    /// Whether there are no errors and no warnings.
    #[must_use]
    pub fn is_clean(&self) -> bool {
        self.errors.is_empty() && self.warnings.is_empty()
    }
}

impl fmt::Display for CompileReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "plan compile: {} error(s), {} warning(s)",
            self.errors.len(),
            self.warnings.len()
        )?;
        for i in self.errors.iter().chain(&self.warnings) {
            write!(f, "; {}", i.message)?;
        }
        Ok(())
    }
}

impl std::error::Error for CompileReport {}

// ---------------------------------------------------------------------------
// Plan data
// ---------------------------------------------------------------------------

/// Interior-mutable real-time state of a plan.
///
/// Invariant: after a successful [`RenderPlan::claim`], only the claiming
/// engine (on its audio thread) accesses the contents, and it stops before it
/// gives up its `Arc` (retirement). Nobody else can reach the contents: the
/// accessor is crate-private and only the engine calls it.
pub(crate) struct RtCell<T>(UnsafeCell<T>);

// SAFETY: the contents are only accessed by the single engine that claimed
// the plan (an atomic swap guarantees at most one claimant), so there is
// never concurrent access; `T: Send` makes moving that access to the audio
// thread sound.
unsafe impl<T: Send> Sync for RtCell<T> {}

impl<T> RtCell<T> {
    fn new(v: T) -> Self {
        Self(UnsafeCell::new(v))
    }
}

/// A device's processing implementation.
pub(crate) enum DeviceProc {
    Instrument(Box<crate::instrument::Player>),
    Builtin(Box<dyn Processor>),
    Clocked(rizz_dsp::clocked::Effect),
    Plugin(Effect),
}

impl DeviceProc {
    pub(crate) fn reset(&mut self) {
        match self {
            Self::Builtin(p) => p.reset(),
            Self::Clocked(p) => p.processor().reset(),
            Self::Plugin(_) | Self::Instrument(_) => {}
        }
    }
}

/// Keep timing support on native checkouts without changing the frozen
/// processor contract or requiring custom providers to implement it.
pub(crate) enum Effect {
    Managed(Box<rizz_plugin_clap::host_service::ManagedProcessor>),
    Generic(Box<dyn PluginProcessor>),
}

impl Effect {
    pub(crate) fn process(
        &mut self,
        inputs: &[&[f32]; 2],
        key: Option<(&[f32], &[f32])>,
        outputs: &mut [&mut [f32]],
        frames: usize,
        events: &[rizz_core::plugin_api::ParamEvent],
        time: rizz_plugin_clap::PluginTransport,
    ) {
        match (self, key) {
            (Self::Managed(p), Some((kl, kr))) => p.process_at(
                &[inputs[0], inputs[1], kl, kr],
                outputs,
                frames,
                events,
                time,
            ),
            (Self::Managed(p), None) => p.process_at(inputs, outputs, frames, events, time),
            (Self::Generic(p), _) => p.process(inputs, outputs, frames, events),
        }
    }
}

/// Identity used to decide whether a device instance can carry over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DeviceSig {
    Builtin(BuiltinKind),
    Plugin {
        plugin_id: String,
        instance: PluginInstanceId,
        keyed: bool,
    },
}

impl DeviceSig {
    fn of(kind: &DeviceKind, keyed: bool) -> Self {
        match kind {
            DeviceKind::Builtin(k) => Self::Builtin(*k),
            DeviceKind::Clap {
                plugin_id,
                instance,
                ..
            } => Self::Plugin {
                plugin_id: plugin_id.clone(),
                instance: *instance,
                keyed,
            },
        }
    }
}

/// Immutable per-device description.
pub(crate) struct DeviceInfo {
    pub(crate) curves: Vec<crate::automation::Curve>,
    pub(crate) modulation: Vec<crate::modulators::inserts::Binding>,
    pub(crate) arrival: usize,
    pub(crate) score: Option<Box<crate::instrument::Score>>,
    pub(crate) id: DeviceId,
    pub(crate) sig: DeviceSig,
    pub(crate) crush_owner: Option<TrackId>,
    pub(crate) key_peak: Option<Box<crate::key_peak::KeyPeak>>,
    // The independent drain fixture cannot borrow a running InsertKey.
    #[cfg(test)]
    pub(crate) compiled_key_tap: Option<Tap>,
    pub(crate) enabled: bool,
    pub(crate) latency: u32,
    pub(crate) has_instance: bool,
    pub(crate) descs: &'static [ParamDesc],
    pub(crate) params: Arc<ParamBlock>,
    pub(crate) nonfinite: Arc<AtomicU64>,
}

/// Mutable per-device state.
pub(crate) struct DeviceRt {
    pub(crate) key: Option<Box<InsertKey>>,
    pub(crate) automation: ParamBlock,
    pub(crate) proc: Option<DeviceProc>,
    /// Running dry history and wet warmup (R-DSP-04).
    pub(crate) bypass: rizz_dsp::BypassState,
    pub(crate) in_l: Box<[f32]>,
    pub(crate) in_r: Box<[f32]>,
}

pub(crate) enum ClipSource {
    Media(Arc<dyn MediaBuffer>),
    Paged(rizz_core::MediaId, rizz_media::stream::Source),
    Synth(crate::synth::Synth),
}

impl ClipSource {
    fn is_audio(&self) -> bool {
        matches!(self, Self::Media(_) | Self::Paged(..))
    }
}

/// A clip scheduled in engine samples (R-ENG-01, R-ENG-02).
pub(crate) struct ClipSched {
    pub(crate) id: ClipId,
    /// Blend with the preceding clip for this many frames; zero = latest wins.
    pub(crate) crossfade: i64,
    /// Absolute start sample.
    pub(crate) start: i64,
    /// Length in samples (after clamping to the source).
    pub(crate) len: i64,
    /// First source frame (engine rate).
    pub(crate) src: usize,
    pub(crate) fade_in: i64,
    pub(crate) fade_out: i64,
    pub(crate) shape: FadeShape,
    pub(crate) gain: f32,
    pub(crate) source: ClipSource,
}

/// Only an explicitly paired, isolated crossing of two audio clips may mix.
/// The transition follows the actual audible overlap, including source clamps.
fn crossfade_frames(
    left: &rizz_core::Clip,
    right: &rizz_core::Clip,
    next: Option<Ticks>,
    a: &ClipSched,
    b: &ClipSched,
) -> i64 {
    if a.id != left.id()
        || left.start() >= right.start()
        || left.end() <= right.start()
        || left.end() >= right.end()
        || next.is_some_and(|t| t < left.end())
        || !a.source.is_audio()
        || !b.source.is_audio()
    {
        return 0;
    }
    let from = right
        .passthrough()
        .as_json()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
        .and_then(|v| {
            v.get("org.rizzdaw.crossfade.v1")?
                .as_str()?
                .parse::<ClipId>()
                .ok()
        });
    let length = a.start + a.len - b.start;
    if from == Some(a.id) && length > 0 && length < b.len {
        length
    } else {
        0
    }
}

impl ClipSched {
    /// Fade × gain at clip-local sample `k` (R-ENG-02).
    #[inline]
    pub(crate) fn gain_at(&self, k: i64) -> f32 {
        let mut g = self.gain;
        if k < self.fade_in {
            let x = k as f64 / self.fade_in as f64;
            g *= match self.shape {
                FadeShape::Linear => x,
                FadeShape::EqualPower => (x * std::f64::consts::FRAC_PI_2).sin(),
            } as f32;
        }
        let fo_start = self.len - self.fade_out;
        if self.fade_out > 0 && k >= fo_start {
            let x = (k - fo_start) as f64 / self.fade_out as f64;
            g *= match self.shape {
                FadeShape::Linear => 1.0 - x,
                FadeShape::EqualPower => (x * std::f64::consts::FRAC_PI_2).cos(),
            } as f32;
        }
        g
    }
}

/// Worker-resolved native source. The counter is shared across edits; the
/// mutable node itself is exclusively owned by the engine that claimed it.
pub(crate) struct ForgeInfo {
    pub(crate) input_delay: usize,
    pub(crate) id: DeviceId,
    pub(crate) latency: u32,
    pub(crate) nonfinite: Arc<AtomicU64>,
}

/// Immutable per-track description.
pub(crate) struct TrackInfo {
    pub(crate) forge: Option<ForgeInfo>,
    /// Parallel to TrackRt::inputs; None is direct, Some is a send.
    pub(crate) sends: Vec<Option<Tap>>,
    pub(crate) side_tap: Tap,
    // Independent serial fixtures must reject an edited detector even
    // when the replacement key has identical latency and tap geometry.
    #[cfg(test)]
    pub(crate) compiled_duck: Option<(TrackId, crate::mix::v2::Duck)>,
    pub(crate) pre: bool,
    pub(crate) id: TrackId,
    pub(crate) clips: Vec<ClipSched>,
    pub(crate) clip_index: ClipIndex,
    pub(crate) devices: Vec<DeviceInfo>,
    pub(crate) mix: Arc<ParamBlock>,
    pub(crate) audible: bool,
    pub(crate) latency: u32,
    pub(crate) departure: usize,
    pub(crate) pdc_delay: usize,
    pub(crate) to_master: bool,
    pub(crate) is_bus: bool,
}

/// Read a predecessor's selected stereo pair without consuming it. Each
/// consumer has its own compensation history (direct, send or detector).
pub(crate) struct Input {
    pub(crate) source: usize,
    pub(crate) gain: f32,
    pub(crate) delay: StereoDelay,
}

/// A detector joins the main signal at the input to one insert. At most
/// one of the two compensation lines has storage.
pub(crate) struct InsertKey {
    pub(crate) input: Input,
    pub(crate) tap: Tap,
    pub(crate) main_delay: StereoDelay,
}

/// Only live instruments need storage for a compensated input clock.
pub(crate) struct ForgeRt {
    pub(crate) node: crate::forge_node::ForgeNode,
    pub(crate) clock: Vec<i64>,
}

/// Mutable per-track state.
pub(crate) struct TrackRt {
    pub(crate) modulation: Option<Box<crate::modulators::Plan>>,
    pub(crate) forge: Option<Box<ForgeRt>>,
    pub(crate) devices: Vec<DeviceRt>,
    pub(crate) l: Box<[f32]>,
    pub(crate) r: Box<[f32]>,
    pub(crate) vol: LinearSmoother,
    pub(crate) pan: LinearSmoother,
    pub(crate) audible: LinearSmoother,
    pub(crate) pdc: StereoDelay,
    pub(crate) inputs: Vec<Input>,
    pub(crate) clip_delay: StereoDelay,
    pub(crate) signal_delay: StereoDelay,
    pub(crate) side: Option<Input>,
    pub(crate) channel: Option<Box<Channel>>,
    pub(crate) meter: MeterAcc,
}

/// Immutable master description.
pub(crate) struct MasterInfo {
    pub(crate) devices: Vec<DeviceInfo>,
    pub(crate) mix: Arc<ParamBlock>,
    pub(crate) latency: u32,
}

/// Mutable master state.
pub(crate) struct MasterRt {
    pub(crate) devices: Vec<DeviceRt>,
    pub(crate) l: Box<[f32]>,
    pub(crate) r: Box<[f32]>,
    pub(crate) vol: LinearSmoother,
    pub(crate) meter: MeterAcc,
}

/// All mutable state of a plan.
pub(crate) struct RtState {
    pub(crate) stream: Option<Box<crate::stream_source::StreamRt>>,
    pub(crate) tracks: Vec<TrackRt>,
    pub(crate) master: MasterRt,
    pub(crate) positions: Box<[i64]>,
    pub(crate) history: PositionHistory,
}

/// Where a device lives in the plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DevLoc {
    /// Track index, or `None` for the master chain.
    pub(crate) track: Option<usize>,
    pub(crate) index: usize,
}

/// What a plan node renders (R-ENG-07).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    /// A track: clips → devices → volume → pan → delay compensation.
    Track(TrackId),
    /// The master bus: sum → devices → volume.
    Master,
}

/// A node of the render graph with explicit dependencies (R-ENG-07).
///
/// `deps` are indices into [`RenderPlan::nodes`]. Nodes are stored in a valid
/// topological order. Phase 1 renders them sequentially; Phase 2 can run
/// nodes without mutual dependencies on worker threads without changing
/// this format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanNode {
    /// What the node renders.
    pub kind: NodeKind,
    /// Nodes that must finish first.
    pub deps: Vec<usize>,
}

static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

/// A compiled, immutable render plan (§2.1, §3.5). Opaque to the UI except
/// for the inspection and fast-parameter accessors below.
pub struct RenderPlan {
    pub(crate) stream: Option<Arc<crate::stream_source::Counters>>,
    generation: u64,
    pub(crate) config: EngineConfig,
    pub(crate) time_map: ConstantTempoMap,
    pub(crate) sync_plugins: bool,
    pub(crate) loop_samples: Option<(i64, i64)>,
    pub(crate) loop_enabled: bool,
    pub(crate) tracks: Vec<TrackInfo>,
    pub(crate) master: MasterInfo,
    nodes: Vec<PlanNode>,
    /// Sorted by id.
    pub(crate) device_index: Vec<(DeviceId, DevLoc)>,
    /// Sorted by id.
    pub(crate) track_index: Vec<(TrackId, usize)>,
    report: CompileReport,
    claimed: AtomicBool,
    pub(crate) playback_state: std::sync::atomic::AtomicU8,
    modulated: bool,
    rt: RtCell<RtState>,
}

impl fmt::Debug for RenderPlan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RenderPlan")
            .field("generation", &self.generation)
            .field("config", &self.config)
            .field("tracks", &self.tracks.len())
            .field("devices", &self.device_index.len())
            .field("nodes", &self.nodes)
            .finish_non_exhaustive()
    }
}

impl RenderPlan {
    /// At least one live source survived destination and graph resolution.
    pub fn has_modulation(&self) -> bool {
        self.modulated
    }

    /// Requires live preparation or the checked paged export driver.
    pub fn has_paged_media(&self) -> bool {
        self.stream.is_some()
    }

    /// Per-plan counters, independent of backend and DSP xruns.
    pub fn stream_stats(&self) -> crate::StreamStats {
        self.stream
            .as_deref()
            .map_or_else(Default::default, crate::stream_source::Counters::snapshot)
    }

    pub(crate) fn stream_slot(&mut self) -> &mut Option<Box<crate::stream_source::StreamRt>> {
        &mut self.rt.0.get_mut().stream
    }

    /// Opt into sparse clip lookup on this freshly compiled plan. Call off
    /// the audio thread, before sharing the plan. Repeat after each recompile;
    /// omitting this step keeps the original linear scan.
    #[must_use]
    pub fn with_clip_index(mut self) -> Self {
        for track in &mut self.tracks {
            track.clip_index = ClipIndex::build(&track.clips);
        }
        self
    }

    /// Selected lookup path or scan fallback reason for a known track.
    #[must_use]
    pub fn clip_lookup(&self, id: TrackId) -> Option<ClipLookup> {
        Some(self.tracks[self.find_track(id)?].clip_index.lookup)
    }

    /// Process-unique, increasing number of this plan (diagnostics, tests).
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The configuration the plan was compiled for.
    #[must_use]
    pub fn config(&self) -> EngineConfig {
        self.config
    }

    /// The tick/sample map of the plan (tempo and engine rate).
    #[must_use]
    pub fn time_map(&self) -> &ConstantTempoMap {
        &self.time_map
    }

    /// Loop range in samples from the document, and whether it is enabled.
    #[must_use]
    pub fn loop_samples(&self) -> (Option<(i64, i64)>, bool) {
        (self.loop_samples, self.loop_enabled)
    }

    /// Compile warnings.
    #[must_use]
    pub fn report(&self) -> &CompileReport {
        &self.report
    }

    /// The render graph (R-ENG-07).
    #[must_use]
    pub fn nodes(&self) -> &[PlanNode] {
        &self.nodes
    }

    /// Track ids in render order.
    pub fn track_ids(&self) -> impl Iterator<Item = TrackId> + '_ {
        self.tracks.iter().map(|t| t.id)
    }

    pub(crate) fn find_device(&self, id: DeviceId) -> Option<DevLoc> {
        self.device_index
            .binary_search_by(|(d, _)| d.cmp(&id))
            .ok()
            .map(|i| self.device_index[i].1)
    }

    pub(crate) fn find_track(&self, id: TrackId) -> Option<usize> {
        self.track_index
            .binary_search_by(|(t, _)| t.cmp(&id))
            .ok()
            .map(|i| self.track_index[i].1)
    }

    pub(crate) fn device_info(&self, loc: DevLoc) -> &DeviceInfo {
        match loc.track {
            Some(t) => &self.tracks[t].devices[loc.index],
            None => &self.master.devices[loc.index],
        }
    }

    fn device(&self, id: DeviceId) -> Option<&DeviceInfo> {
        self.find_device(id).map(|l| self.device_info(l))
    }

    /// The device's fast-parameter block (UI writes, audio reads; §2.1).
    /// Slot `i` corresponds to [`Self::device_param_descs`]`[i]`.
    #[must_use]
    pub fn device_params(&self, id: DeviceId) -> Option<&Arc<ParamBlock>> {
        self.device(id).map(|d| &d.params)
    }

    /// Source and linear stereo peak at this device's compensated key input.
    /// Unconnected devices have no reading. Instant attack, 20 dB / 300 ms release.
    #[must_use]
    pub fn device_key_peak(&self, id: DeviceId) -> Option<(TrackId, f32)> {
        Some(self.device(id)?.key_peak.as_ref()?.read())
    }

    /// The device's parameter table (empty for plugins and unavailable devices).
    #[must_use]
    pub fn device_param_descs(&self, id: DeviceId) -> Option<&'static [ParamDesc]> {
        self.device(id).map(|d| d.descs)
    }

    /// Whether a compiled automation curve controls this built-in parameter.
    /// Inspect the bound curve IDs without parsing document lanes on each frame.
    #[must_use]
    pub fn builtin_param_automated(&self, id: DeviceId, key: &str) -> Option<bool> {
        let device = self.device(id)?;
        let slot = device.descs.iter().position(|desc| desc.key == key)?;
        Some(device.curves.iter().any(|curve| curve.id as usize == slot))
    }

    fn forge(&self, id: DeviceId) -> Option<&ForgeInfo> {
        self.tracks
            .iter()
            .filter_map(|t| t.forge.as_ref())
            .find(|f| f.id == id)
    }

    /// Non-finite samples scrubbed at this device's output so far (R-RT-03).
    /// The counter carries over across recompiles that keep the device.
    #[must_use]
    pub fn device_nonfinite_count(&self, id: DeviceId) -> Option<u64> {
        self.device(id)
            .map(|d| &d.nonfinite)
            .or_else(|| self.forge(id).map(|f| &f.nonfinite))
            .map(|count| count.load(Ordering::Relaxed))
    }

    /// Reported latency of a device in samples (R-ENG-05, R-DSP-04).
    #[must_use]
    pub fn device_latency(&self, id: DeviceId) -> Option<u32> {
        self.device(id)
            .map(|d| d.latency)
            .or_else(|| self.forge(id).map(|f| f.latency))
    }

    /// Whether the device has a working processor (`false` = pass-through).
    #[must_use]
    pub fn device_available(&self, id: DeviceId) -> Option<bool> {
        self.device(id)
            .map(|d| d.has_instance)
            .or_else(|| self.forge(id).map(|_| true))
    }

    /// The track's mixer block ([`TRACK_MIX_PARAMS`]).
    #[must_use]
    pub fn track_mix_params(&self, id: TrackId) -> Option<&Arc<ParamBlock>> {
        self.find_track(id).map(|i| &self.tracks[i].mix)
    }

    /// The master mixer block ([`MASTER_MIX_PARAMS`]).
    #[must_use]
    pub fn master_mix_params(&self) -> &Arc<ParamBlock> {
        &self.master.mix
    }

    /// Sum of the track's device latencies (R-ENG-05).
    #[must_use]
    pub fn track_latency(&self, id: TrackId) -> Option<u32> {
        self.find_track(id).map(|i| self.tracks[i].latency)
    }

    /// Compensation delay on the track's direct output (group or master).
    #[must_use]
    pub fn track_compensation(&self, id: TrackId) -> Option<usize> {
        self.find_track(id).map(|i| self.tracks[i].pdc_delay)
    }

    /// Master-chain latency (displayed, not compensated in Phase 1).
    #[must_use]
    pub fn master_latency(&self) -> u32 {
        self.master.latency
    }

    /// Total render latency on the master clock. The latest track departure
    /// reaches the master, directly or via a later group in the acyclic graph.
    /// Includes insert keys and sends as resolved by the compiler.
    #[must_use]
    pub fn output_latency(&self) -> usize {
        self.tracks.iter().map(|t| t.departure).max().unwrap_or(0) + self.master_latency() as usize
    }

    /// Extra delay needed to align a raw post-fader capture with the master.
    /// Parent/master inserts and compensation at intermediate buses count;
    /// the track's own latency is already present in the capture.
    #[must_use]
    pub fn post_fader_delay(&self, id: TrackId) -> Option<usize> {
        let track = &self.tracks[self.find_track(id)?];
        self.output_latency().checked_sub(track.departure)
    }

    /// Target of the compiled track mute/solo gate, including routes required
    /// for a solo. This is not a level reading or the current ramp value.
    #[must_use]
    pub fn track_gate_open(&self, id: TrackId) -> Option<bool> {
        Some(self.tracks[self.find_track(id)?].audible)
    }

    /// Claims exclusive access to the real-time state. Succeeds once per plan.
    pub(crate) fn claim(&self) -> bool {
        !self.claimed.swap(true, Ordering::AcqRel)
    }

    /// Mutable access to the real-time state.
    ///
    /// # Safety
    /// The caller must have successfully [`claim`](Self::claim)ed this plan
    /// and must not hold another reference obtained from this method.
    #[allow(clippy::mut_from_ref)]
    pub(crate) unsafe fn rt_mut(&self) -> &mut RtState {
        // SAFETY: guaranteed by the caller (exclusive claimant, no aliasing).
        unsafe { &mut *self.rt.0.get() }
    }
}

// ---------------------------------------------------------------------------
// Compiler
// ---------------------------------------------------------------------------

/// Compiles a document into a render plan (§3.5).
///
/// Device instances are created fresh; when the engine installs the plan it
/// still moves the running instances of devices with the same `DeviceId`
/// (and kind) from the active plan into it, so state carries over
/// (R-RT-02). Use [`recompile`] to avoid creating instances that will be
/// replaced anyway (important for plugins).
///
/// # Errors
/// A [`CompileReport`] with `errors` if the configuration is invalid or the
/// document has validation errors, or a required checkout is still busy.
pub fn compile(
    doc: (&Document, &Document, &crate::music_rack::Layers),
    media: &dyn MediaProvider,
    processors: &dyn ProcessorFactory,
    plugins: &dyn PluginProvider,
    config: EngineConfig,
) -> Result<RenderPlan, CompileReport> {
    Compiler {
        media,
        processors,
        plugins,
        config,
        previous: None,
        synth: crate::synth::SynthBudget::default(),
        delay_frames_left: DELAY_FRAME_BUDGET,
        report: CompileReport::default(),
    }
    .run(doc)
}

/// Like [`compile`], but pre-links devices with the `previous` plan
/// (R-RT-02): devices whose `DeviceId`, kind and engine configuration match a
/// working device in `previous` get **no** new instance; the engine moves the
/// running instance over at install time. Non-finite counters and unchanged
/// parameter blocks are shared. Changed parameters use private draft blocks:
/// take fast-path handles from the most recently submitted plan.
///
/// `previous` must be the most recently *submitted* plan of the engine. The
/// engine can source a carried instance from a skipped predecessor, but will
/// reject a plan with unresolved pre-links. After a fault, drain the retired
/// processors and use [`compile`] for the first replacement graph.
///
/// # Errors
/// As [`compile`].
pub fn recompile(
    doc: (&Document, &Document, &crate::music_rack::Layers),
    media: &dyn MediaProvider,
    processors: &dyn ProcessorFactory,
    plugins: &dyn PluginProvider,
    config: EngineConfig,
    previous: &RenderPlan,
) -> Result<RenderPlan, CompileReport> {
    Compiler {
        media,
        processors,
        plugins,
        config,
        previous: Some(previous),
        synth: crate::synth::SynthBudget::default(),
        delay_frames_left: DELAY_FRAME_BUDGET,
        report: CompileReport::default(),
    }
    .run(doc)
}

// 64 MiB per plan for stereo f32 delay storage. Bound reported latencies
// before allocation, including dry history, warmup scratch and track PDC.
// The resulting device sums (per track and master) also fit in u32.
const DELAY_FRAME_BUDGET: u64 = 1 << 23;

struct Compiler<'a> {
    media: &'a dyn MediaProvider,
    processors: &'a dyn ProcessorFactory,
    plugins: &'a dyn PluginProvider,
    config: EngineConfig,
    previous: Option<&'a RenderPlan>,
    synth: crate::synth::SynthBudget,
    delay_frames_left: u64,
    report: CompileReport,
}

fn issue_message(i: &Issue) -> String {
    i.to_string()
}

/// Compilation may fail or the draft may be skipped. Never publish its values
/// to an older plan; only deliberate fast-path edits write shared atomics.
fn draft_params(previous: Option<&Arc<ParamBlock>>, draft: ParamBlock) -> Arc<ParamBlock> {
    if let Some(prev) = previous
        && prev.len() == draft.len()
        && (0..draft.len()).all(|i| prev.get(i) == draft.get(i))
    {
        return Arc::clone(prev);
    }
    Arc::new(draft)
}

impl Compiler<'_> {
    fn run(
        mut self,
        (doc, original, layers): (&Document, &Document, &crate::music_rack::Layers),
    ) -> Result<RenderPlan, CompileReport> {
        let cfg = self.config;
        if !cfg.is_valid() {
            self.report.error(
                CompileIssueKind::InvalidConfig,
                format!(
                    "engine configuration is invalid (sample rate {} Hz, max block {}); {}",
                    cfg.sample_rate,
                    cfg.max_block,
                    EngineConfig::LIMITS
                ),
            );
            return Err(self.report);
        }
        // Core sees a MediaRef even for a generated score. Defer only its
        // range warning until we know whether this clip actually reads PCM.
        let mut media_ranges = std::collections::BTreeMap::new();
        for issue in validate(doc) {
            if issue.severity == Severity::Warning
                && issue.kind == IssueKind::SourceRangeExceedsMedia
                && let Location::Clip(_, id) = issue.location
            {
                media_ranges.insert(id, issue);
                continue;
            }
            match issue.severity {
                Severity::Error => self
                    .report
                    .error(CompileIssueKind::Validation, issue_message(&issue)),
                Severity::Warning => self
                    .report
                    .warn(CompileIssueKind::Validation, issue_message(&issue)),
            }
        }
        // Core validates non-negative start, positive length and fades within
        // length, but not their absolute endpoint. Check before Clip::end(),
        // fade arithmetic, media lookups or checking out any processors.
        for c in doc.tracks().iter().flat_map(|t| t.clips()) {
            if c.start().get().checked_add(c.length().get()).is_none() {
                self.report.error(
                    CompileIssueKind::Validation,
                    format!(
                        "clip {} ends beyond the tick range; shorten or move it earlier",
                        c.id()
                    ),
                );
            }
        }
        if !self.report.errors.is_empty() {
            return Err(self.report);
        }
        let Ok(time_map) = ConstantTempoMap::new(doc.tempo(), cfg.sample_rate) else {
            self.report.error(
                CompileIssueKind::InvalidConfig,
                "sample rate must be non-zero".to_owned(),
            );
            return Err(self.report);
        };

        let mut graph = match Graph::build(doc) {
            Ok(graph) => graph,
            Err(message) => {
                self.report.error(CompileIssueKind::Validation, message);
                return Err(self.report);
            }
        };
        for warning in graph.warnings {
            self.report.warn(CompileIssueKind::Validation, warning);
        }
        let mut tracks = Vec::with_capacity(doc.tracks().len());
        let mut track_rts = Vec::with_capacity(doc.tracks().len());
        let mut note_budget = 65536_usize;
        let mut lanes = Vec::new();
        for track in doc.tracks() {
            match crate::automation::Lanes::read(track) {
                Ok(data) if lanes.len() + data.lanes.len() <= crate::automation::MAX_LANES => {
                    lanes.extend(data.lanes)
                }
                Ok(_) => self.report.warn(
                    CompileIssueKind::Validation,
                    format!(
                        "{}: effect automation skipped (64 lanes per project)",
                        track.name()
                    ),
                ),
                Err(e) => self.report.warn(
                    CompileIssueKind::Validation,
                    format!("{}: {e}", track.name()),
                ),
            }
        }
        let mut has_score = false;
        let mut midi_banks = crate::forge_patch::RecipeBanks::default();
        let blocked = if doc.tracks().iter().any(|t| t.native_instrument().is_some()) {
            crate::forge_score::blocked_ids(doc)
        } else {
            Default::default()
        };
        for route in &graph.routes {
            let t = &doc.tracks()[route.document_index];
            let (mut devices, device_rts) = self.devices(
                t.devices(),
                doc.tempo().get() as f32,
                Some(t.id()),
                &route.keys,
            )?;
            if devices.iter().skip(1).any(|d| d.score.is_some()) {
                self.report.error(
                    CompileIssueKind::Validation,
                    "CLAP instrument must be the first track device".into(),
                );
                return Err(self.report);
            }
            let hosted = devices.first().is_some_and(|d| d.score.is_some());
            has_score |= hosted;
            let mut score = None;
            if let Some(first) = devices.first_mut()
                && first.enabled
                && let Some(s) = &mut first.score
            {
                if let DeviceSig::Plugin { instance, .. } = first.sig
                    && let Some(host) = self.plugins.instrument_host()
                {
                    s.steps(t, host, instance, &time_map);
                }
                score = Some(s);
            }
            let mut forge = None;
            let mut forge_info = None;
            let live_midi = t.native_instrument().is_some() && crate::forge_score::live_midi(t);
            if let Some(slot) = t.native_instrument().filter(|s| s.enabled) {
                let mut prepare = || {
                    if hosted {
                        return Err("Track already has a hosted instrument");
                    }
                    // Direct MIDI is self-contained, including during detached
                    // preflight. Only the print path needs a host WAV resolver.
                    let reserve = |count| {
                        note_budget
                            .checked_sub(count)
                            .ok_or("Plan exceeds 65536 instrument notes")
                    };
                    let (patch, notes, left) = if live_midi {
                        let (patch, notes) = crate::forge_print::BoundSource::live_midi(
                            doc,
                            t,
                            slot,
                            &time_map,
                            &mut midi_banks,
                        )
                        .map_err(|_| "Invalid Forge MIDI clips, slot or project inputs")?;
                        let left = reserve(notes.len())?;
                        (patch, notes, left)
                    } else {
                        let source =
                            crate::forge_score::read_indexed(doc, t, slot.id, &time_map, &blocked)?;
                        let left = reserve(source.notes.len())?;
                        (
                            self.processors.forge_patch(doc, t, &source)?,
                            source.notes,
                            left,
                        )
                    };
                    let node = crate::forge_node::ForgeNode::prepare(time_map, patch, &notes)
                        .map_err(|_| "Unsupported Forge patch or score")?;
                    Ok((node, left))
                };
                match prepare() {
                    Ok((node, left)) => {
                        let latency = node.latency_frames();
                        self.reserve_delay(2 * u64::from(latency))?;
                        let nonfinite = self
                            .previous
                            .and_then(|p| p.forge(slot.id))
                            .map(|old| old.nonfinite.clone())
                            .unwrap_or_default();
                        forge_info = Some(ForgeInfo {
                            input_delay: 0,
                            id: slot.id,
                            latency,
                            nonfinite,
                        });
                        forge = Some(Box::new(ForgeRt {
                            node,
                            clock: Vec::new(),
                        }));
                        note_budget = left;
                        has_score = true;
                    }
                    Err(reason) if live_midi => {
                        self.report.error(
                            CompileIssueKind::Validation,
                            format!("{}: {reason}", t.name()),
                        );
                        return Err(self.report);
                    }
                    Err(reason) => self.report.warn(
                        CompileIssueKind::Validation,
                        format!("{}: {reason}; using Forge compatibility print", t.name()),
                    ),
                }
            }
            let mut clips = Vec::with_capacity(t.clips().len());
            let mut earlier_end = Ticks::ZERO;
            // A disabled direct instrument is silent; its editable clips are
            // never a second synth layer or a compatibility audio source.
            for (i, c) in t
                .clips()
                .iter()
                .enumerate()
                .filter(|_| !live_midi && forge.is_none())
            {
                if i >= 2 {
                    earlier_end = earlier_end.max(t.clips()[i - 2].end());
                }
                if let Some(s) = score.as_mut()
                    && let Some(mref) = doc.media().get(&c.media())
                {
                    let src = rescale(c.source_offset().get(), cfg.sample_rate, mref.native_rate());
                    match s.pattern(c, &time_map, src, &mut note_budget) {
                        Ok(true) => continue,
                        Ok(false) => (),
                        Err(reason) => {
                            self.report
                                .error(CompileIssueKind::Validation, reason.into());
                            return Err(self.report);
                        }
                    }
                }
                if let Some(mut s) =
                    self.schedule_clip(doc, &time_map, c, media_ranges.get(&c.id()))
                {
                    // Check adjacency on the document, not the filtered list:
                    // an unavailable layer must never redirect a crossfade.
                    if i > 0
                        && earlier_end <= c.start()
                        && let Some(prev) = clips.last()
                    {
                        s.crossfade = crossfade_frames(
                            &t.clips()[i - 1],
                            c,
                            t.clips().get(i + 1).map(|n| n.start()),
                            prev,
                            &s,
                        );
                    }
                    clips.push(s);
                }
            }
            if let Some(s) = score {
                s.finish();
            }
            let latency = devices.iter().map(|d| d.latency).sum::<u32>()
                + forge_info.as_ref().map_or(0, |f| f.latency);
            let mix = ParamBlock::from_descs(TRACK_MIX_PARAMS);
            mix.set(MIX_VOLUME_SLOT, volume_param(t.volume_db().get()));
            mix.set(MIX_PAN_SLOT, PAN_DESC.clamp(t.pan()));
            let mix = draft_params(self.previous.and_then(|p| p.track_mix_params(t.id())), mix);
            let audible = !t.mute() && (route.through || route.needed);
            let patch = &route.patch;
            // Charge wet storage before Channel::new. Echo has two half-beat
            // lines; the eight mono room taps total less than 160 ms.
            match patch.role {
                Role::Echo => {
                    let frames = time_map.ticks_to_samples(Ticks(rizz_core::PPQ / 2)).get();
                    self.reserve_delay(frames.max(1) as u64)?;
                }
                Role::Room => self.reserve_delay(u64::from(cfg.sample_rate) * 80 / 1000 + 4)?,
                _ => (),
            }
            let process = matches!(patch.role, Role::Echo | Role::Room)
                || !patch.cutoff.is_empty()
                || !patch.pan.is_empty()
                || !patch.volume.is_empty()
                || route.side.is_some();
            let sr = cfg.sample_rate;
            track_rts.push(TrackRt {
                modulation: None,
                forge,
                devices: device_rts,
                l: vec![0.0; cfg.max_block].into_boxed_slice(),
                r: vec![0.0; cfg.max_block].into_boxed_slice(),
                vol: LinearSmoother::new(
                    volume_to_linear(mix.get(MIX_VOLUME_SLOT)),
                    LinearSmoother::ramp_samples(VOLUME_DESC.smoothing_ms, sr),
                ),
                pan: LinearSmoother::new(
                    mix.get(MIX_PAN_SLOT),
                    LinearSmoother::ramp_samples(PAN_DESC.smoothing_ms, sr),
                ),
                audible: LinearSmoother::new(
                    if audible { 1.0 } else { 0.0 },
                    LinearSmoother::ramp_samples(AUDIBLE_RAMP_MS, sr),
                ),
                pdc: StereoDelay::new(0),
                inputs: Vec::new(),
                clip_delay: StereoDelay::new(0),
                signal_delay: StereoDelay::new(0),
                side: None,
                channel: process
                    .then(|| Box::new(Channel::with_duck(patch, &time_map, route.duck))),
                meter: MeterAcc::new(sr),
            });
            tracks.push(TrackInfo {
                forge: forge_info,
                sends: Vec::new(),
                side_tap: route.duck.key_tap,
                #[cfg(test)]
                compiled_duck: None,
                pre: false,
                id: t.id(),
                clips,
                clip_index: ClipIndex::default(),
                devices,
                mix,
                audible,
                latency,
                departure: 0,
                pdc_delay: 0,
                to_master: route.output.is_none() && (route.through || !route.needed),
                is_bus: patch.role != Role::Track,
            });
        }

        let mut sources = match crate::modulators::inserts::schedule(
            original,
            layers,
            &mut graph.routes,
            &mut tracks,
            &mut track_rts,
        ) {
            Ok(sources) => sources,
            Err(message) => {
                self.report.error(CompileIssueKind::Validation, message);
                return Err(self.report);
            }
        };
        // A follower can open a previously hidden key and its upstream inputs.
        for ((info, rt), route) in tracks.iter_mut().zip(&mut track_rts).zip(&graph.routes) {
            if route.needed && !route.through {
                info.to_master = false;
                if !info.audible && !doc.tracks()[route.document_index].mute() {
                    info.audible = true;
                    rt.audible = LinearSmoother::new(
                        1.,
                        LinearSmoother::ramp_samples(AUDIBLE_RAMP_MS, cfg.sample_rate),
                    );
                }
            }
        }
        crate::modulators::inserts::link_layers(&tracks, &mut sources, layers);
        let nodes = self.connect(&graph.routes, &mut tracks, &mut track_rts, &mut sources)?;
        // One i64 costs a stereo frame. Keep history even before a lane is
        // added so an edit can automate audio still in the device chains.
        let mut history_len = tracks.iter().map(|t| t.departure).max().unwrap_or(0);
        let (mut mdevices, mut mdevice_rts) =
            self.devices(doc.master().devices(), doc.tempo().get() as f32, None, &[])?;
        let mut master_arrival = history_len;
        for d in &mut mdevices {
            d.arrival = master_arrival;
            master_arrival += d.latency as usize;
        }
        if !lanes.is_empty() {
            for (d, rt) in tracks
                .iter_mut()
                .zip(&mut track_rts)
                .flat_map(|(t, rt)| t.devices.iter_mut().zip(&mut rt.devices))
                .chain(mdevices.iter_mut().zip(&mut mdevice_rts))
            {
                if !crate::automation::bind(&lanes, d, &time_map, self.plugins.instrument_host()) {
                    self.report.warn(
                        CompileIssueKind::Validation,
                        format!(
                            "{}: invalid effect automation target or range skipped",
                            d.id
                        ),
                    );
                }
                if !d.curves.is_empty() {
                    history_len = history_len.max(d.arrival);
                    rt.automation = ParamBlock::new(d.descs.len());
                }
            }
        }
        crate::modulators::inserts::gather(&tracks, &mut sources, layers);
        let mut control_bytes = 64 * 1024 * 1024;
        let mut modulated = false;
        let paths: Vec<_> = tracks
            .iter()
            .zip(&sources)
            .map(|(info, s)| (info.departure, s.path))
            .collect();
        for (((track, rt), route), source) in tracks
            .iter_mut()
            .zip(&mut track_rts)
            .zip(&graph.routes)
            .zip(sources)
        {
            let owner = &doc.tracks()[route.document_index];
            rt.modulation = match crate::modulators::inserts::prepare(
                (source, &paths),
                &mut track.devices,
                &mut rt.devices,
                cfg.sample_rate,
                doc.tempo().get(),
                cfg.max_block,
                &mut control_bytes,
            ) {
                Ok(plan) => plan,
                Err(reason) => {
                    self.report.error(
                        CompileIssueKind::Validation,
                        format!("{}: {reason}", owner.name()),
                    );
                    return Err(self.report);
                }
            };
            modulated |= rt.modulation.is_some();
        }
        crate::modulators::inserts::bind_layers(
            &mut tracks,
            &mut track_rts,
            layers,
            original,
            &time_map,
        );
        // Timed inserts need positions without automation too. Check the
        // signature: a recompile can acquire its running instance at swap.
        let mut timed = false;
        for d in tracks.iter().flat_map(|t| &t.devices).chain(&mdevices) {
            if d.modulation.iter().any(|b| b.has_macro_lane()) {
                history_len = history_len.max(d.arrival);
                timed = true;
            }
            if let DeviceSig::Builtin(kind) = d.sig
                && rizz_dsp::clocked::Effect::requires_time(kind)
            {
                history_len = history_len.max(d.arrival);
                timed = true;
            }
        }
        self.reserve_delay(PositionHistory::storage_frames(history_len, timed))?;
        let position_count = if !lanes.is_empty()
            || modulated
            || timed
            || has_score
            || history_len > 0
            || track_rts.iter().any(|rt| rt.channel.is_some())
        {
            cfg.max_block
        } else {
            0
        };

        if mdevices.iter().any(|d| d.score.is_some()) {
            self.report.error(
                CompileIssueKind::Validation,
                "CLAP instrument cannot be a master device".into(),
            );
            return Err(self.report);
        }
        let mmix = ParamBlock::from_descs(MASTER_MIX_PARAMS);
        mmix.set(
            MIX_VOLUME_SLOT,
            volume_param(doc.master().volume_db().get()),
        );
        let mmix = draft_params(self.previous.map(RenderPlan::master_mix_params), mmix);
        let master_rt = MasterRt {
            devices: mdevice_rts,
            l: vec![0.0; cfg.max_block].into_boxed_slice(),
            r: vec![0.0; cfg.max_block].into_boxed_slice(),
            vol: LinearSmoother::new(
                volume_to_linear(mmix.get(MIX_VOLUME_SLOT)),
                LinearSmoother::ramp_samples(VOLUME_DESC.smoothing_ms, cfg.sample_rate),
            ),
            meter: MeterAcc::new(cfg.sample_rate),
        };
        let master = MasterInfo {
            latency: mdevices.iter().map(|d| d.latency).sum(),
            devices: mdevices,
            mix: mmix,
        };

        let mut device_index = Vec::new();
        for (ti, t) in tracks.iter().enumerate() {
            for (di, d) in t.devices.iter().enumerate() {
                device_index.push((
                    d.id,
                    DevLoc {
                        track: Some(ti),
                        index: di,
                    },
                ));
            }
        }
        for (di, d) in master.devices.iter().enumerate() {
            device_index.push((
                d.id,
                DevLoc {
                    track: None,
                    index: di,
                },
            ));
        }
        device_index.sort_by_key(|a| a.0);
        let mut track_index: Vec<(TrackId, usize)> =
            tracks.iter().enumerate().map(|(i, t)| (t.id, i)).collect();
        track_index.sort_by_key(|a| a.0);

        let sync_plugins = tracks
            .iter()
            .flat_map(|t| &t.devices)
            .chain(&master.devices)
            .any(|d| d.has_instance && matches!(d.sig, DeviceSig::Plugin { .. }));
        let loop_samples = doc.loop_range().map(|(s, e)| {
            (
                time_map.ticks_to_samples(s).get(),
                time_map.ticks_to_samples(e).get(),
            )
        });

        if !self.report.errors.is_empty() {
            return Err(self.report);
        }
        let paged = tracks
            .iter()
            .flat_map(|t| &t.clips)
            .any(|c| matches!(c.source, ClipSource::Paged(..)));
        Ok(RenderPlan {
            stream: paged.then(Arc::default),
            generation: NEXT_GENERATION.fetch_add(1, Ordering::Relaxed),
            config: cfg,
            time_map,
            sync_plugins,
            loop_samples,
            loop_enabled: doc.loop_enabled(),
            tracks,
            master,
            nodes,
            device_index,
            track_index,
            report: self.report,
            claimed: AtomicBool::new(false),
            playback_state: std::sync::atomic::AtomicU8::new(0),
            modulated,
            rt: RtCell::new(RtState {
                stream: None,
                tracks: track_rts,
                master: master_rt,
                positions: vec![-1; position_count].into_boxed_slice(),
                history: PositionHistory::for_plan(history_len, timed),
            }),
        })
    }

    fn delay(&mut self, frames: u32) -> Result<StereoDelay, CompileReport> {
        self.reserve_delay(u64::from(frames))?;
        Ok(StereoDelay::new(frames as usize))
    }

    /// Longest path to each summing junction. Device sums across the entire
    /// DAG fit in the delay budget. Musical echo/reverb are not device latency.
    fn connect(
        &mut self,
        routes: &[crate::mix::Route],
        tracks: &mut [TrackInfo],
        states: &mut [TrackRt],
        sources: &mut [crate::modulators::inserts::Sources],
    ) -> Result<Vec<PlanNode>, CompileReport> {
        let n = routes.len();
        let mut nodes: Vec<_> = tracks
            .iter()
            .map(|t| PlanNode {
                kind: NodeKind::Track(t.id),
                deps: Vec::new(),
            })
            .collect();
        nodes.push(PlanNode {
            kind: NodeKind::Master,
            deps: Vec::new(),
        });
        let mut arrivals = vec![0; n + 1];
        for (arrival, track) in arrivals.iter_mut().zip(tracks.iter()) {
            if let Some(forge) = &track.forge {
                *arrival = forge.latency;
            }
        }
        let mut departures = vec![0; n];
        for (i, route) in routes.iter().enumerate() {
            if let (Some(node), Some(state)) = (&mut tracks[i].forge, &mut states[i].forge) {
                let wait = sources[i].arrival(None, &departures);
                if wait > 0 {
                    self.reserve_delay(self.config.max_block as u64)?;
                    state.clock = vec![-1; self.config.max_block];
                    node.input_delay = wait as usize;
                    sources[i].forge_delay = node.input_delay;
                    arrivals[i] = arrivals[i].max(wait + node.latency);
                }
            }
            let mut signal = arrivals[i];
            nodes[i].deps.extend(sources[i].taps.iter().map(|t| t.1));
            for &(source, key) in &route.keys {
                nodes[i].deps.push(source);
                tracks[source].pre |= key.tap == Tap::PreFader;
            }
            for (d, rt) in tracks[i].devices.iter_mut().zip(&mut states[i].devices) {
                let follower = sources[i].arrival(Some(d.id), &departures);
                if follower > signal {
                    sources[i]
                        .delays
                        .push((d.id, self.delay(follower - signal)?));
                    signal = follower;
                }
                if let Some(&(source, key)) = route.keys.iter().find(|(_, k)| k.device == d.id) {
                    let aligned = signal.max(departures[source]);
                    d.key_peak = Some(Box::new(crate::key_peak::KeyPeak::new(
                        key.source,
                        self.config.sample_rate,
                    )));
                    #[cfg(test)]
                    {
                        d.compiled_key_tap = Some(key.tap);
                    }
                    rt.key = Some(Box::new(InsertKey {
                        input: Input {
                            source,
                            gain: 1.,
                            delay: self.delay(aligned - departures[source])?,
                        },
                        tap: key.tap,
                        main_delay: self.delay(aligned - signal)?,
                    }));
                    signal = aligned;
                }
                d.arrival = signal as usize;
                // All intrinsic latency has already been charged to the
                // bounded delay budget, even on bypassed inserts.
                signal += d.latency;
            }
            let key = route.side.map_or(0, |j| departures[j]);
            departures[i] = signal.max(key);
            tracks[i].departure = departures[i] as usize;
            if !tracks[i].clips.is_empty() || tracks[i].forge.is_some() {
                let intrinsic = tracks[i]
                    .forge
                    .as_ref()
                    .map_or(0, |f| f.latency + f.input_delay as u32);
                states[i].clip_delay = self.delay(arrivals[i] - intrinsic)?;
            }
            if let Some(j) = route.side {
                #[cfg(test)]
                {
                    tracks[i].compiled_duck = Some((tracks[j].id, route.duck));
                }
                tracks[j].pre |= route.duck.key_tap == Tap::PreFader;
                nodes[i].deps.push(j);
                states[i].signal_delay = self.delay(departures[i] - signal)?;
                states[i].side = Some(Input {
                    source: j,
                    gain: 1.,
                    delay: self.delay(departures[i] - key)?,
                });
            }
            for j in
                std::iter::once(route.output.unwrap_or(n)).chain(route.sends.iter().map(|s| s.0))
            {
                nodes[j].deps.push(i);
                arrivals[j] = arrivals[j].max(departures[i]);
            }
        }
        for (i, route) in routes.iter().enumerate() {
            let direct = route.output.unwrap_or(n);
            tracks[i].pdc_delay = (arrivals[direct] - departures[i]) as usize;
            if direct == n {
                states[i].pdc = self.delay(arrivals[n] - departures[i])?;
            }
            let output = route.output.map(|j| (j, None));
            for (j, send) in output
                .into_iter()
                .chain(route.sends.iter().map(|&(j, s)| (j, Some(s))))
            {
                // A soloed return needs the upstream copy, not the dry mix.
                if route.through || routes[j].needed {
                    let tap = send.map_or(Tap::PostFader, |s| s.tap);
                    tracks[i].pre |= tap == Tap::PreFader;
                    tracks[j].sends.push(send.map(|s| s.tap));
                    states[j].inputs.push(Input {
                        source: i,
                        gain: send.map_or(1., |s| volume_to_linear(s.db)),
                        delay: self.delay(arrivals[j] - departures[i])?,
                    });
                }
            }
            if tracks[i].pre {
                let frames = self.config.max_block;
                self.reserve_delay(frames as u64)?;
                // Second block of each plane is shared by every pre reader.
                states[i].l = vec![0.; frames * 2].into_boxed_slice();
                states[i].r = vec![0.; frames * 2].into_boxed_slice();
            }
        }
        for node in &mut nodes {
            node.deps.sort_unstable();
            node.deps.dedup();
        }
        Ok(nodes)
    }

    fn schedule_clip(
        &mut self,
        doc: &Document,
        tm: &ConstantTempoMap,
        c: &rizz_core::Clip,
        media_range: Option<&Issue>,
    ) -> Option<ClipSched> {
        let sr = self.config.sample_rate;
        let Some(mref) = doc.media().get(&c.media()) else {
            self.report.warn(
                CompileIssueKind::MediaUnavailable,
                format!(
                    "clip {} references unknown media; it will be silent",
                    c.id()
                ),
            );
            return None;
        };
        // source_offset is at the media's native rate (§3.2); convert to the
        // engine rate, rounding half away from zero.
        let src = rescale(c.source_offset().get(), sr, mref.native_rate());
        let synth = self.synth.compile(c, tm, src).unwrap_or_else(|reason| {
            self.report.warn(
                CompileIssueKind::SynthBudgetExceeded,
                format!(
                    "clip {}: {reason}; falling back to fixed audio. Reduce synth polyphony or note count to follow tempo changes",
                    c.id()
                ),
            );
            None
        });
        if synth.is_none()
            && let Some(issue) = media_range
        {
            self.report
                .warn(CompileIssueKind::Validation, issue_message(issue));
        }
        let (source, frames) = if let Some(synth) = synth {
            let frames = synth.frames;
            (ClipSource::Synth(synth), frames)
        } else if let Some(source) = self.media.paged(mref, sr) {
            if source.rate() != sr
                || sr != mref.native_rate()
                || source.channels() != usize::from(mref.channels())
                || source.frames() != mref.length_frames()
                || source.hash().to_hex().as_str() != mref.content_hash().as_str()
            {
                self.report.error(
                    CompileIssueKind::MediaUnavailable,
                    format!(
                        "paged media {} does not match the saved identity, format or engine rate",
                        mref.id()
                    ),
                );
                return None;
            }
            let frames = source.frames() as i64;
            (ClipSource::Paged(mref.id(), source), frames)
        } else if let Some(buf) = self.media.decoded(mref, sr) {
            if buf.channel_count() > 2 {
                self.report.warn(
                    CompileIssueKind::ExtraChannelsIgnored,
                    format!(
                        "media {} has {} channels; only channels 1 and 2 play",
                        mref.path_absolute(),
                        buf.channel_count()
                    ),
                );
            }
            let frames = i64::try_from(buf.frames()).unwrap_or(i64::MAX);
            (ClipSource::Media(buf), frames)
        } else {
            self.report.warn(
                CompileIssueKind::MediaUnavailable,
                format!(
                    "media for clip {} is not decoded yet ({}); it will be silent until \
                     it loads",
                    c.id(),
                    mref.path_absolute()
                ),
            );
            return None;
        };
        let ticks = |t: Ticks| tm.ticks_to_samples(t).get();
        let start = ticks(c.start());
        let end = ticks(c.end());
        let full_len = end - start;
        let fade_in = ticks(c.start() + c.fade_in()) - start;
        let fade_out = end - ticks(c.end() - c.fade_out());
        // Both terms are non-negative and can independently saturate to
        // i64::MAX. Compare against the remainder instead of adding them.
        let len = full_len.min((frames - src).max(0));
        // Rounded absolute endpoints can span one more frame than the
        // duration checked by core (§3.2). Only discount that frame when
        // the decoded source agrees with the declared native media.
        let boundary_rounding = full_len - len == 1
            && source.is_audio()
            && sr == mref.native_rate()
            && frames as u64 == mref.length_frames()
            && len == ticks(c.length());
        if len < full_len && !boundary_rounding {
            self.report.warn(
                CompileIssueKind::SourceClamped,
                format!(
                    "clip {} extends beyond the end of its media; it was shortened to \
                     the media length",
                    c.id()
                ),
            );
        }
        if len <= 0 || src < 0 {
            return None;
        }
        Some(ClipSched {
            id: c.id(),
            crossfade: 0,
            start,
            len,
            src: src as usize,
            fade_in: fade_in.clamp(0, len),
            fade_out: fade_out.clamp(0, len),
            shape: c.fade_shape(),
            gain: c.gain_db().to_linear(),
            source,
        })
    }

    fn reserve_delay(&mut self, stereo_frames: u64) -> Result<(), CompileReport> {
        let Some(left) = self.delay_frames_left.checked_sub(stereo_frames) else {
            self.report.error(
                CompileIssueKind::Validation,
                "mix needs more than 64 MiB of delay storage; reduce the latency or number of devices or effects".into(),
            );
            return Err(std::mem::take(&mut self.report));
        };
        self.delay_frames_left = left;
        Ok(())
    }

    fn devices(
        &mut self,
        slots: &[Arc<DeviceSlot>],
        bpm: f32,
        owner: Option<TrackId>,
        keys: &[(usize, crate::mix::v2::DeviceKey)],
    ) -> Result<(Vec<DeviceInfo>, Vec<DeviceRt>), CompileReport> {
        let mut infos = Vec::with_capacity(slots.len());
        let mut rts = Vec::with_capacity(slots.len());
        for slot in slots {
            let keyed = keys.iter().any(|(_, k)| k.device == slot.id());
            let (info, rt) = self.device(slot, bpm, owner, keyed)?;
            infos.push(info);
            rts.push(rt);
        }
        Ok((infos, rts))
    }

    fn device(
        &mut self,
        slot: &DeviceSlot,
        bpm: f32,
        owner: Option<TrackId>,
        keyed: bool,
    ) -> Result<(DeviceInfo, DeviceRt), CompileReport> {
        // Time belongs to this immutable plan. Set it on the draft before
        // comparing against a carried block, never mutate the live block.
        let draft_params_for = |descs: &[ParamDesc]| {
            let block = ParamBlock::from_values(descs, slot.params());
            if matches!(slot.kind(), DeviceKind::Builtin(BuiltinKind::Delay))
                && let Some(i) = descs.iter().position(|d| d.key == "bpm")
            {
                block.set(i, bpm);
            }
            block
        };
        let cfg = self.config;
        let sig = DeviceSig::of(slot.kind(), keyed);
        let crush_owner = owner.filter(|_| matches!(sig, DeviceSig::Builtin(BuiltinKind::Crush)));
        let instrument_host = match sig {
            DeviceSig::Plugin { instance, .. } => self
                .plugins
                .instrument_host()
                .filter(|host| host.is_instrument(instance)),
            _ => None,
        };
        let carried = self.previous.and_then(|p| {
            let d = p.device(slot.id())?;
            (d.has_instance
                && d.sig == sig
                && d.crush_owner == crush_owner
                && p.config.sample_rate == cfg.sample_rate
                && p.config.max_block == cfg.max_block)
                .then_some(d)
        });

        let (proc, latency, descs, params, has_instance) = if let Some(prev) = carried {
            let draft = draft_params_for(prev.descs);
            (
                None,
                prev.latency,
                prev.descs,
                draft_params(Some(&prev.params), draft),
                true,
            )
        } else {
            match slot.kind() {
                DeviceKind::Builtin(kind)
                    if let Some(mut clocked) = self.processors.create_clocked_for(*kind, slot) =>
                {
                    let p = clocked.processor();
                    p.set_sample_rate(cfg.sample_rate, cfg.max_block);
                    let descs = p.params();
                    let latency = p.latency_samples();
                    let block = Arc::new(draft_params_for(descs));
                    (
                        Some(DeviceProc::Clocked(clocked)),
                        latency,
                        descs,
                        block,
                        true,
                    )
                }
                DeviceKind::Builtin(kind) => match if *kind == BuiltinKind::Crush {
                    self.processors.create_crush(slot, crush_owner)
                } else {
                    self.processors.create(*kind, slot)
                } {
                    Ok(mut p) => {
                        p.set_sample_rate(cfg.sample_rate, cfg.max_block);
                        let descs = p.params();
                        let latency = p.latency_samples();
                        let block = Arc::new(draft_params_for(descs));
                        (Some(DeviceProc::Builtin(p)), latency, descs, block, true)
                    }
                    Err(why) => {
                        self.report.warn(
                            CompileIssueKind::DeviceUnavailable,
                            format!(
                                "device {} ({}) could not be created: {why}; it passes \
                                 audio through",
                                slot.id(),
                                kind.type_str()
                            ),
                        );
                        (None, 0, &[][..], Arc::new(ParamBlock::new(0)), false)
                    }
                },
                DeviceKind::Clap {
                    plugin_name,
                    plugin_id,
                    instance,
                    ..
                } => match if let Some(host) = self.plugins.instrument_host() {
                    host.checkout_with_key(*instance, cfg.sample_rate, cfg.max_block, keyed)
                        .map(|(p, latency)| {
                            if instrument_host.is_none() {
                                return (DeviceProc::Plugin(Effect::Managed(p)), latency);
                            }
                            (
                                DeviceProc::Instrument(Box::new(crate::instrument::Player::new(
                                    p,
                                    cfg.sample_rate,
                                ))),
                                latency,
                            )
                        })
                        .map_err(|e| {
                            if matches!(
                                e,
                                rizz_plugin_clap::host_service::PluginHostError::ProcessorBusy(_)
                            ) {
                                PluginCheckoutError::Busy(e.to_string())
                            } else {
                                PluginCheckoutError::Unavailable(e.to_string())
                            }
                        })
                } else if keyed {
                    Err(PluginCheckoutError::Unavailable(
                        "This provider cannot supply an auxiliary input".into(),
                    ))
                } else {
                    self.plugins
                        .checkout(slot, cfg.sample_rate, cfg.max_block)
                        .map(|pd| {
                            (
                                DeviceProc::Plugin(Effect::Generic(pd.processor)),
                                pd.latency_samples,
                            )
                        })
                } {
                    Ok((processor, latency)) => (
                        Some(processor),
                        latency,
                        &[][..],
                        Arc::new(ParamBlock::new(0)),
                        true,
                    ),
                    Err(PluginCheckoutError::Busy(why)) => {
                        self.report.error(
                            CompileIssueKind::ProcessorBusy(*instance),
                            format!("{why}; retry after the old processor is released"),
                        );
                        return Err(std::mem::take(&mut self.report));
                    }
                    Err(PluginCheckoutError::Unavailable(why)) => {
                        self.report.warn(
                            CompileIssueKind::DeviceUnavailable,
                            format!(
                                "plugin \"{plugin_name}\" ({plugin_id}) is unavailable: \
                                 {why}; it passes audio through"
                            ),
                        );
                        (None, 0, &[][..], Arc::new(ParamBlock::new(0)), false)
                    }
                },
            }
        };
        let nonfinite = self
            .previous
            .and_then(|p| p.device(slot.id()))
            .map_or_else(|| Arc::new(AtomicU64::new(0)), |d| Arc::clone(&d.nonfinite));
        let is_plugin = matches!(sig, DeviceSig::Plugin { .. });
        let scratch = if is_plugin { cfg.max_block } else { 0 };
        self.reserve_delay(2 * u64::from(latency))?;
        Ok((
            DeviceInfo {
                curves: Vec::new(),
                modulation: Vec::new(),
                arrival: 0,
                score: (has_instance && instrument_host.is_some()).then(Box::default),
                id: slot.id(),
                sig,
                crush_owner,
                key_peak: None,
                #[cfg(test)]
                compiled_key_tap: None,
                enabled: slot.enabled(),
                latency,
                has_instance,
                descs,
                params,
                nonfinite,
            },
            DeviceRt {
                key: None,
                automation: ParamBlock::new(0),
                proc,
                bypass: rizz_dsp::BypassState::new(latency),
                in_l: vec![0.0; scratch].into_boxed_slice(),
                in_r: vec![0.0; scratch].into_boxed_slice(),
            },
        ))
    }
}

/// `v * to / from`, rounded half away from zero.
pub(crate) fn rescale(v: i64, to: u32, from: u32) -> i64 {
    if from == 0 {
        return v;
    }
    let num = i128::from(v) * i128::from(to);
    let den = i128::from(from);
    let q = (2 * num.abs() + den) / (2 * den);
    let q = if num < 0 { -q } else { q };
    i64::try_from(q).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detached_live_midi_is_the_only_source_and_rejects_mixed_wrappers() {
        use rizz_core::{
            Clip, MediaId, MediaRef, NativeInstrumentSlot, Passthrough, ProjectId, ProjectMeta,
            Rgb, Track, document::Blake3Hex,
        };
        use serde_json::json;

        struct NoAudio;
        impl MediaProvider for NoAudio {
            fn decoded(&self, _: &MediaRef, _: u32) -> Option<Arc<dyn crate::MediaBuffer>> {
                panic!("direct MIDI must not resolve audio")
            }
        }
        let mid = MediaId::new();
        let media = MediaRef::new(
            mid,
            "C:/fixtures/Pattern.wav",
            Blake3Hex::new("ab".repeat(32)).unwrap(),
            1,
            48_000,
            96_000,
        )
        .unwrap();
        let doc = Document::new(ProjectMeta::new(
            ProjectId::new(),
            "MIDI",
            "2026-12-19T00:00:00Z",
            "0.1.0",
        ))
        .with_media(Arc::new(media));
        let fields = json!({"org.rizzdaw.pattern":{"version":1,"instrument":"synth","midi":{
            "version":1,"tone":"Silk","bars":1,"step":240,"root":0,"scale":"Chromatic",
            "notes":[{"start":0,"duration":960,"key":48,"velocity":100}]
        }}});
        let clip = Clip::new(ClipId::new(), mid, Ticks::ZERO, Ticks(3840))
            .unwrap()
            .with_passthrough(Passthrough::from_json(fields.to_string()));
        let slot = NativeInstrumentSlot {
            id: DeviceId::new(),
            enabled: true,
            patch_json: json!({"version":1,"set":{}}).to_string(),
        };
        let track = Track::new(TrackId::new(), "Live", Rgb::new(1, 2, 3))
            .with_native_instrument(Some(slot.clone()))
            .with_passthrough(Passthrough::from_json(
                r#"{"org.rizzdaw.live-midi":1}"#.to_owned(),
            ))
            .with_clip(Arc::new(clip.clone()));
        let build = |track| {
            crate::compile(
                &doc.clone().with_tracks(vec![Arc::new(track)]),
                &NoAudio,
                &crate::DspProcessorFactory,
                &crate::NoPlugins,
                EngineConfig::default(),
            )
        };
        let plan = build(track.clone()).unwrap();
        assert_eq!(plan.device_available(slot.id), Some(true));
        assert!(plan.tracks[0].clips.is_empty());
        let mut renderer = crate::OfflineRenderer::new(Arc::new(plan), 64).unwrap();
        let (mut l, mut r) = ([0.; 1024], [0.; 1024]);
        crate::alloc_guard::assert_no_alloc(|| renderer.render_into(&mut l, &mut r));
        assert!(l.iter().any(|s| s.abs() > 0.001));

        let disabled = track
            .clone()
            .with_native_instrument(Some(NativeInstrumentSlot {
                enabled: false,
                ..slot
            }));
        let plan = build(disabled).unwrap();
        assert!(plan.tracks[0].clips.is_empty() && plan.tracks[0].forge.is_none());
        let mut mixed = fields;
        mixed[crate::forge_score::KEY] = json!({});
        let clip = clip.with_passthrough(Passthrough::from_json(mixed.to_string()));
        assert!(build(track.with_clips(vec![Arc::new(clip)])).is_err());
    }

    #[test]
    fn rescale_rounds_half_away() {
        assert_eq!(rescale(44_100, 48_000, 44_100), 48_000);
        assert_eq!(rescale(1, 3, 2), 2); // 1.5 → 2
        assert_eq!(rescale(-1, 3, 2), -2);
        assert_eq!(rescale(10, 48_000, 48_000), 10);
    }

    #[test]
    fn mixer_tables_are_consistent() {
        for d in TRACK_MIX_PARAMS.iter().chain(MASTER_MIX_PARAMS) {
            assert_eq!(d.check(), Ok(()));
        }
        assert_eq!(volume_to_linear(VOLUME_FLOOR_DB), 0.0);
        assert!((volume_to_linear(-6.0) - 0.501_187).abs() < 1e-5);
    }
}
