//! Host-neutral editor state machine for one `manifold/plucked-string`
//! instance. Pure data in, intents out: no audio, no DSP, no fabricated play
//! state. Every mutation a musician confirms is emitted as typed intents
//! keyed by instance + stable parameter key; the host (Astra's controller)
//! owns applying them to the real voice adapter.
//!
//! Draft discipline mirrors the shared-instrument contract: panel gestures
//! edit one bound draft, nothing reaches the instance until Apply, Cancel
//! restores nothing because nothing was ever written, and a host-side
//! replacement invalidates the stale draft instead of silently overwriting
//! newer state.

use super::descriptor::{self, PARAMS, Param};
use rune::TextEdit;

/// Host-assigned stable instance identity. The panel never fabricates one:
/// the development fixture uses the explicit fixture id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct InstanceId(pub u64);

/// Instance health as certified by the host. Missing or incompatible
/// instruments render inert and recoverable; their original state bytes are
/// preserved untouched in the instance record.
#[derive(Clone, Debug, PartialEq)]
#[allow(dead_code)] // non-ready states are supplied by the integrating host
pub enum Health {
    Ready,
    /// The adapter/dependency is absent. Original bytes preserved; MIDI
    /// stays editable host-side.
    Missing,
    /// State bytes failed certification (schema/type/version/range).
    Incompatible { reason: String },
}

impl Health {
    #[allow(dead_code)]
    pub fn ready(&self) -> bool {
        matches!(self, Health::Ready)
    }
    #[allow(dead_code)]
    pub fn label(&self) -> &'static str {
        match self {
            Health::Ready => "Ready",
            Health::Missing => "Missing",
            Health::Incompatible { .. } => "Incompatible",
        }
    }
}

/// Whether printing this instance's output to audio is available, as
/// certified by the host (U20). The panel never invents availability —
/// an unavailable print carries the host's exact reason so the disabled
/// control can expose it to accessibility instead of being silently inert.
#[derive(Clone, Debug, PartialEq)]
pub enum PrintAvailability {
    Available,
    Unavailable { reason: String },
}

impl PrintAvailability {
    pub fn available(&self) -> bool {
        matches!(self, PrintAvailability::Available)
    }
}

/// One instrument instance as the host last reported it.
#[derive(Clone, Debug)]
pub struct Instance {
    pub id: InstanceId,
    pub name: String,
    /// U24: the device family this instance belongs to. The editor's saved
    /// control surface is keyed by it — values are never reinterpreted
    /// against another device's descriptor.
    pub family: DeviceFamily,
    pub health: Health,
    /// Last applied physical values in PARAMS order.
    pub applied: [f32; 7],
    /// Host revision counter: bumps on every host-side replacement. A draft
    /// taken at an older revision is stale.
    pub revision: u64,
    /// Original serialized state bytes, preserved byte-exact whenever health
    /// is not Ready or whenever the host supplied them. Never mutated here.
    pub original_bytes: Option<Vec<u8>>,
    /// Host-certified print availability (U20). Default unavailable with an
    /// honest reason: a host that never certifies printing never shows an
    /// active print control.
    pub print_availability: PrintAvailability,
}

impl Instance {
    pub fn fixture(id: InstanceId, name: &str) -> Self {
        let values = descriptor::parse_core_state(descriptor::CORE_FIXTURE)
            .expect("the pinned contract fixture always parses");
        Self {
            id,
            name: name.to_owned(),
            family: DeviceFamily::Strings,
            health: Health::Ready,
            applied: values,
            revision: 0,
            original_bytes: Some(descriptor::CORE_FIXTURE.as_bytes().to_vec()),
            print_availability: PrintAvailability::Unavailable {
                reason: "print pipeline not connected in the development fixture".to_owned(),
            },
        }
    }

    /// U24 granular development-fixture instance at the descriptor defaults.
    /// Visibly development content; state bytes are generated, never a real
    /// device serialization.
    pub fn fixture_granular(id: InstanceId, name: &str) -> Self {
        let mut values = [0.0f32; 7];
        for (slot, p) in descriptor::GRANULAR_PARAMS.iter().enumerate() {
            values[slot] = p.default;
        }
        Self {
            id,
            name: name.to_owned(),
            family: DeviceFamily::Granular,
            health: Health::Ready,
            applied: values,
            revision: 0,
            original_bytes: None,
            print_availability: PrintAvailability::Unavailable {
                reason: "print pipeline not connected in the development fixture".to_owned(),
            },
        }
    }
}

/// Host-supplied live readings. The panel binds feedback exclusively to
/// readings the host actually supplied through `Action::SupplyFeedback`;
/// absent readings render as an explicit disconnected state, never a
/// fabricated value.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Feedback {
    /// Peak output level in dBFS, when the host measured one.
    pub level_dbfs: Option<f32>,
    /// Voices the host reports as sounding.
    pub voices: Option<u32>,
    /// Host timestamp of the reading, opaque to the panel.
    pub stamp: u64,
}

/// Host-supplied automation lane state for one parameter, mirroring the
/// contract that base values persist separately from lane data. The panel
/// displays lane state only when the host supplies it; nothing is ever
/// fabricated.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lane {
    /// A lane exists for this parameter at all.
    pub exists: bool,
    /// Lane currently contributes (has points / is enabled).
    pub active: bool,
    /// Host-measured current lane contribution, when supplied. Display only;
    /// never editable through the panel.
    pub supplied_value: Option<f32>,
    /// Opaque host timestamp of the reading.
    pub stamp: u64,
}

/// One host-supplied modulation reading for a parameter: display-only,
/// timestamped opaquely by the host clock. The panel never invents values
/// and never treats a frozen value as live — liveness is host-signalled.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Modulation {
    pub value: f32,
    /// Opaque host timestamp; display-only ordering information.
    pub stamp: u64,
}

/// Supplied waveform data: peak bins plus the region the musician is
/// navigating, all in sample units. Data-only — the panel renders exactly
/// what was supplied and nothing else; absence of data is an honest empty
/// state, never a fabricated waveform.
#[derive(Clone, Debug, PartialEq)]
pub struct Waveform {
    pub sample_count: u64,
    /// (min, max) peak pairs per bin over the whole sample.
    pub peaks: Vec<(f32, f32)>,
    /// Selected region in samples, start < end, both within sample_count.
    pub region: (u64, u64),
    /// Visible window in samples.
    pub view: (u64, u64),
}

/// Deterministic generated fixture peaks — visibly development content,
/// generated locally rather than read from any audio. One cycle of a
/// decaying sinusoid, quantized into bins.
pub fn generated_fixture_peaks(bins: usize, _sample_count: u64) -> Vec<(f32, f32)> {
    (0..bins)
        .map(|i| {
            let x = i as f32 / bins as f32;
            let env = (1.0 - x * 0.8).max(0.1);
            let amp = (x * std::f32::consts::TAU * 6.0).sin() * env;
            (-amp.abs(), amp.abs())
        })
        .collect()
}

/// U23: verification truth for supplied peaks. Peaks are only ever
/// host-supplied data; this records whether the host has certified them
/// against the actual sample content. Unverified is the honest default —
/// never treated as verified by implication.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeakTruth {
    /// Supplied but not yet certified against the content.
    Unverified,
    /// Host-certified to match the sample content exactly.
    Verified,
    /// Host reports the peaks no longer match the content.
    Stale,
}

/// U23: host-supplied clip identity the granular region editor is bound to.
/// `generation` advances on any host-side clip change; editing truth
/// supplied under an older generation is stale and mutation refuses until
/// the host re-supplies.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipIdentity {
    pub name: String,
    pub generation: u64,
}

/// U23: true grain positions as reported by the host — actual data, never
/// synthesized locally. Positions are only meaningful against the region
/// they were computed for; the display derives staleness by comparison,
/// never by assumption.
#[derive(Clone, Debug, PartialEq)]
pub struct GrainPositions {
    /// (start, length) in samples, validated within content bounds at
    /// supply time — out-of-bounds supply is refused wholesale.
    pub positions: Vec<(u64, u64)>,
    /// The region these positions were computed for.
    pub computed_for: (u64, u64),
    /// Host-supplied sequence stamp for staleness auditing.
    pub stamp: u64,
}

/// Host-supplied facts about what a replacement would preserve. Absent
/// fields mean the host has not said — displayed as unknown, never
/// fabricated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Preservation {
    /// The clip/region identity survives the replacement.
    pub clip_identity: Option<bool>,
    /// MIDI note content survives; count supplied for honest display.
    pub midi_notes: Option<u64>,
}

/// A replacement preview draft: the musician is considering swapping one
/// instance's instrument for another. Nothing mutates until confirmed;
/// cancelling leaves every byte untouched.
#[derive(Clone, Debug, PartialEq)]
pub struct Replacement {
    pub instance: InstanceId,
    /// Candidate instrument stable key + display name.
    pub candidate_key: &'static str,
    pub candidate_name: &'static str,
    /// Host-supplied preservation facts; None until supplied.
    pub preservation: Option<Preservation>,
}

/// The initial automation surface per the issue #15 contract: decay and
/// brightness. Discovery exposes exactly these as automatable-first; other
/// controls are not falsely advertised.
pub const AUTOMATABLE_FIRST: [&str; 2] = ["decay", "brightness"];

/// Bound on parked per-instance drafts — memory and musician attention are
/// both finite. Eviction is explicit, never silent.
pub const PARKED_LIMIT: usize = 4;

pub fn automatable_first(key: &str) -> bool {
    AUTOMATABLE_FIRST.contains(&key)
}

/// Preset entry for the development fixture list. Real preset storage is
/// host-owned; this list is visibly development content.
#[derive(Clone, Debug)]
pub struct Preset {
    /// Stable identity: favorites, searches-in-progress and armed switches
    /// key on this — never on list position, so a host catalog refresh can
    /// reorder or repopulate freely.
    pub key: String,
    pub name: String,
    pub values: [f32; 7],
    pub favorite: bool,
}

/// U28: which control an exact-entry session belongs to. Primary rows are
/// indexed by the editor cursor; insert rows carry their chain identity so
/// a commit can never land on the wrong control after focus moves.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum EntryTarget {
    #[default]
    Primary,
    Insert { slot: u32, param: usize },
}

/// Numeric-entry transient: text being typed at one parameter plus the last
/// exact refusal, so the musician sees why a value did not commit.
#[derive(Clone, Debug, Default)]
pub struct Entry {
    pub error: Option<String>,
    pub target: EntryTarget,
}

/// U27: media collection truth of the clip's underlying media, exactly as
/// the host certified it. The warning surface derives from this — never
/// from guesses.
#[derive(Clone, Debug, PartialEq)]
pub enum MediaTruth {
    /// The media is collected into the project — portable, nothing to warn.
    Collected,
    /// The media is linked externally and has not been collected: moving or
    /// sharing the project silently loses it unless the musician acts.
    ExternalUncollected { path: String },
    /// The media is missing: the clip cannot sound. Exact reason visible.
    Missing { path: String },
}

impl MediaTruth {
    /// The exact warning text, or None when nothing needs warning.
    pub fn warning(&self) -> Option<String> {
        match self {
            MediaTruth::Collected => None,
            MediaTruth::ExternalUncollected { path } => Some(format!(
                "Media is linked externally and not collected — the project loses it when moved: {path}"
            )),
            MediaTruth::Missing { path } => Some(format!(
                "Media is missing — the clip cannot sound: {path}"
            )),
        }
    }
}

/// U39: one control's device-certified truth — the connected device's own
/// range and default, host-supplied wholesale. Interface descriptor ranges
/// are the contract envelope; device truth is what the hardware actually
/// does, and it is authoritative where it is narrower.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeviceControlTruth {
    pub min: f32,
    pub max: f32,
    pub default: f32,
}

/// Editor session for one instance.
#[derive(Clone, Debug)]
pub struct Editor {
    pub instance: InstanceId,
    /// Working copy; nothing reaches the instance until Apply.
    pub draft: [f32; 7],
    /// Host revision the draft was taken at.
    pub baseline_revision: u64,
    /// Committed applied-value snapshots for Undo; Redo is the forward arm.
    pub undo: Vec<[f32; 7]>,
    pub redo: Vec<[f32; 7]>,
    /// Keyboard roving stop, index into PARAMS.
    pub cursor: usize,
    pub entry: Option<Entry>,
    /// The entry field's edit buffer. Permanent — never inside the option —
    /// because the input framework writes through `on_edit` even for
    /// focus-off transitions delivered after cancellation; a missing buffer
    /// is a panic, so the buffer outlives the entry session.
    pub entry_edit: TextEdit,
    pub feedback: Option<Feedback>,
    /// Host-supplied automation lanes, keyed by parameter key. Absent key
    /// means the host has not reported — displayed as no lane, never
    /// fabricated.
    pub lanes: std::collections::HashMap<&'static str, Lane>,
    /// Latest supplied modulation reading per contract key.
    pub modulation: std::collections::HashMap<&'static str, Modulation>,
    /// Host-signalled modulation feed liveness. When false the panel shows
    /// the disconnected state instead of frozen values.
    pub modulation_connected: bool,
    /// U39: device-certified per-control truth, keyed by contract key.
    /// Absent key means the host has not certified that control — the
    /// interface descriptor governs, documented honestly as the fallback.
    pub device_truth: std::collections::HashMap<&'static str, DeviceControlTruth>,
    /// Supplied waveform data for region navigation; None until supplied.
    pub waveform: Option<Waveform>,
    /// U23: verification truth of the supplied peaks; resets to unverified
    /// on every fresh waveform supply.
    pub peak_truth: PeakTruth,
    /// U23: true grain positions, host-supplied only.
    pub grains: Option<GrainPositions>,
    /// U23: the host's current statement of the bound clip, if any.
    pub clip: Option<ClipIdentity>,
    /// U23: the clip generation the current waveform truth was supplied
    /// under. Mismatch with `clip` means the clip changed underneath —
    /// region mutation refuses until re-supply.
    pub clip_bound_generation: Option<u64>,
    /// U23: staged region edit while clip-bound. Real clip content follows
    /// the module's draft discipline: nothing emits until explicit apply,
    /// cancel restores the supplied baseline exactly. Unbound data-only
    /// navigation keeps U07's immediate data-only intents.
    pub region_draft: Option<(u64, u64)>,
    /// Host replacement landed after baseline: further edits are refused
    /// until the musician explicitly reloads or discards the draft.
    pub stale: bool,
    /// Host-reported descriptor-set identity differs from the session's:
    /// every mutation refuses — reinterpreting saved values against a
    /// different domain is corruption, not adaptation.
    pub descriptor_mismatch: bool,
    /// Dirty-switch protection: a preset choice is armed and modal until the
    /// musician confirms discarding the dirty draft.
    pub pending_switch: Option<usize>,
    /// U24: device family copied from the instance at open — the saved
    /// control surface keys off it for the session's lifetime.
    pub family: DeviceFamily,
    /// U24: host-supplied control-support truth. `None` means the host has
    /// not restricted anything: the descriptor is the contract and every
    /// key is supported. `Some` is the exact set of supported keys — every
    /// other descriptor key is explicitly unsupported: mutation refuses
    /// typed, and the panel renders an honest indication, never a fake
    /// control.
    pub control_support: Option<std::collections::BTreeSet<&'static str>>,
    /// U26: rhythm generator state — committed truth plus optional staged
    /// draft. Nothing emits until explicit commit.
    pub rhythm: super::rhythm::RhythmState,
    /// U27: media collection truth as the host certified it. None means the
    /// host has not said — no warning is fabricated either way.
    pub media_truth: Option<MediaTruth>,
    /// U27: the beginner keyboard guide is visible until the musician
    /// dismisses it. Per-session, never persisted silently.
    pub beginner_guide: bool,
}

impl Editor {
    pub fn open(instance: &Instance) -> Self {
        Self {
            instance: instance.id,
            draft: instance.applied,
            baseline_revision: instance.revision,
            undo: Vec::new(),
            redo: Vec::new(),
            cursor: 0,
            entry: None,
            entry_edit: TextEdit::default(),
            feedback: None,
            device_truth: std::collections::HashMap::new(),
            lanes: std::collections::HashMap::new(),
            modulation: std::collections::HashMap::new(),
            modulation_connected: false,
            waveform: None,
            peak_truth: PeakTruth::Unverified,
            grains: None,
            clip: None,
            clip_bound_generation: None,
            region_draft: None,
            stale: false,
            descriptor_mismatch: false,
            pending_switch: None,
            family: instance.family,
            control_support: None,
            rhythm: super::rhythm::RhythmState::default(),
            media_truth: None,
            beginner_guide: true,
        }
    }

    /// Dirty when the draft differs from the last applied values in any
    /// saved parameter. Representation is plain f32, so comparison is exact.
    pub fn dirty(&self, instance: &Instance) -> bool {
        self.draft != instance.applied
    }
}

/// Typed UI input. Every variant is a pure intention; `reduce` decides what
/// it means. Host notifications (replacement, feedback, health) arrive
/// through the same funnel so the state machine stays the single writer of
/// editor truth.
#[derive(Clone, Debug)]
#[allow(dead_code)] // host-notification variants are constructed by the integrating host, not the fixture harness
pub enum Action {
    // Add-instrument flow.
    OpenAddFlow,
    CloseAddFlow,
    SelectCategory(usize),
    SelectInstrument(usize),
    ConfirmAdd,
    // Editor lifecycle.
    OpenEditor(InstanceId),
    CloseEditor,
    // Parameter gestures, index into PARAMS.
    Step {
        param: usize,
        delta: f32,
        fine: bool,
    },
    /// Drag-to-position fraction 0..=1 for one parameter.
    SetExact {
        param: usize,
        value: f32,
    },
    ResetParam(usize),
    /// U48–50: surgical draft repair — restore ONE draft slot to the
    /// applied truth, preserving unrelated edits. Reverting is not a
    /// device write (Apply only emits for slots where draft differs from
    /// applied, so a reverted slot never emits), which is exactly why it
    /// is not subject to the support gate: its purpose is repairing
    /// drafts carrying edits on controls the device no longer supports.
    /// Owner staleness, descriptor mismatch and inertness refuse exactly
    /// as for mutations — a draft whose owner is gone has nothing valid
    /// to repair.
    RevertDraftEdit(usize),
    MoveCursor(isize),
    // Numeric entry.
    BeginEntry {
        param: usize,
        seed: String,
    },
    /// U28: open exact entry on one insert parameter. Insert edits are
    /// live-processing adjustments — the commit emits per gesture like the
    /// steppers, never draft-gated.
    BeginInsertEntry {
        slot: u32,
        param: usize,
        seed: String,
    },
    CancelEntry,
    CommitEntry,
    // Commit discipline.
    Apply,
    Cancel,
    Undo,
    Redo,
    /// Musician explicitly reloads a stale draft from current host state.
    ReloadStale,
    /// Musician requests printing the instance's output to audio. The
    /// reducer enforces host-certified availability — unavailable print
    /// never emits.
    RequestPrint,
    /// Resolve an armed dirty-instance switch: keep parks the current draft
    /// for later return, discard drops it. No switch happens without this
    /// explicit choice.
    ResolveInstanceSwitch {
        keep: bool,
    },
    /// Host removed an instance record entirely.
    RemoveInstance(InstanceId),
    /// Inert-panel affordances: navigation/save-copy requests.
    RequestMidiNavigation,
    RequestStateCopy,
    /// Host catalog refresh: replaces the preset library wholesale.
    /// Favorites survive keyed by stable identity; the search text and
    /// favorites-only filter are musician state and never reset. List
    /// positions may shift arbitrarily — nothing binds to them.
    RefreshCatalog {
        presets: Vec<Preset>,
    },
    // Presets.
    SelectPreset(usize),
    ToggleFavorite(usize),
    ToggleFavoritesOnly,
    MoveListCursor(isize),
    /// Choose the highlighted visible preset — same protection semantics as
    /// clicking it.
    ChooseHighlighted,
    ConfirmSwitch,
    DeclineSwitch,
    // Host notifications.
    HostReplaced {
        instance: InstanceId,
        revision: u64,
        applied: [f32; 7],
    },
    SetHealth {
        instance: InstanceId,
        health: Health,
    },
    SupplyFeedback {
        instance: InstanceId,
        feedback: Feedback,
    },
    SupplyLane {
        instance: InstanceId,
        key: &'static str,
        lane: Lane,
    },
    SupplyModulation {
        instance: InstanceId,
        key: &'static str,
        value: f32,
        stamp: u64,
    },
    ModulationConnected {
        instance: InstanceId,
        connected: bool,
    },
    /// Host reports the descriptor-set identity now in force for an
    /// instance. Mismatch refuses mutation; match clears it.
    SupplyDescriptorIdentity {
        instance: InstanceId,
        identity: u64,
    },
    SupplyWaveform {
        instance: InstanceId,
        sample_count: u64,
        peaks: Vec<(f32, f32)>,
    },
    /// Move one region edge by signed samples.
    NudgeRegion {
        edge_start: bool,
        delta: i64,
    },
    /// Set the region exactly, in samples.
    SetRegion {
        start: u64,
        end: u64,
    },
    /// U23: host certifies (or decertifies) the supplied peaks.
    SupplyPeakTruth {
        instance: InstanceId,
        truth: PeakTruth,
    },
    /// U24: host certifies exactly which descriptor keys the connected
    /// device supports. Keys outside the device's descriptor are refused
    /// wholesale; keys absent from the set render explicit unsupported
    /// indications and refuse mutation typed.
    SupplyControlSupport {
        instance: InstanceId,
        supported: Vec<String>,
    },
    /// U25: host supplies the instance's insert chain wholesale — order,
    /// effect types, bypass truth, values, automation discovery. Unknown
    /// effect types, wrong value counts or out-of-range values refuse the
    /// whole chain: partial truth would mislabel it.
    SupplyInsertChain {
        instance: InstanceId,
        chain: super::insert::InsertChain,
    },
    /// U25: musician adjusts one insert parameter. Live-processing edit:
    /// emits per gesture with local truth update.
    SetInsertParam {
        slot: u32,
        param: usize,
        value: f32,
    },
    /// U25: musician steps one insert parameter by its descriptor step.
    StepInsertParam {
        slot: u32,
        param: usize,
        delta: f32,
        fine: bool,
    },
    /// U25: musician resets one insert parameter to its descriptor default.
    ResetInsertParam { slot: u32, param: usize },
    /// U25: musician toggles one insert's bypass.
    ToggleInsertBypass { slot: u32 },
    /// U26: adjust the Euclidean steps count by a signed delta, staged.
    StepsEuclidean { delta: i32 },
    /// U26: adjust the Euclidean pulses count by a signed delta, staged.
    PulsesEuclidean { delta: i32 },
    /// U26: rotate the Euclidean pattern by a signed delta, staged.
    RotateEuclidean { delta: i32 },
    /// U26: toggle one step's musician-authored override, staged. Cycling:
    /// none → forced on → forced off → none.
    ToggleRhythmStep { index: usize },
    /// U26: set the arp rate division, staged.
    SetArpRate(super::rhythm::ArpRate),
    /// U26: set the arp direction, staged.
    SetArpDirection(super::rhythm::ArpDirection),
    /// U26: adjust the arp octave span by a signed delta, staged.
    OctavesArp { delta: i32 },
    /// U26: commit the staged rhythm draft — emits exactly once.
    CommitRhythm,
    /// U26: discard the staged rhythm draft; baseline restored exactly.
    CancelRhythm,
    /// U39: host certifies per-control device truth wholesale — range and
    /// default for each key. Unknown keys, inverted ranges, non-finite or
    /// out-of-range defaults refuse the whole supply: partial device truth
    /// would mislabel the device.
    SupplyDeviceTruth {
        instance: InstanceId,
        truth: Vec<(&'static str, DeviceControlTruth)>,
    },
    /// U27: host certifies the media collection truth of the bound clip.
    SupplyMediaTruth {
        instance: InstanceId,
        truth: MediaTruth,
    },
    /// U27: the musician dismisses the beginner keyboard guide.
    DismissBeginnerGuide,
    /// U23: host states the clip the editor is bound to, or None for a
    /// standalone sample. Generation mismatch against the bound truth
    /// blocks region mutation until re-supply.
    SupplyClipIdentity {
        instance: InstanceId,
        clip: Option<ClipIdentity>,
    },
    /// U23: host reports true grain positions. Refused wholesale if any
    /// position lies outside the supplied content.
    SupplyGrainPositions {
        instance: InstanceId,
        positions: Vec<(u64, u64)>,
        computed_for: (u64, u64),
        stamp: u64,
    },
    /// U23: commit the staged clip-bound region draft — the one emission
    /// point for real clip content.
    ApplyRegion,
    /// U23: discard the staged region draft, restoring the supplied
    /// baseline exactly. Never emits.
    CancelRegion,
    /// Scroll the visible window by a signed fraction of its width.
    ScrollView(f32),
    /// Zoom the visible window by a factor around its center (< 1 zooms in).
    ZoomView(f32),
    // U22 unified browser.
    OpenBrowser,
    CloseBrowser,
    /// Host supplies the whole unified catalog wholesale. Positions are
    /// void across refresh: selection and any armed dirty confirmation
    /// clear explicitly rather than drifting onto different records.
    SupplyBrowserCatalog {
        entries: Vec<BrowserEntry>,
    },
    BrowserFamilyFilter {
        family: Option<DeviceFamily>,
    },
    BrowserToggleFavoritesOnly,
    /// Select a real entry index; invalid indexes are ignored exactly.
    BrowserSelectEntry(usize),
    BrowserMoveCursor(isize),
    /// Keyboard: select the highlighted visible entry.
    BrowserChooseHighlighted,
    /// Explicit target choices — never an implicit default path.
    BrowserTargetCreate,
    BrowserTargetReplace(InstanceId),
    /// Toggle favorite for a real entry index: emits the intent only.
    /// Displayed truth changes when the host re-supplies the catalog.
    BrowserToggleFavorite(usize),
    /// Commit the current selection + target.
    BrowserConfirmSelection,
    /// Dirty gate resolution: confirm discards unsaved edits and the
    /// replacement emits; cancel disarms without any emission.
    BrowserConfirmDirty,
    BrowserCancelDirty,
    // Replacement preview.
    BeginReplace {
        instance: InstanceId,
        candidate_key: &'static str,
        candidate_name: &'static str,
    },
    SupplyPreservation {
        instance: InstanceId,
        preservation: Preservation,
    },
    ConfirmReplace,
    CancelReplace,
}

/// Typed intent emitted outward, keyed by instance + stable parameter key.
/// The host adapter consumes these; the panel never touches audio state.
#[derive(Clone, Debug, PartialEq)]
pub enum Intent {
    /// One saved parameter commit, part of an applied patch.
    SetParam {
        instance: InstanceId,
        key: &'static str,
        value: f32,
    },
    /// The musician confirmed adding an instrument of this type.
    AddInstrument { type_id: &'static str },
    /// The musician confirmed replacing an instance's instrument. Clip
    /// identity and MIDI content are contractually preserved — that is part
    /// of the intent, not a host option: a host that cannot preserve them
    /// must refuse rather than silently drop musician content.
    ReplaceInstance {
        instance: InstanceId,
        instrument_key: &'static str,
        preserve_clip_identity: bool,
        preserve_midi: bool,
    },
    /// The musician moved the region; sample-exact, data-only.
    SetRegion {
        instance: InstanceId,
        start: u64,
        end: u64,
    },
    /// U25: one insert parameter adjustment, keyed by chain slot + stable
    /// parameter key. Insert edits are live-processing adjustments: they
    /// emit per gesture, never draft-gated.
    SetInsertParam {
        instance: InstanceId,
        slot: u32,
        key: &'static str,
        value: f32,
    },
    /// U25: the musician toggled one insert's bypass. Carries the target
    /// state explicitly so the host never has to infer.
    SetInsertBypass {
        instance: InstanceId,
        slot: u32,
        bypassed: bool,
    },
    /// U26: the musician committed the rhythm generator — exactly once per
    /// explicit commit, carrying the full effective configuration so the
    /// host never reconstructs anything.
    CommitRhythm {
        instance: InstanceId,
        euclidean: super::rhythm::EuclideanConfig,
        arp: super::rhythm::ArpConfig,
        overrides: Vec<Option<bool>>,
    },
    /// From an unavailable device: navigate to its MIDI content, which
    /// stays editable regardless of device state. Navigation only — the
    /// intent executes nothing itself.
    OpenMidiEditor { instance: InstanceId },
    /// The musician confirmed printing this instance's output to audio.
    /// Only emitted when the host certified print as available.
    PrintRequested { instance: InstanceId },
    /// Save a byte-exact copy of the unavailable device's preserved state.
    /// A copy, never a mutation of the original.
    SaveStateCopy { instance: InstanceId },
    /// U22: create a new instrument instance from a unified-browser record.
    /// MIDI ownership is contractual and always
    /// [`MidiOwnership::FreshLane`] here: a fresh empty lane, no existing
    /// notes affected. The host owns instantiation; this intent never
    /// claims it happened.
    CreateInstrument {
        entry_key: String,
        family: DeviceFamily,
        midi: MidiOwnership,
    },
    /// U22: replace an existing instance's instrument from a
    /// unified-browser record. MIDI ownership is contractual and always
    /// [`MidiOwnership::RetainedByTarget`] here: the lane keeps its notes.
    /// A host that cannot retain them must refuse rather than silently drop
    /// musician content. Emitted only after any dirty confirmation.
    ReplaceInstrument {
        instance: InstanceId,
        entry_key: String,
        family: DeviceFamily,
        midi: MidiOwnership,
    },
    /// U22: the musician asked to change a catalog record's favorite
    /// marking. Displayed truth is host-supplied; nothing local changes
    /// until the host re-supplies the catalog.
    SetBrowserFavorite {
        entry_key: String,
        favorite: bool,
    },
}

/// Exact refusal reasons — never silent drops.
#[derive(Clone, Debug, PartialEq)]
pub enum Refusal {
    /// The draft predates a host replacement. Reload or close explicitly.
    StaleDraft,
    /// Exact entry parsed but violates the descriptor range.
    OutOfRange {
        key: &'static str,
        value: f32,
        min: f32,
        max: f32,
    },
    /// Exact entry text did not parse as a physical value.
    BadEntry { param: &'static str },
    /// The instance is missing or incompatible: everything stays inert.
    Inert,
    /// Nothing to undo/redo.
    EmptyHistory,
    /// No editor session is open for this action.
    NoEditor,
    /// Region or view request is outside the supplied sample data.
    BadRegion,
    /// The descriptor set in force differs from the draft's: mutation would
    /// reinterpret saved values against the wrong domain.
    DescriptorMismatch,
    /// U23: the bound clip changed outside this editor; region truth may
    /// no longer describe the content. Mutation refuses until the host
    /// re-supplies.
    StaleClip,
    /// U24: the connected device does not support this control. The
    /// indication is explicit — the control is never a fake write.
    UnsupportedControl { key: &'static str },
    /// U24: control-support supply carrying keys outside the device's
    /// descriptor — contract skew, refused wholesale so partial truth can
    /// never silently mislabel controls.
    BadSupportKeys,
    /// U25: insert chain supply failed wholesale validation — unknown
    /// effect, wrong value count, out-of-range value or duplicate slot.
    BadInsertChain,
    /// U25: the insert chain slot does not exist in the supplied chain.
    NoInsert,
}

impl Refusal {
    pub fn describe(&self) -> String {
        match self {
            Refusal::StaleDraft => {
                "The instrument changed outside this editor. Reload the draft or close it."
                    .to_owned()
            }
            Refusal::OutOfRange {
                key,
                value,
                min,
                max,
            } => format!("{key} {value} is outside {min}..={max}"),
            Refusal::BadEntry { param } => format!("Not a number for {param}"),
            Refusal::Inert => {
                "This instrument is unavailable; its saved state is preserved.".to_owned()
            }
            Refusal::EmptyHistory => "Nothing to undo.".to_owned(),
            Refusal::NoEditor => "No editor session.".to_owned(),
            Refusal::BadRegion => "Outside the supplied sample data.".to_owned(),
            Refusal::DescriptorMismatch => {
                "The instrument's control layout changed; reload the editor to continue."
                    .to_owned()
            }
            Refusal::StaleClip => {
                "The clip changed outside this editor; region editing is blocked until it is refreshed."
                    .to_owned()
            }
            Refusal::UnsupportedControl { key } => {
                format!("{key} is not supported by this device")
            }
            Refusal::BadSupportKeys => {
                "Control support names keys outside the device contract.".to_owned()
            }
            Refusal::BadInsertChain => {
                "The insert chain is outside the device contract.".to_owned()
            }
            Refusal::NoInsert => "No such insert in the chain.".to_owned(),
        }
    }
}

/// The add-instrument discovery catalog. Forge is the shipped instrument;
/// Manifold entries are development fixtures and labelled as such.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Forge,
    Manifold,
}

pub const CATEGORIES: [Category; 2] = [Category::Forge, Category::Manifold];

impl Category {
    pub fn name(self) -> &'static str {
        match self {
            Category::Forge => "Forge",
            Category::Manifold => "Manifold",
        }
    }
    /// Instruments discoverable under this category: (type id, display name,
    /// development-fixture flag).
    pub fn instruments(self) -> Vec<(&'static str, &'static str, bool)> {
        match self {
            Category::Forge => vec![("rizzdaw/forge", "Forge", false)],
            Category::Manifold => vec![(
                descriptor::TYPE_ID,
                "Plucked String",
                true,
            )],
        }
    }
}

/// Add-flow transient.
#[derive(Clone, Debug, Default)]
pub struct AddFlow {
    pub open: bool,
    pub category: usize,
    pub instrument: usize,
}

// === U22 unified Forge/Strings/Granular browser ==========================
//
// The unified browser is host-neutral catalog state: the host supplies
// every entry (factory and user records alike), the musician owns search
// text and filters, and committing a selection emits exactly one typed
// intent declaring what happens to MIDI content. Nothing here instantiates,
// replaces or saves anything by itself.

/// The three device families the unified browser spans. The host decides
/// which entries exist under each; the browser never hardcodes catalog
/// content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceFamily {
    Forge,
    Strings,
    Granular,
}

impl DeviceFamily {
    pub const ALL: [DeviceFamily; 3] = [
        DeviceFamily::Forge,
        DeviceFamily::Strings,
        DeviceFamily::Granular,
    ];
    pub fn name(self) -> &'static str {
        match self {
            DeviceFamily::Forge => "Forge",
            DeviceFamily::Strings => "Strings",
            DeviceFamily::Granular => "Granular",
        }
    }
}

/// Whether a catalog record ships with the product or was saved by the
/// musician. User records are identity-stable host records — the browser
/// displays their origin but never mutates it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryOrigin {
    Factory,
    User,
}

impl EntryOrigin {
    pub fn name(self) -> &'static str {
        match self {
            EntryOrigin::Factory => "Factory",
            EntryOrigin::User => "User",
        }
    }
}

/// One host-supplied catalog record. `key` is the stable identity the host
/// instantiates or recalls; it must be unique within a supplied catalog.
/// `favorite` is a mirror of host truth: toggling emits an intent and the
/// display changes only when the host re-supplies the catalog.
#[derive(Clone, Debug, PartialEq)]
pub struct BrowserEntry {
    pub key: String,
    pub name: String,
    pub family: DeviceFamily,
    pub origin: EntryOrigin,
    pub favorite: bool,
}

/// What happens to MIDI content when a browser action lands. This is a
/// contractual declaration the host must honor or refuse — never a silent
/// default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MidiOwnership {
    /// Creating a new instrument starts a fresh, empty lane. No existing
    /// notes anywhere are moved, copied or deleted.
    FreshLane,
    /// Replacing an instrument keeps the target lane's recorded notes with
    /// the lane: the replacement inherits whatever MIDI exists there.
    RetainedByTarget,
}

impl MidiOwnership {
    pub fn describe(self) -> &'static str {
        match self {
            MidiOwnership::FreshLane => {
                "starts a fresh empty lane; no existing notes are affected"
            }
            MidiOwnership::RetainedByTarget => {
                "the lane keeps its recorded notes; the replacement inherits them"
            }
        }
    }
}

/// The explicit, mutually exclusive action target. There is no implicit
/// default path: the musician sees and chooses create versus replace.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BrowserTarget {
    #[default]
    CreateNew,
    Replace(InstanceId),
}

/// Unified browser transient. Positions (cursor, selected) are void across
/// catalog refresh — the reducer clears them explicitly rather than letting
/// them drift onto different records.
#[derive(Clone, Debug, Default)]
pub struct Browser {
    pub open: bool,
    pub entries: Vec<BrowserEntry>,
    pub search: TextEdit,
    /// None means all families.
    pub family: Option<DeviceFamily>,
    pub favorites_only: bool,
    /// Keyboard cursor over the *visible* entry list.
    pub cursor: usize,
    /// Real index into `entries` of the chosen record.
    pub selected: Option<usize>,
    pub target: BrowserTarget,
    /// Dirty confirmation armed: replacing the target would discard unsaved
    /// draft edits. Set only by the reducer when a confirm hits a dirty
    /// target; cleared by explicit musician choice.
    pub dirty_armed: bool,
}

impl Browser {
    /// Visible entries after family/favorites/search filtering, as
    /// (real index, entry) pairs in stable supplied order. Search is a
    /// case-insensitive Unicode substring match on the entry name.
    pub fn visible(&self) -> Vec<(usize, &BrowserEntry)> {
        let query = self.search.text.to_lowercase();
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, e)| self.family.is_none_or(|f| e.family == f))
            .filter(|(_, e)| !self.favorites_only || e.favorite)
            .filter(|(_, e)| query.is_empty() || e.name.to_lowercase().contains(&query))
            .collect()
    }
}

/// Whether unsaved draft edits exist for an instance: the open session or
/// any parked session for it. Browser dirty confirmation keys off exactly
/// this truth.
pub fn instance_has_unsaved_edits(state: &State, id: InstanceId) -> bool {
    let instance = state.instances.iter().find(|i| i.id == id);
    let Some(instance) = instance else {
        return false;
    };
    if state
        .editor
        .as_ref()
        .is_some_and(|e| e.instance == id && e.dirty(instance))
    {
        return true;
    }
    state
        .parked
        .get(&id)
        .is_some_and(|e| e.dirty(instance))
}

/// Module root state. Host-owned instance records plus at most one editor
/// session, the add-instrument flow and the development preset list.
#[derive(Clone, Debug)]
pub struct State {
    pub instances: Vec<Instance>,
    pub editor: Option<Editor>,
    pub add_flow: AddFlow,
    pub presets: Vec<Preset>,
    /// Unified preset search text (case-insensitive Unicode substring).
    pub preset_search: TextEdit,
    /// When true the list shows favorites only; composes with search.
    pub favorites_only: bool,
    /// Favorites keyed by stable preset identity. This set is the favorite
    /// truth — it survives catalog refresh exactly, independent of order.
    pub favorite_keys: std::collections::HashSet<String>,
    /// Keyboard cursor over the *visible* (filtered) preset list.
    pub list_cursor: usize,
    /// Replacement preview draft, at most one at a time.
    pub replacement: Option<Replacement>,
    /// Parked per-instance editor sessions, keyed by instance and bounded:
    /// at most [`PARKED_LIMIT`]; the least recently parked is evicted with
    /// a notice rather than growing without bound.
    pub parked: std::collections::HashMap<InstanceId, Editor>,
    /// Instance switch armed while the current draft is dirty: the musician
    /// must explicitly keep or discard before the switch happens.
    pub pending_instance_switch: Option<InstanceId>,
    /// Last refusal, surfaced in the panel instead of dropped.
    pub notice: Option<String>,
    /// U22 unified browser transient.
    pub browser: Browser,
    /// U25: host-supplied insert chains per instance. Absent means the host
    /// has not supplied — the section renders an honest empty state, never
    /// fabricated inserts.
    pub insert_chains: std::collections::HashMap<InstanceId, super::insert::InsertChain>,
}

impl State {
    /// Development fixture: one Plucked String instance at contract defaults
    /// plus a small preset list derived from the same descriptor — no
    /// fabricated sound claims anywhere.
    pub fn fixture() -> Self {
        let base = descriptor::parse_core_state(descriptor::CORE_FIXTURE).unwrap();
        let with = |key: &str, value: f32| {
            let mut values = base;
            values[descriptor::position(key).unwrap()] = value;
            values
        };
        Self {
            instances: vec![Instance::fixture(InstanceId(1), "Plucked String 1")],
            editor: None,
            add_flow: AddFlow::default(),
            presets: vec![
                Preset {
                    key: "factory-default".to_owned(),
                    name: "Factory default".to_owned(),
                    values: base,
                    favorite: true,
                },
                Preset {
                    key: "long-ring".to_owned(),
                    name: "Long ring".to_owned(),
                    values: with("decay", 12.0),
                    favorite: false,
                },
                Preset {
                    key: "dull-snap".to_owned(),
                    name: "Dull snap".to_owned(),
                    values: {
                        let mut v = with("brightness", 0.18);
                        v[descriptor::position("decay").unwrap()] = 0.4;
                        v
                    },
                    favorite: false,
                },
                Preset {
                    key: "bowed-edge".to_owned(),
                    name: "Bowed edge".to_owned(),
                    values: with("bowPressure", 0.65),
                    favorite: false,
                },
            ],
            preset_search: TextEdit::default(),
            favorites_only: false,
            favorite_keys: {
                let mut keys = std::collections::HashSet::new();
                keys.insert("factory-default".to_owned());
                keys
            },
            list_cursor: 0,
            replacement: None,
            parked: std::collections::HashMap::new(),
            pending_instance_switch: None,
            notice: None,
            browser: Browser::default(),
            insert_chains: std::collections::HashMap::new(),
        }
    }

    /// The visible preset list after search + favorites filtering, as
    /// (real index, preset) pairs in stable contract order. Search is a
    /// case-insensitive Unicode substring match on the preset name.
    pub fn visible_presets(&self) -> Vec<(usize, &Preset)> {
        let query = preset_search_text(&self.preset_search).to_lowercase();
        self.presets
            .iter()
            .enumerate()
            .filter(|(_, p)| !self.favorites_only || p.favorite)
            .filter(|(_, p)| {
                query.is_empty() || p.name.to_lowercase().contains(&query)
            })
            .collect()
    }

    pub fn instance(&self, id: InstanceId) -> Option<&Instance> {
        self.instances.iter().find(|i| i.id == id)
    }
    fn instance_mut(&mut self, id: InstanceId) -> Option<&mut Instance> {
        self.instances.iter_mut().find(|i| i.id == id)
    }
}

/// TextEdit content helper kept in one place so filter and tests read the
/// same source of truth.
pub fn preset_search_text(edit: &TextEdit) -> &str {
    edit.text.as_str()
}

/// U23: whether the bound clip has moved past the truth this editor holds.
/// Only meaningful while a clip is bound at all.
pub fn clip_stale(editor: &Editor) -> bool {
    match (editor.clip.as_ref(), editor.clip_bound_generation) {
        (Some(clip), bound) => bound != Some(clip.generation),
        (None, _) => false,
    }
}

/// U23: the effective region a mutation acts on — the staged draft when one
/// exists, the applied truth otherwise.
pub fn editor_region_effective(applied: (u64, u64), draft: Option<(u64, u64)>) -> (u64, u64) {
    draft.unwrap_or(applied)
}

fn param_at(index: usize) -> Option<&'static Param> {
    PARAMS.get(index)
}

/// U24: the saved primary control surface for one device family. Strings is
/// the pinned plucked-string contract; Granular is the interface proposal
/// shared as the type contract before host integration. Forge is not a
/// Manifold device — it surfaces through its own UI lane, so this module
/// honestly offers no saved-controls table for it.
pub fn params_for(family: DeviceFamily) -> &'static [Param] {
    match family {
        DeviceFamily::Strings => &descriptor::PARAMS,
        DeviceFamily::Granular => &descriptor::GRANULAR_PARAMS,
        DeviceFamily::Forge => &[],
    }
}

/// U24: whether one control key is supported under the editor's current
/// support truth. Unsupplied truth means the full descriptor is supported.
/// U39: the effective range for one control — device-certified truth where
/// the host supplied it, the interface descriptor otherwise. Device truth
/// is authoritative for the connected device; the descriptor is the
/// documented fallback when certification is absent.
pub fn effective_range(editor: &Editor, p: &super::descriptor::Param) -> (f32, f32) {
    match editor.device_truth.get(p.key) {
        Some(t) => (t.min, t.max),
        None => (p.min, p.max),
    }
}

/// U39: the effective reset default — device-certified where supplied.
pub fn effective_default(editor: &Editor, p: &super::descriptor::Param) -> f32 {
    match editor.device_truth.get(p.key) {
        Some(t) => t.default,
        None => p.default,
    }
}

pub fn control_supported(editor: &Editor, key: &str) -> bool {
    match editor.control_support.as_ref() {
        Some(set) => set.contains(key),
        None => true,
    }
}

/// The single writer of editor truth. Returns emitted intents on success or
/// one exact refusal. Intents are only emitted for committed truth (Apply,
/// preset loads after protection, add confirmations); draft gestures never
/// emit because nothing audible or persistent has happened yet.
pub fn reduce(state: &mut State, action: Action) -> Result<Vec<Intent>, Refusal> {
    state.notice = None;
    match reduce_inner(state, action) {
        Ok(intents) => Ok(intents),
        Err(refusal) => {
            state.notice = Some(refusal.describe());
            Err(refusal)
        }
    }
}

fn reduce_inner(state: &mut State, action: Action) -> Result<Vec<Intent>, Refusal> {
    use Action::*;
    match action {
        OpenAddFlow => {
            state.add_flow.open = true;
            state.add_flow.category = 0;
            state.add_flow.instrument = 0;
            Ok(vec![])
        }
        CloseAddFlow => {
            state.add_flow.open = false;
            Ok(vec![])
        }
        SelectCategory(index) => {
            if index < CATEGORIES.len() {
                state.add_flow.category = index;
                state.add_flow.instrument = 0;
            }
            Ok(vec![])
        }
        SelectInstrument(index) => {
            let count = CATEGORIES[state.add_flow.category].instruments().len();
            if index < count {
                state.add_flow.instrument = index;
            }
            Ok(vec![])
        }
        ConfirmAdd => {
            if !state.add_flow.open {
                return Ok(vec![]);
            }
            let (type_id, _, _) =
                CATEGORIES[state.add_flow.category].instruments()[state.add_flow.instrument];
            state.add_flow.open = false;
            Ok(vec![Intent::AddInstrument { type_id }])
        }

        OpenEditor(id) => {
            if state.editor.as_ref().is_some_and(|e| e.instance == id) {
                return Ok(vec![]);
            }
            if !state.instances.iter().any(|i| i.id == id) {
                return Err(Refusal::NoEditor);
            }
            // Dirty draft: never silently dropped or carried — arm the
            // explicit keep/discard choice and stay put.
            if let Some(editor) = state.editor.as_ref() {
                let current_instance = state
                    .instances
                    .iter()
                    .find(|i| i.id == editor.instance);
                if current_instance.is_some_and(|ci| editor.dirty(ci)) {
                    state.pending_instance_switch = Some(id);
                    return Ok(vec![]);
                }
            }
            open_instance_session(state, id);
            Ok(vec![])
        }
        ResolveInstanceSwitch { keep } => {
            let target = state.pending_instance_switch.take().ok_or(Refusal::NoEditor)?;
            if !state.instances.iter().any(|i| i.id == target) {
                return Err(Refusal::NoEditor);
            }
            if keep {
                park_current(state);
            } else {
                state.editor = None;
            }
            open_instance_session(state, target);
            Ok(vec![])
        }
        RefreshCatalog { presets } => {
            // Deterministic handover: favorites re-derive from the
            // identity-keyed set; presets whose keys are gone simply lose
            // their mirror. Vanished favorites stay in the set harmlessly —
            // if the key returns in a later refresh it is a favorite again.
            let mut presets = presets;
            for preset in presets.iter_mut() {
                preset.favorite = state.favorite_keys.contains(&preset.key);
            }
            state.presets = presets;
            let visible = state.visible_presets().len();
            if visible == 0 {
                state.list_cursor = 0;
            } else {
                state.list_cursor = state.list_cursor.min(visible - 1);
            }
            // An armed switch points at a position; positions are void
            // across refresh — disarm it explicitly rather than
            // misdirecting the confirmation onto a different preset.
            if let Some(editor) = state.editor.as_mut()
                && editor.pending_switch.is_some()
            {
                editor.pending_switch = None;
                state.notice = Some(
                    "The preset library changed; the armed preset switch was cancelled.".to_owned(),
                );
            }
            Ok(vec![])
        }
        RequestMidiNavigation => {
            let editor = state.editor.as_ref().ok_or(Refusal::NoEditor)?;
            if !state.instances.iter().any(|i| i.id == editor.instance) {
                return Err(Refusal::NoEditor);
            }
            Ok(vec![Intent::OpenMidiEditor {
                instance: editor.instance,
            }])
        }
        RequestPrint => {
            let editor = state.editor.as_ref().ok_or(Refusal::NoEditor)?;
            let instance = state
                .instances
                .iter()
                .find(|i| i.id == editor.instance)
                .ok_or(Refusal::NoEditor)?;
            // U20: unavailable print never emits — the honest refusal is
            // the entire contract. The reason stays on the model for the
            // control's accessibility disclosure.
            if !instance.print_availability.available() {
                return Ok(vec![]);
            }
            Ok(vec![Intent::PrintRequested {
                instance: editor.instance,
            }])
        }
        RequestStateCopy => {
            let editor = state.editor.as_ref().ok_or(Refusal::NoEditor)?;
            if !state.instances.iter().any(|i| i.id == editor.instance) {
                return Err(Refusal::NoEditor);
            }
            Ok(vec![Intent::SaveStateCopy {
                instance: editor.instance,
            }])
        }
        RemoveInstance(id) => {
            state.instances.retain(|i| i.id != id);
            // A parked draft for a vanished record is meaningless: drop it
            // explicitly. An open session closes; nothing applies further.
            state.parked.remove(&id);
            if state.editor.as_ref().is_some_and(|e| e.instance == id) {
                state.editor = None;
                state.notice = Some("The edited instrument was removed.".to_owned());
            }
            if state.pending_instance_switch == Some(id) {
                state.pending_instance_switch = None;
            }
            if state.replacement.as_ref().is_some_and(|r| r.instance == id) {
                state.replacement = None;
            }
            Ok(vec![])
        }
        CloseEditor => {
            state.editor = None;
            Ok(vec![])
        }

        Step { param, delta, fine } => {
            mutate_draft(state, |editor, draft| {
                let params = params_for(editor.family);
                let p = params.get(param).ok_or(Refusal::NoEditor)?;
                if !control_supported(editor, p.key) {
                    return Err(Refusal::UnsupportedControl { key: p.key });
                }
                let step = if fine { p.step / 10.0 } else { p.step };
                let (min, max) = effective_range(editor, p);
                draft[param] = (draft[param] + step * delta).clamp(min, max);
                Ok(())
            })?;
            Ok(vec![])
        }
        SetExact { param, value } => {
            mutate_draft(state, |editor, draft| {
                let params = params_for(editor.family);
                let p = params.get(param).ok_or(Refusal::NoEditor)?;
                if !control_supported(editor, p.key) {
                    return Err(Refusal::UnsupportedControl { key: p.key });
                }
                let (min, max) = effective_range(editor, p);
                if !value.is_finite() || value < min || value > max {
                    return Err(Refusal::OutOfRange {
                        key: p.key,
                        value,
                        min,
                        max,
                    });
                }
                draft[param] = value;
                Ok(())
            })?;
            Ok(vec![])
        }
        ResetParam(param) => {
            mutate_draft(state, |editor, draft| {
                let params = params_for(editor.family);
                let p = params.get(param).ok_or(Refusal::NoEditor)?;
                if !control_supported(editor, p.key) {
                    return Err(Refusal::UnsupportedControl { key: p.key });
                }
                draft[param] = effective_default(editor, p);
                Ok(())
            })?;
            Ok(vec![])
        }
        RevertDraftEdit(param) => {
            let State {
                editor, instances, ..
            } = state;
            let editor = editor.as_mut().ok_or(Refusal::NoEditor)?;
            if editor.stale {
                return Err(Refusal::StaleDraft);
            }
            if editor.descriptor_mismatch {
                return Err(Refusal::DescriptorMismatch);
            }
            let instance = instances
                .iter()
                .find(|i| i.id == editor.instance)
                .ok_or(Refusal::NoEditor)?;
            if !instance.health.ready() {
                return Err(Refusal::Inert);
            }
            if param >= params_for(editor.family).len() {
                return Err(Refusal::NoEditor);
            }
            // The revert itself writes nothing and emits nothing: it only
            // realigns one draft slot with the applied truth, so a later
            // Apply never produces an intent for it.
            editor.draft[param] = instance.applied[param];
            // An entry session open on the reverted slot would re-commit
            // the stale value underneath the repair — cancel it.
            if editor.entry.is_some()
                && matches!(editor.entry.as_ref().map(|e| &e.target), Some(EntryTarget::Primary))
                && editor.cursor == param
            {
                editor.entry = None;
            }
            Ok(vec![])
        }
        MoveCursor(delta) => {
            let editor = state.editor.as_mut().ok_or(Refusal::NoEditor)?;
            let params = params_for(editor.family);
            let len = params.len() as isize;
            if len == 0 {
                return Ok(vec![]);
            }
            // U24: the roving stop never lands on an unsupported control —
            // a stop the musician cannot use is a trap, not a destination.
            // Steps keep wrapping in the requested direction; when nothing
            // is supported the cursor simply stays where it was.
            let mut next = editor.cursor as isize;
            for _ in 0..len {
                next = (next + delta.signum()).rem_euclid(len);
                let key = params[next as usize].key;
                if control_supported(editor, key) {
                    break;
                }
            }
            if control_supported(editor, params[next as usize].key) {
                editor.cursor = next as usize;
            }
            Ok(vec![])
        }

        BeginEntry { param, seed } => {
            let editor = state.editor.as_mut().ok_or(Refusal::NoEditor)?;
            let params = params_for(editor.family);
            if let Some(p) = params.get(param) {
                if !control_supported(editor, p.key) {
                    return Err(Refusal::UnsupportedControl { key: p.key });
                }
                editor.cursor = param;
                editor.entry_edit = TextEdit::default();
                editor.entry_edit.replace_text(&seed);
                editor.entry = Some(Entry {
                    error: None,
                    target: EntryTarget::Primary,
                });
            }
            Ok(vec![])
        }
        BeginInsertEntry { slot, param, seed } => {
            let editor = state.editor.as_mut().ok_or(Refusal::NoEditor)?;
            let chain = state
                .insert_chains
                .get(&editor.instance)
                .ok_or(Refusal::NoInsert)?;
            let insert = chain
                .inserts
                .iter()
                .find(|i| i.slot == slot)
                .ok_or(Refusal::NoInsert)?;
            let desc = super::insert::effect(&insert.type_key).ok_or(Refusal::BadInsertChain)?;
            if desc.params.get(param).is_none() {
                return Err(Refusal::NoInsert);
            }
            editor.entry_edit = TextEdit::default();
            editor.entry_edit.replace_text(&seed);
            editor.entry = Some(Entry {
                error: None,
                target: EntryTarget::Insert { slot, param },
            });
            Ok(vec![])
        }
        CancelEntry => {
            if let Some(editor) = state.editor.as_mut() {
                editor.entry = None;
            }
            Ok(vec![])
        }
        CommitEntry => {
            let State {
                editor, instances, ..
            } = state;
            let editor = editor.as_mut().ok_or(Refusal::NoEditor)?;
            if editor.stale {
                return Err(Refusal::StaleDraft);
            }
            let instance = instances
                .iter()
                .find(|i| i.id == editor.instance)
                .ok_or(Refusal::NoEditor)?;
            if !instance.health.ready() {
                return Err(Refusal::Inert);
            }
            let (target, text) = match editor.entry.as_ref() {
                Some(entry) => (entry.target.clone(), editor.entry_edit.text.clone()),
                None => return Ok(vec![]),
            };
            // U34: click-to-edit opens an empty entry; pressing Enter
            // without typing is the musician saying "never mind", not an
            // invalid value. Empty text cancels silently — the current
            // value is preserved exactly and nothing emits — instead of
            // showing a refusal for text the musician never typed.
            if text.trim().is_empty() {
                editor.entry = None;
                return Ok(vec![]);
            }
            if let EntryTarget::Insert { slot, param } = target {
                // U28: insert entry commit — live-processing adjustment,
                // exact same validation truth as the steppers. The entry
                // stays open with the exact refusal visible on invalid or
                // out-of-range text; Escape or a valid commit closes it.
                let chain = state
                    .insert_chains
                    .get_mut(&editor.instance)
                    .ok_or(Refusal::NoInsert)?;
                let insert = chain
                    .inserts
                    .iter_mut()
                    .find(|i| i.slot == slot)
                    .ok_or(Refusal::NoInsert)?;
                let desc = super::insert::effect(&insert.type_key).ok_or(Refusal::BadInsertChain)?;
                let p = desc.params.get(param).ok_or(Refusal::NoInsert)?;
                let key = p.key;
                let min = p.min;
                let max = p.max;
                return match super::insert::parse_entry(p, &text) {
                    Ok(value) if p.in_range(value) => {
                        insert.values[param] = value;
                        editor.entry = None;
                        Ok(vec![Intent::SetInsertParam {
                            instance: editor.instance,
                            slot,
                            key,
                            value,
                        }])
                    }
                    Ok(value) => {
                        let refusal = Refusal::OutOfRange {
                            key,
                            value,
                            min,
                            max,
                        };
                        if let Some(entry) = editor.entry.as_mut() {
                            entry.error = Some(refusal.describe());
                        }
                        Err(refusal)
                    }
                    Err(_) => {
                        let refusal = Refusal::BadEntry { param: key };
                        if let Some(entry) = editor.entry.as_mut() {
                            entry.error = Some(refusal.describe());
                        }
                        Err(refusal)
                    }
                };
            }
            let index = editor.cursor;
            let params = params_for(editor.family);
            let p = params.get(index).ok_or(Refusal::NoEditor)?;
            if !control_supported(editor, p.key) {
                return Err(Refusal::UnsupportedControl { key: p.key });
            }
            let (emin, emax) = effective_range(editor, p);
            match descriptor::parse_entry(p, &text) {
                Ok(value) if value >= emin && value <= emax => {
                    editor.draft[index] = value;
                    editor.entry = None;
                    Ok(vec![])
                }
                Ok(value) => {
                    let refusal = Refusal::OutOfRange {
                        key: p.key,
                        value,
                        min: emin,
                        max: emax,
                    };
                    if let Some(entry) = editor.entry.as_mut() {
                        entry.error = Some(refusal.describe());
                    }
                    Err(refusal)
                }
                Err(_) => {
                    let refusal = Refusal::BadEntry { param: p.key };
                    if let Some(entry) = editor.entry.as_mut() {
                        entry.error = Some(refusal.describe());
                    }
                    Err(refusal)
                }
            }
        }

        Apply => {
            let State {
                editor, instances, ..
            } = state;
            let editor = editor.as_mut().ok_or(Refusal::NoEditor)?;
            if editor.stale {
                return Err(Refusal::StaleDraft);
            }
            let draft = editor.draft;
            let instance = instances
                .iter_mut()
                .find(|i| i.id == editor.instance)
                .ok_or(Refusal::NoEditor)?;
            if !instance.health.ready() {
                return Err(Refusal::Inert);
            }
            let instance_id = instance.id;
            let previous = instance.applied;
            // U38: the batch is atomic against support truth. A draft can
            // carry changed values for controls the device has since been
            // certified not to support — support truth can arrive or narrow
            // after the draft was taken. Writing only the supported keys
            // would split one musician gesture into a partial patch the
            // musician never asked for, so any unsupported changed key
            // refuses the ENTIRE apply: nothing writes, nothing emits, and
            // the visible reason names the offending control exactly.
            let params = params_for(editor.family);
            if let Some((_, p)) = params
                .iter()
                .enumerate()
                .find(|(slot, _)| draft[*slot] != previous[*slot] && !control_supported(editor, params[*slot].key))
            {
                return Err(Refusal::UnsupportedControl { key: p.key });
            }
            let changed: Vec<Intent> = params
                .iter()
                .enumerate()
                .filter(|(slot, _)| draft[*slot] != previous[*slot])
                .map(|(slot, p)| Intent::SetParam {
                    instance: instance_id,
                    key: p.key,
                    value: draft[slot],
                })
                .collect();
            instance.applied = draft;
            instance.revision += 1;
            editor.undo.push(previous);
            editor.redo.clear();
            editor.baseline_revision = instance.revision;
            Ok(changed)
        }
        Cancel => {
            // Nothing was ever written, so cancelling is dropping the draft.
            // The session stays open against current host state.
            let State {
                editor, instances, ..
            } = state;
            let editor = editor.as_mut().ok_or(Refusal::NoEditor)?;
            let instance = instances
                .iter()
                .find(|i| i.id == editor.instance)
                .ok_or(Refusal::NoEditor)?;
            editor.draft = instance.applied;
            editor.baseline_revision = instance.revision;
            editor.stale = false;
            editor.entry = None;
            editor.pending_switch = None;
            Ok(vec![])
        }
        Undo => {
            let State {
                editor, instances, ..
            } = state;
            let editor = editor.as_mut().ok_or(Refusal::NoEditor)?;
            if editor.stale {
                return Err(Refusal::StaleDraft);
            }
            let previous = editor.undo.pop().ok_or(Refusal::EmptyHistory)?;
            let instance_id = editor.instance;
            let family = editor.family;
            let instance = instances
                .iter_mut()
                .find(|i| i.id == instance_id)
                .ok_or(Refusal::NoEditor)?;
            let current = instance.applied;
            let changed: Vec<Intent> = params_for(family)
                .iter()
                .enumerate()
                .filter(|(slot, _)| previous[*slot] != current[*slot])
                .map(|(slot, p)| Intent::SetParam {
                    instance: instance_id,
                    key: p.key,
                    value: previous[slot],
                })
                .collect();
            instance.applied = previous;
            instance.revision += 1;
            editor.redo.push(current);
            editor.draft = previous;
            editor.baseline_revision = instance.revision;
            Ok(changed)
        }
        Redo => {
            let State {
                editor, instances, ..
            } = state;
            let editor = editor.as_mut().ok_or(Refusal::NoEditor)?;
            if editor.stale {
                return Err(Refusal::StaleDraft);
            }
            let next = editor.redo.pop().ok_or(Refusal::EmptyHistory)?;
            let instance_id = editor.instance;
            let family = editor.family;
            let instance = instances
                .iter_mut()
                .find(|i| i.id == instance_id)
                .ok_or(Refusal::NoEditor)?;
            let current = instance.applied;
            let changed: Vec<Intent> = params_for(family)
                .iter()
                .enumerate()
                .filter(|(slot, _)| next[*slot] != current[*slot])
                .map(|(slot, p)| Intent::SetParam {
                    instance: instance_id,
                    key: p.key,
                    value: next[slot],
                })
                .collect();
            instance.applied = next;
            instance.revision += 1;
            editor.undo.push(current);
            editor.draft = next;
            editor.baseline_revision = instance.revision;
            Ok(changed)
        }
        ReloadStale => {
            let State {
                editor, instances, ..
            } = state;
            let editor = editor.as_mut().ok_or(Refusal::NoEditor)?;
            let instance = instances
                .iter()
                .find(|i| i.id == editor.instance)
                .ok_or(Refusal::NoEditor)?;
            editor.draft = instance.applied;
            editor.baseline_revision = instance.revision;
            editor.stale = false;
            Ok(vec![])
        }

        SelectPreset(index) => {
            if index >= state.presets.len() {
                return Ok(vec![]);
            }
            let values = state.presets[index].values;
            let State {
                editor, instances, ..
            } = state;
            let editor = editor.as_mut().ok_or(Refusal::NoEditor)?;
            if editor.stale {
                return Err(Refusal::StaleDraft);
            }
            let instance = instances
                .iter()
                .find(|i| i.id == editor.instance)
                .ok_or(Refusal::NoEditor)?;
            if !instance.health.ready() {
                return Err(Refusal::Inert);
            }
            if editor.dirty(instance) {
                // Dirty-switch protection: arm, never silently discard.
                editor.pending_switch = Some(index);
                return Ok(vec![]);
            }
            editor.draft = values;
            Ok(vec![])
        }
        ToggleFavorite(index) => {
            if let Some(preset) = state.presets.get_mut(index) {
                preset.favorite = !preset.favorite;
                // The identity-keyed set is the durable truth; the bool
                // mirrors it for rendering within this catalog generation.
                if preset.favorite {
                    state.favorite_keys.insert(preset.key.clone());
                } else {
                    state.favorite_keys.remove(&preset.key);
                }
            }
            Ok(vec![])
        }
        ToggleFavoritesOnly => {
            state.favorites_only = !state.favorites_only;
            state.list_cursor = 0;
            Ok(vec![])
        }
        MoveListCursor(delta) => {
            let count = state.visible_presets().len();
            if count > 0 {
                state.list_cursor =
                    (state.list_cursor as isize + delta).rem_euclid(count as isize) as usize;
            } else {
                state.list_cursor = 0;
            }
            Ok(vec![])
        }
        ChooseHighlighted => {
            let visible = state.visible_presets();
            let Some((real, _)) = visible.get(state.list_cursor).copied() else {
                return Ok(vec![]);
            };
            // Recurse through the exact same protection path as a click.
            reduce_inner(state, SelectPreset(real))
        }
        ConfirmSwitch => {
            let editor = state.editor.as_mut().ok_or(Refusal::NoEditor)?;
            let index = editor.pending_switch.take().ok_or(Refusal::NoEditor)?;
            if index < state.presets.len() {
                editor.draft = state.presets[index].values;
            }
            Ok(vec![])
        }
        DeclineSwitch => {
            if let Some(editor) = state.editor.as_mut() {
                editor.pending_switch = None;
            }
            Ok(vec![])
        }

        HostReplaced {
            instance,
            revision,
            applied,
        } => {
            let record = state.instance_mut(instance).ok_or(Refusal::NoEditor)?;
            record.applied = applied;
            record.revision = revision;
            if let Some(editor) = state.editor.as_mut()
                && editor.instance == instance
                && editor.baseline_revision != revision
            {
                // Never overwrite the draft silently: mark it stale and let
                // the musician decide. An armed preset switch must not
                // survive the replacement either (U57–59, production parity
                // at 9d3b1fdd8): confirming it would overwrite the stale
                // draft with preset values, bypassing the reload-or-close
                // decision the stale contract promises. The stale decision
                // supersedes the switch decision.
                editor.stale = true;
                editor.pending_switch = None;
            }
            if let Some(parked) = state.parked.get_mut(&instance)
                && parked.baseline_revision != revision
            {
                parked.stale = true;
            }
            Ok(vec![])
        }
        SetHealth { instance, health } => {
            let record = state.instance_mut(instance).ok_or(Refusal::NoEditor)?;
            record.health = health;
            Ok(vec![])
        }
        SupplyFeedback { instance, feedback } => {
            if let Some(editor) = state.editor.as_mut()
                && editor.instance == instance
            {
                editor.feedback = Some(feedback);
            }
            Ok(vec![])
        }
        SupplyModulation {
            instance,
            key,
            value,
            stamp,
        } => {
            // Unknown keys and non-finite values are dropped at the
            // boundary: nothing is ever displayed for a control that does
            // not exist or a reading that is not a real number.
            if let Some(editor) = state.editor.as_mut()
                && editor.instance == instance
                && value.is_finite()
                && params_for(editor.family).iter().any(|p| p.key == key)
            {
                editor.modulation.insert(key, Modulation { value, stamp });
            }
            Ok(vec![])
        }
        ModulationConnected {
            instance,
            connected,
        } => {
            if let Some(editor) = state.editor.as_mut()
                && editor.instance == instance
            {
                editor.modulation_connected = connected;
            }
            Ok(vec![])
        }
        SupplyDescriptorIdentity { instance, identity } => {
            let certified = crate::manifold::descriptor::set_identity(
                &crate::manifold::descriptor::plucked_string_set(),
            );
            let mismatch = identity != certified;
            if let Some(editor) = state.editor.as_mut()
                && editor.instance == instance
            {
                editor.descriptor_mismatch = mismatch;
            }
            if let Some(parked) = state.parked.get_mut(&instance) {
                parked.descriptor_mismatch = mismatch;
            }
            Ok(vec![])
        }
        SupplyWaveform {
            instance,
            sample_count,
            peaks,
        } => {
            if let Some(editor) = state.editor.as_mut()
                && editor.instance == instance
                && sample_count > 0
                && peaks.iter().all(|(a, b)| a.is_finite() && b.is_finite())
            {
                editor.waveform = Some(Waveform {
                    sample_count,
                    peaks,
                    region: (0, sample_count),
                    view: (0, sample_count),
                });
                // U23: fresh content invalidates prior truth — peaks need
                // re-certification, grain positions computed against the
                // old content are meaningless, any staged draft is void,
                // and the truth binds to the clip generation in force at
                // supply time (hosts supply clip identity first).
                editor.peak_truth = PeakTruth::Unverified;
                editor.grains = None;
                editor.region_draft = None;
                editor.clip_bound_generation =
                    editor.clip.as_ref().map(|c| c.generation);
            }
            Ok(vec![])
        }
        SupplyPeakTruth { instance, truth } => {
            if let Some(editor) = state.editor.as_mut()
                && editor.instance == instance
                && editor.waveform.is_some()
            {
                editor.peak_truth = truth;
            }
            Ok(vec![])
        }
        SupplyClipIdentity { instance, clip } => {
            if let Some(editor) = state.editor.as_mut()
                && editor.instance == instance
            {
                // U31: media certification is truth about one specific
                // clip's media. A clip swap invalidates it wholesale — the
                // old clip's truth must never surface for the new clip, so
                // the state returns to uncertified until the host certifies
                // the new clip's media explicitly.
                if editor.clip != clip {
                    editor.media_truth = None;
                }
                editor.clip = clip;
                if editor.clip.is_none() {
                    editor.clip_bound_generation = None;
                }
            }
            Ok(vec![])
        }
        SupplyGrainPositions {
            instance,
            positions,
            computed_for,
            stamp,
        } => {
            let Some(editor) = state.editor.as_mut() else {
                return Ok(vec![]);
            };
            if editor.instance != instance {
                return Ok(vec![]);
            }
            let Some(wave) = editor.waveform.as_ref() else {
                return Ok(vec![]);
            };
            // All-or-nothing validation: any position outside the supplied
            // content — or a malformed computed region — refuses the whole
            // supply rather than rendering partial untruths.
            let valid = computed_for.0 < computed_for.1
                && computed_for.1 <= wave.sample_count
                && positions.iter().all(|&(start, length)| {
                    length > 0 && start < wave.sample_count && start + length <= wave.sample_count
                });
            if !valid {
                return Err(Refusal::BadRegion);
            }
            editor.grains = Some(GrainPositions {
                positions,
                computed_for,
                stamp,
            });
            Ok(vec![])
        }
        ApplyRegion => {
            let Some(editor) = state.editor.as_mut() else {
                return Err(Refusal::NoEditor);
            };
            if clip_stale(editor) {
                return Err(Refusal::StaleClip);
            }
            let Some(draft) = editor.region_draft.take() else {
                return Ok(vec![]);
            };
            if let Some(wave) = editor.waveform.as_mut() {
                wave.region = draft;
            }
            Ok(vec![Intent::SetRegion {
                instance: editor.instance,
                start: draft.0,
                end: draft.1,
            }])
        }
        CancelRegion => {
            // Never emits: the supplied baseline is restored exactly by
            // discarding the staged draft.
            if let Some(editor) = state.editor.as_mut() {
                editor.region_draft = None;
            }
            Ok(vec![])
        }
        NudgeRegion { edge_start, delta } => {
            let Some(editor) = state.editor.as_mut() else {
                return Err(Refusal::NoEditor);
            };
            if clip_stale(editor) {
                return Err(Refusal::StaleClip);
            }
            let sample_count = editor.waveform.as_ref().ok_or(Refusal::BadRegion)?.sample_count;
            let clip_bound = editor.clip.is_some();
            // The nudge acts on the effective region: the staged draft when
            // one exists, the applied truth otherwise.
            let effective = editor_region_effective(
                editor.waveform.as_ref().ok_or(Refusal::BadRegion)?.region,
                editor.region_draft,
            );
            let (start, end) = if edge_start {
                let new_start = effective.0 as i64 + delta;
                if new_start < 0 || new_start as u64 >= effective.1 {
                    return Err(Refusal::BadRegion);
                }
                (new_start as u64, effective.1)
            } else {
                let new_end = effective.1 as i64 + delta;
                if new_end <= effective.0 as i64 || new_end as u64 > sample_count {
                    return Err(Refusal::BadRegion);
                }
                (effective.0, new_end as u64)
            };
            if clip_bound {
                // Real clip content: stage only — nothing emits until the
                // musician explicitly applies.
                editor.region_draft = Some((start, end));
                Ok(vec![])
            } else {
                if let Some(wave) = editor.waveform.as_mut() {
                    wave.region = (start, end);
                }
                Ok(vec![Intent::SetRegion {
                    instance: editor.instance,
                    start,
                    end,
                }])
            }
        }
        SetRegion { start, end } => {
            let Some(editor) = state.editor.as_mut() else {
                return Err(Refusal::NoEditor);
            };
            if clip_stale(editor) {
                return Err(Refusal::StaleClip);
            }
            let sample_count = editor.waveform.as_ref().ok_or(Refusal::BadRegion)?.sample_count;
            let clip_bound = editor.clip.is_some();
            if start >= end || end > sample_count {
                return Err(Refusal::BadRegion);
            }
            if clip_bound {
                editor.region_draft = Some((start, end));
                Ok(vec![])
            } else {
                if let Some(wave) = editor.waveform.as_mut() {
                    wave.region = (start, end);
                }
                Ok(vec![Intent::SetRegion {
                    instance: editor.instance,
                    start,
                    end,
                }])
            }
        }
        ScrollView(fraction) => {
            let Some(editor) = state.editor.as_mut() else {
                return Err(Refusal::NoEditor);
            };
            let Some(wave) = editor.waveform.as_mut() else {
                return Err(Refusal::BadRegion);
            };
            let width = wave.view.1 - wave.view.0;
            let shift = (width as f32 * fraction) as i64;
            let new_start = wave.view.0 as i64 + shift;
            let max_start = wave.sample_count.saturating_sub(width) as i64;
            let clamped = new_start.clamp(0, max_start.max(0)) as u64;
            wave.view = (clamped, (clamped + width).min(wave.sample_count));
            Ok(vec![])
        }
        ZoomView(factor) => {
            let Some(editor) = state.editor.as_mut() else {
                return Err(Refusal::NoEditor);
            };
            let Some(wave) = editor.waveform.as_mut() else {
                return Err(Refusal::BadRegion);
            };
            if !(factor.is_finite() && factor > 0.0) {
                return Err(Refusal::BadRegion);
            }
            let (vs, ve) = wave.view;
            let width = (ve - vs) as f32 * factor;
            let width = (width as u64).clamp(2, wave.sample_count);
            let center = vs + (ve - vs) / 2;
            let half = width / 2;
            let new_start = center.saturating_sub(half);
            let new_start = new_start.min(wave.sample_count.saturating_sub(width));
            wave.view = (new_start, (new_start + width).min(wave.sample_count));
            Ok(vec![])
        }
        OpenBrowser => {
            state.browser.open = true;
            state.browser.cursor = 0;
            state.browser.selected = None;
            state.browser.target = BrowserTarget::CreateNew;
            state.browser.dirty_armed = false;
            Ok(vec![])
        }
        CloseBrowser => {
            state.browser.open = false;
            state.browser.dirty_armed = false;
            Ok(vec![])
        }
        SupplyBrowserCatalog { entries } => {
            // Positions are void across refresh: the selection, cursor and
            // any armed dirty confirmation clear explicitly, mirroring the
            // preset-catalog handover contract. Duplicate keys are a host
            // contract violation — the first record wins and the duplicate
            // never renders, so identity stays unambiguous.
            let mut seen = std::collections::HashSet::new();
            state.browser.entries = entries
                .into_iter()
                .filter(|e| seen.insert(e.key.clone()))
                .collect();
            state.browser.selected = None;
            let visible = state.browser.visible().len();
            state.browser.cursor = if visible == 0 {
                0
            } else {
                state.browser.cursor.min(visible - 1)
            };
            if state.browser.dirty_armed {
                state.browser.dirty_armed = false;
                state.notice = Some(
                    "The instrument catalog changed; the armed replacement was cancelled."
                        .to_owned(),
                );
            }
            Ok(vec![])
        }
        BrowserFamilyFilter { family } => {
            state.browser.family = family;
            state.browser.cursor = 0;
            Ok(vec![])
        }
        BrowserToggleFavoritesOnly => {
            state.browser.favorites_only = !state.browser.favorites_only;
            state.browser.cursor = 0;
            Ok(vec![])
        }
        BrowserSelectEntry(index) => {
            if index < state.browser.entries.len() {
                state.browser.selected = Some(index);
                // Changing the chosen record disarms a dirty gate armed for
                // a different choice — the confirmation never transfers.
                state.browser.dirty_armed = false;
            }
            Ok(vec![])
        }
        BrowserMoveCursor(delta) => {
            let visible = state.browser.visible().len();
            if visible > 0 {
                let len = visible as isize;
                state.browser.cursor =
                    (state.browser.cursor as isize + delta).rem_euclid(len) as usize;
            }
            Ok(vec![])
        }
        BrowserChooseHighlighted => {
            let visible = state.browser.visible();
            if let Some((real, _)) = visible.get(state.browser.cursor) {
                let real = *real;
                state.browser.selected = Some(real);
                state.browser.dirty_armed = false;
            }
            Ok(vec![])
        }
        BrowserTargetCreate => {
            state.browser.target = BrowserTarget::CreateNew;
            // A create target can never discard drafts: the gate is
            // meaningless and disarms exactly.
            state.browser.dirty_armed = false;
            Ok(vec![])
        }
        BrowserTargetReplace(instance) => {
            if state.instances.iter().any(|i| i.id == instance) {
                state.browser.target = BrowserTarget::Replace(instance);
                state.browser.dirty_armed = false;
            }
            Ok(vec![])
        }
        BrowserToggleFavorite(index) => {
            if let Some(entry) = state.browser.entries.get(index) {
                return Ok(vec![Intent::SetBrowserFavorite {
                    entry_key: entry.key.clone(),
                    favorite: !entry.favorite,
                }]);
            }
            Ok(vec![])
        }
        BrowserConfirmSelection => {
            if !state.browser.open {
                return Ok(vec![]);
            }
            let Some(selected) = state.browser.selected else {
                return Ok(vec![]);
            };
            let Some(entry) = state.browser.entries.get(selected) else {
                return Ok(vec![]);
            };
            let entry_key = entry.key.clone();
            let family = entry.family;
            match state.browser.target {
                BrowserTarget::CreateNew => {
                    state.browser.open = false;
                    Ok(vec![Intent::CreateInstrument {
                        entry_key,
                        family,
                        midi: MidiOwnership::FreshLane,
                    }])
                }
                BrowserTarget::Replace(instance) => {
                    if !state.instances.iter().any(|i| i.id == instance) {
                        // The target vanished after being chosen: refuse
                        // rather than misdirect the replacement, and reset
                        // to the non-destructive target.
                        state.browser.target = BrowserTarget::CreateNew;
                        state.browser.dirty_armed = false;
                        state.notice = Some(
                            "The replacement target no longer exists; nothing was replaced."
                                .to_owned(),
                        );
                        return Ok(vec![]);
                    }
                    if instance_has_unsaved_edits(state, instance)
                        && !state.browser.dirty_armed
                    {
                        // Dirty gate: arm the explicit confirmation. Nothing
                        // emits until the musician confirms the discard.
                        state.browser.dirty_armed = true;
                        return Ok(vec![]);
                    }
                    state.browser.open = false;
                    state.browser.dirty_armed = false;
                    Ok(vec![Intent::ReplaceInstrument {
                        instance,
                        entry_key,
                        family,
                        midi: MidiOwnership::RetainedByTarget,
                    }])
                }
            }
        }
        BrowserConfirmDirty => {
            if !state.browser.dirty_armed {
                return Ok(vec![]);
            }
            let Some(selected) = state.browser.selected else {
                state.browser.dirty_armed = false;
                return Ok(vec![]);
            };
            let Some(entry) = state.browser.entries.get(selected) else {
                state.browser.dirty_armed = false;
                return Ok(vec![]);
            };
            let entry_key = entry.key.clone();
            let family = entry.family;
            let BrowserTarget::Replace(instance) = state.browser.target else {
                state.browser.dirty_armed = false;
                return Ok(vec![]);
            };
            if !state.instances.iter().any(|i| i.id == instance) {
                state.browser.dirty_armed = false;
                state.browser.target = BrowserTarget::CreateNew;
                return Ok(vec![]);
            }
            state.browser.open = false;
            state.browser.dirty_armed = false;
            Ok(vec![Intent::ReplaceInstrument {
                instance,
                entry_key,
                family,
                midi: MidiOwnership::RetainedByTarget,
            }])
        }
        BrowserCancelDirty => {
            state.browser.dirty_armed = false;
            Ok(vec![])
        }
        BeginReplace {
            instance,
            candidate_key,
            candidate_name,
        } => {
            if !state.instances.iter().any(|i| i.id == instance) {
                return Err(Refusal::Inert);
            }
            state.replacement = Some(Replacement {
                instance,
                candidate_key,
                candidate_name,
                preservation: None,
            });
            Ok(vec![])
        }
        SupplyPreservation {
            instance,
            preservation,
        } => {
            if let Some(replacement) = state.replacement.as_mut()
                && replacement.instance == instance
            {
                replacement.preservation = Some(preservation);
            }
            Ok(vec![])
        }
        ConfirmReplace => {
            let replacement = state.replacement.take().ok_or(Refusal::NoEditor)?;
            if !state.instances.iter().any(|i| i.id == replacement.instance) {
                return Err(Refusal::Inert);
            }
            let preservation = replacement.preservation;
            // Unknown is not yes: the intent claims only what the host
            // explicitly confirmed it can preserve.
            let clip = preservation.and_then(|p| p.clip_identity).unwrap_or(false);
            let midi = preservation.and_then(|p| p.midi_notes).is_some();
            Ok(vec![Intent::ReplaceInstance {
                instance: replacement.instance,
                instrument_key: replacement.candidate_key,
                preserve_clip_identity: clip,
                preserve_midi: midi,
            }])
        }
        CancelReplace => {
            // A cancelled draft is nothing: no intent, no mutation beyond
            // discarding the draft itself.
            state.replacement = None;
            Ok(vec![])
        }
        SupplyLane {
            instance,
            key,
            lane,
        } => {
            // Unknown keys are dropped: only contract keys may carry lane
            // state, so nothing is ever displayed for a control that does
            // not exist.
            if let Some(editor) = state.editor.as_mut()
                && editor.instance == instance
                && params_for(editor.family).iter().any(|p| p.key == key)
            {
                editor.lanes.insert(key, lane);
            }
            Ok(vec![])
        }
        SupplyControlSupport { instance, supported } => {
            // U24: wholesale validation — a single key outside the device's
            // descriptor means contract skew between host and interface;
            // accepting it partially could mislabel controls, so nothing
            // changes until the host supplies a clean set.
            let editor = state.editor.as_mut().ok_or(Refusal::NoEditor)?;
            if editor.instance != instance {
                return Ok(vec![]);
            }
            let params = params_for(editor.family);
            let mut set = std::collections::BTreeSet::new();
            for key in &supported {
                let Some(p) = params.iter().find(|p| p.key == key.as_str()) else {
                    return Err(Refusal::BadSupportKeys);
                };
                set.insert(p.key);
            }
            editor.control_support = Some(set);
            Ok(vec![])
        }
        SupplyInsertChain { instance, chain } => {
            // U25 wholesale validation: unknown effect types, wrong value
            // counts, out-of-range values or duplicate slots refuse the
            // whole chain — partial truth would mislabel it.
            super::insert::validate_chain(&chain)?;
            state.insert_chains.insert(instance, chain);
            Ok(vec![])
        }
        SetInsertParam { slot, param, value } => {
            let editor = state.editor.as_ref().ok_or(Refusal::NoEditor)?;
            let instance_id = editor.instance;
            let chain = state
                .insert_chains
                .get_mut(&instance_id)
                .ok_or(Refusal::NoInsert)?;
            let insert = chain
                .inserts
                .iter_mut()
                .find(|i| i.slot == slot)
                .ok_or(Refusal::NoInsert)?;
            let desc = super::insert::effect(&insert.type_key).ok_or(Refusal::BadInsertChain)?;
            let p = desc.params.get(param).ok_or(Refusal::NoInsert)?;
            if !p.in_range(value) {
                return Err(Refusal::BadRegion);
            }
            insert.values[param] = value;
            Ok(vec![Intent::SetInsertParam {
                instance: instance_id,
                slot,
                key: p.key,
                value,
            }])
        }
        StepInsertParam { slot, param, delta, fine } => {
            let editor = state.editor.as_ref().ok_or(Refusal::NoEditor)?;
            let instance_id = editor.instance;
            let chain = state
                .insert_chains
                .get_mut(&instance_id)
                .ok_or(Refusal::NoInsert)?;
            let insert = chain
                .inserts
                .iter_mut()
                .find(|i| i.slot == slot)
                .ok_or(Refusal::NoInsert)?;
            let desc = super::insert::effect(&insert.type_key).ok_or(Refusal::BadInsertChain)?;
            let p = desc.params.get(param).ok_or(Refusal::NoInsert)?;
            let step = if fine { p.step / 10.0 } else { p.step };
            let value = p.clamp(insert.values[param] + step * delta);
            insert.values[param] = value;
            Ok(vec![Intent::SetInsertParam {
                instance: instance_id,
                slot,
                key: p.key,
                value,
            }])
        }
        ResetInsertParam { slot, param } => {
            let editor = state.editor.as_ref().ok_or(Refusal::NoEditor)?;
            let instance_id = editor.instance;
            let chain = state
                .insert_chains
                .get_mut(&instance_id)
                .ok_or(Refusal::NoInsert)?;
            let insert = chain
                .inserts
                .iter_mut()
                .find(|i| i.slot == slot)
                .ok_or(Refusal::NoInsert)?;
            let desc = super::insert::effect(&insert.type_key).ok_or(Refusal::BadInsertChain)?;
            let p = desc.params.get(param).ok_or(Refusal::NoInsert)?;
            insert.values[param] = p.default;
            Ok(vec![Intent::SetInsertParam {
                instance: instance_id,
                slot,
                key: p.key,
                value: p.default,
            }])
        }
        ToggleInsertBypass { slot } => {
            let editor = state.editor.as_ref().ok_or(Refusal::NoEditor)?;
            let instance_id = editor.instance;
            let chain = state
                .insert_chains
                .get_mut(&instance_id)
                .ok_or(Refusal::NoInsert)?;
            let insert = chain
                .inserts
                .iter_mut()
                .find(|i| i.slot == slot)
                .ok_or(Refusal::NoInsert)?;
            insert.bypassed = !insert.bypassed;
            Ok(vec![Intent::SetInsertBypass {
                instance: instance_id,
                slot,
                bypassed: insert.bypassed,
            }])
        }
        StepsEuclidean { delta } => {
            let editor = state.editor.as_mut().ok_or(Refusal::NoEditor)?;
            editor.rhythm.ensure_draft();
            let Some((euclidean, _, overrides)) = editor.rhythm.draft.as_mut() else {
                return Ok(vec![]);
            };
            let next = (euclidean.steps as i32 + delta).clamp(1, 32) as u32;
            euclidean.steps = next;
            // Pulses can never exceed steps; overrides resize to the step
            // count — padding empty, never fabricating musician input.
            if euclidean.pulses > next {
                euclidean.pulses = next;
            }
            overrides.resize(next as usize, None);
            overrides.truncate(next as usize);
            Ok(vec![])
        }
        PulsesEuclidean { delta } => {
            let editor = state.editor.as_mut().ok_or(Refusal::NoEditor)?;
            editor.rhythm.ensure_draft();
            let Some((euclidean, _, _)) = editor.rhythm.draft.as_mut() else {
                return Ok(vec![]);
            };
            let next = (euclidean.pulses as i32 + delta).clamp(0, euclidean.steps as i32);
            euclidean.pulses = next as u32;
            Ok(vec![])
        }
        RotateEuclidean { delta } => {
            let editor = state.editor.as_mut().ok_or(Refusal::NoEditor)?;
            editor.rhythm.ensure_draft();
            let Some((euclidean, _, _)) = editor.rhythm.draft.as_mut() else {
                return Ok(vec![]);
            };
            euclidean.rotation += delta;
            Ok(vec![])
        }
        ToggleRhythmStep { index } => {
            let editor = state.editor.as_mut().ok_or(Refusal::NoEditor)?;
            editor.rhythm.ensure_draft();
            let Some((_, _, overrides)) = editor.rhythm.draft.as_mut() else {
                return Ok(vec![]);
            };
            let Some(slot) = overrides.get_mut(index) else {
                return Err(Refusal::BadRegion);
            };
            // Cycle: none → forced on → forced off → none. Three states are
            // the honest contract — generated truth stays visible underneath.
            *slot = match slot {
                None => Some(true),
                Some(true) => Some(false),
                Some(false) => None,
            };
            Ok(vec![])
        }
        SetArpRate(rate) => {
            let editor = state.editor.as_mut().ok_or(Refusal::NoEditor)?;
            editor.rhythm.ensure_draft();
            if let Some((_, arp, _)) = editor.rhythm.draft.as_mut() {
                arp.rate = rate;
            }
            Ok(vec![])
        }
        SetArpDirection(direction) => {
            let editor = state.editor.as_mut().ok_or(Refusal::NoEditor)?;
            editor.rhythm.ensure_draft();
            if let Some((_, arp, _)) = editor.rhythm.draft.as_mut() {
                arp.direction = direction;
            }
            Ok(vec![])
        }
        OctavesArp { delta } => {
            let editor = state.editor.as_mut().ok_or(Refusal::NoEditor)?;
            editor.rhythm.ensure_draft();
            if let Some((_, arp, _)) = editor.rhythm.draft.as_mut() {
                let next = (arp.octaves as i32 + delta).clamp(1, 4);
                arp.octaves = next as u8;
            }
            Ok(vec![])
        }
        CommitRhythm => {
            let editor = state.editor.as_mut().ok_or(Refusal::NoEditor)?;
            // Exactly one typed commit carrying the full effective
            // configuration; a missing draft is an honest no-op.
            match editor.rhythm.commit() {
                Some((euclidean, arp, overrides)) => Ok(vec![Intent::CommitRhythm {
                    instance: editor.instance,
                    euclidean,
                    arp,
                    overrides,
                }]),
                None => Ok(vec![]),
            }
        }
        CancelRhythm => {
            // Cancel never emits; the committed baseline is untouched by
            // construction because edits only ever lived in the draft.
            let editor = state.editor.as_mut().ok_or(Refusal::NoEditor)?;
            editor.rhythm.cancel();
            Ok(vec![])
        }
        SupplyDeviceTruth { instance, truth } => {
            let editor = state.editor.as_mut().ok_or(Refusal::NoEditor)?;
            if editor.instance != instance {
                return Ok(vec![]);
            }
            let params = params_for(editor.family);
            let mut certified = std::collections::HashMap::new();
            for (key, t) in truth {
                // Wholesale validation, exactly like support truth: unknown
                // keys, inverted ranges or out-of-range/non-finite defaults
                // refuse everything — partial device truth would mislabel.
                if !params.iter().any(|p| p.key == key) {
                    return Err(Refusal::BadSupportKeys);
                }
                let valid = t.min.is_finite()
                    && t.max.is_finite()
                    && t.min < t.max
                    && t.default.is_finite()
                    && t.default >= t.min
                    && t.default <= t.max;
                if !valid {
                    return Err(Refusal::BadSupportKeys);
                }
                certified.insert(key, t);
            }
            editor.device_truth = certified;
            Ok(vec![])
        }
        SupplyMediaTruth { instance, truth } => {
            if let Some(editor) = state.editor.as_mut()
                && editor.instance == instance
            {
                editor.media_truth = Some(truth);
            }
            Ok(vec![])
        }
        DismissBeginnerGuide => {
            if let Some(editor) = state.editor.as_mut() {
                editor.beginner_guide = false;
            }
            Ok(vec![])
        }
    }
}

/// Park the current editor session for its instance, bounded: at the limit
/// the oldest-parked (arbitrary but explicit) victim is evicted with a
/// notice. Bounded memory, honest eviction.
fn park_current(state: &mut State) {
    let Some(editor) = state.editor.take() else {
        return;
    };
    if state.parked.len() >= PARKED_LIMIT
        && !state.parked.contains_key(&editor.instance)
        && let Some(victim) = state.parked.keys().next().copied()
    {
        state.parked.remove(&victim);
        state.notice =
            Some("Draft parking is full; the oldest parked draft was discarded.".to_owned());
    }
    state.parked.insert(editor.instance, editor);
}

/// Open a session for an instance: a parked draft resumes exactly as left
/// (including its stale marking — never silently laundered), otherwise a
/// fresh session opens at applied state.
fn open_instance_session(state: &mut State, id: InstanceId) {
    state.editor = match state.parked.remove(&id) {
        Some(parked) => Some(parked),
        None => state
            .instances
            .iter()
            .find(|i| i.id == id)
            .map(Editor::open),
    };
}

/// Shared guard for draft mutation: no editor, a stale draft or an inert
/// instance refuses exactly; otherwise the closure edits the working copy.
fn mutate_draft(
    state: &mut State,
    edit: impl Fn(&mut Editor, &mut [f32; 7]) -> Result<(), Refusal>,
) -> Result<(), Refusal> {
    let State {
        editor, instances, ..
    } = state;
    let editor = editor.as_mut().ok_or(Refusal::NoEditor)?;
    if editor.stale {
        return Err(Refusal::StaleDraft);
    }
    if editor.descriptor_mismatch {
        return Err(Refusal::DescriptorMismatch);
    }
    let ready = instances
        .iter()
        .find(|i| i.id == editor.instance)
        .ok_or(Refusal::NoEditor)?
        .health
        .ready();
    if !ready {
        return Err(Refusal::Inert);
    }
    let mut draft = editor.draft;
    edit(editor, &mut draft)?;
    editor.draft = draft;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open() -> State {
        let mut s = State::fixture();
        reduce(&mut s, Action::OpenEditor(InstanceId(1))).unwrap();
        s
    }

    /// Two real instance handles, the U09 handover fixture.
    fn open_two() -> State {
        let mut s = State::fixture();
        s.instances.push(Instance::fixture(InstanceId(2), "Plucked String 2"));
        for n in 3..=5u64 {
            s.instances.push(Instance::fixture(InstanceId(n), "Plucked String extra"));
        }
        reduce(&mut s, Action::OpenEditor(InstanceId(1))).unwrap();
        s
    }

    #[test]
    fn discovery_lists_categories_and_instruments() {
        assert_eq!(CATEGORIES.len(), 2);
        assert_eq!(CATEGORIES[0].name(), "Forge");
        assert_eq!(CATEGORIES[1].name(), "Manifold");
        let forge = Category::Forge.instruments();
        assert_eq!(forge[0].0, "rizzdaw/forge");
        assert!(!forge[0].2, "Forge is shipped, not a fixture");
        let manifold = Category::Manifold.instruments();
        assert_eq!(manifold[0].0, "manifold/plucked-string");
        assert!(manifold[0].2, "Manifold entries are development fixtures");
    }

    #[test]
    fn add_flow_confirm_emits_typed_intent() {
        let mut s = State::fixture();
        reduce(&mut s, Action::OpenAddFlow).unwrap();
        reduce(&mut s, Action::SelectCategory(1)).unwrap();
        let intents = reduce(&mut s, Action::ConfirmAdd).unwrap();
        assert_eq!(
            intents,
            vec![Intent::AddInstrument {
                type_id: "manifold/plucked-string"
            }]
        );
        assert!(!s.add_flow.open, "flow closes on confirm");
    }

    #[test]
    fn draft_edits_emit_nothing_until_apply() {
        let mut s = open();
        let intents = reduce(
            &mut s,
            Action::SetExact {
                param: 0,
                value: 5.0,
            },
        )
        .unwrap();
        assert!(intents.is_empty(), "draft gesture must not emit");
        let instance = s.instance(InstanceId(1)).unwrap();
        assert_eq!(instance.applied[0], 2.5, "instance untouched before Apply");
        let applied = reduce(&mut s, Action::Apply).unwrap();
        assert_eq!(
            applied,
            vec![Intent::SetParam {
                instance: InstanceId(1),
                key: "decay",
                value: 5.0
            }]
        );
        assert_eq!(s.instance(InstanceId(1)).unwrap().applied[0], 5.0);
    }

    #[test]
    fn apply_emits_only_changed_keys() {
        let mut s = open();
        reduce(&mut s, Action::SetExact { param: 0, value: 5.0 }).unwrap();
        reduce(&mut s, Action::SetExact { param: 6, value: 1.2 }).unwrap();
        let intents = reduce(&mut s, Action::Apply).unwrap();
        assert_eq!(intents.len(), 2);
        assert!(intents.iter().any(|i| matches!(i, Intent::SetParam { key: "decay", value: 5.0, .. })));
        assert!(intents.iter().any(|i| matches!(i, Intent::SetParam { key: "level", value: 1.2, .. })));
    }

    #[test]
    fn cancel_restores_draft_without_touching_instance() {
        let mut s = open();
        reduce(&mut s, Action::SetExact { param: 1, value: 0.1 }).unwrap();
        reduce(&mut s, Action::Cancel).unwrap();
        let editor = s.editor.as_ref().unwrap();
        assert_eq!(editor.draft[1], 0.72, "draft reset to applied");
        assert_eq!(s.instance(InstanceId(1)).unwrap().applied[1], 0.72);
    }

    #[test]
    fn undo_redo_walk_committed_states() {
        let mut s = open();
        reduce(&mut s, Action::SetExact { param: 0, value: 5.0 }).unwrap();
        reduce(&mut s, Action::Apply).unwrap();
        reduce(&mut s, Action::SetExact { param: 0, value: 8.0 }).unwrap();
        reduce(&mut s, Action::Apply).unwrap();
        let undone = reduce(&mut s, Action::Undo).unwrap();
        assert!(undone.iter().any(|i| matches!(i, Intent::SetParam { key: "decay", value: 5.0, .. })));
        assert_eq!(s.instance(InstanceId(1)).unwrap().applied[0], 5.0);
        let redone = reduce(&mut s, Action::Redo).unwrap();
        assert!(redone.iter().any(|i| matches!(i, Intent::SetParam { key: "decay", value: 8.0, .. })));
        assert_eq!(s.instance(InstanceId(1)).unwrap().applied[0], 8.0);
    }

    #[test]
    fn out_of_range_exact_entry_refuses_exactly() {
        let mut s = open();
        let refusal = reduce(&mut s, Action::SetExact {
            param: 0,
            value: 25.0,
        })
        .unwrap_err();
        assert_eq!(
            refusal,
            Refusal::OutOfRange {
                key: "decay",
                value: 25.0,
                min: 0.05,
                max: 20.0
            }
        );
        assert!(s.notice.is_some(), "refusal surfaces in the panel");
    }

    #[test]
    fn host_replacement_marks_draft_stale_and_refuses_edits() {
        let mut s = open();
        reduce(&mut s, Action::SetExact { param: 0, value: 5.0 }).unwrap();
        let mut replaced = s.instance(InstanceId(1)).unwrap().applied;
        replaced[0] = 1.0;
        reduce(&mut s, Action::HostReplaced {
            instance: InstanceId(1),
            revision: 7,
            applied: replaced,
        })
        .unwrap();
        assert!(s.editor.as_ref().unwrap().stale);
        assert_eq!(
            reduce(&mut s, Action::SetExact { param: 0, value: 3.0 }).unwrap_err(),
            Refusal::StaleDraft
        );
        assert_eq!(
            reduce(&mut s, Action::Apply).unwrap_err(),
            Refusal::StaleDraft,
            "stale draft never overwrites newer host state"
        );
        // Explicit reload recovers against current host truth.
        reduce(&mut s, Action::ReloadStale).unwrap();
        assert!(!s.editor.as_ref().unwrap().stale);
        assert_eq!(s.editor.as_ref().unwrap().draft[0], 1.0);
        reduce(&mut s, Action::SetExact { param: 0, value: 3.0 }).unwrap();
    }

    #[test]
    fn dirty_preset_switch_requires_confirmation() {
        let mut s = open();
        reduce(&mut s, Action::SetExact { param: 0, value: 5.0 }).unwrap();
        // Clean selection loads directly.
        reduce(&mut s, Action::Cancel).unwrap();
        reduce(&mut s, Action::SelectPreset(1)).unwrap();
        assert_eq!(s.editor.as_ref().unwrap().draft[0], 12.0);
        // Dirty selection arms instead of discarding.
        reduce(&mut s, Action::SetExact { param: 0, value: 5.0 }).unwrap();
        reduce(&mut s, Action::SelectPreset(0)).unwrap();
        assert_eq!(s.editor.as_ref().unwrap().pending_switch, Some(0));
        assert_eq!(s.editor.as_ref().unwrap().draft[0], 5.0, "not discarded yet");
        reduce(&mut s, Action::DeclineSwitch).unwrap();
        assert_eq!(s.editor.as_ref().unwrap().draft[0], 5.0);
        reduce(&mut s, Action::SelectPreset(0)).unwrap();
        reduce(&mut s, Action::ConfirmSwitch).unwrap();
        assert_eq!(s.editor.as_ref().unwrap().draft, s.presets[0].values);
    }

    #[test]
    fn inert_instances_refuse_everything_but_stay_open() {
        let mut s = open();
        reduce(&mut s, Action::SetHealth {
            instance: InstanceId(1),
            health: Health::Missing,
        })
        .unwrap();
        assert_eq!(
            reduce(&mut s, Action::SetExact { param: 0, value: 5.0 }).unwrap_err(),
            Refusal::Inert
        );
        assert_eq!(reduce(&mut s, Action::Apply).unwrap_err(), Refusal::Inert);
        // Original bytes preserved untouched.
        let instance = s.instance(InstanceId(1)).unwrap();
        assert_eq!(
            instance.original_bytes.as_deref(),
            Some(descriptor::CORE_FIXTURE.as_bytes())
        );
    }

    #[test]
    fn feedback_only_when_supplied() {
        let mut s = open();
        assert!(s.editor.as_ref().unwrap().feedback.is_none());
        reduce(&mut s, Action::SupplyFeedback {
            instance: InstanceId(1),
            feedback: Feedback {
                level_dbfs: Some(-12.0),
                voices: Some(3),
                stamp: 1,
            },
        })
        .unwrap();
        let feedback = s.editor.as_ref().unwrap().feedback.unwrap();
        assert_eq!(feedback.level_dbfs, Some(-12.0));
        assert_eq!(feedback.voices, Some(3));
    }

    #[test]
    fn entry_commit_round_trip() {
        let mut s = open();
        reduce(&mut s, Action::BeginEntry {
            param: 0,
            seed: String::new(),
        })
        .unwrap();
        { let ed = s.editor.as_mut().unwrap(); ed.entry_edit.replace_text("4.25"); ed.entry.as_mut().unwrap().error=None; }
        reduce(&mut s, Action::CommitEntry).unwrap();
        assert_eq!(s.editor.as_ref().unwrap().draft[0], 4.25);
        assert!(s.editor.as_ref().unwrap().entry.is_none());
        // Bad entry keeps the field open with an exact error.
        reduce(&mut s, Action::BeginEntry {
            param: 0,
            seed: String::new(),
        })
        .unwrap();
        { let ed = s.editor.as_mut().unwrap(); ed.entry_edit.replace_text("lots"); ed.entry.as_mut().unwrap().error=None; }
        reduce(&mut s, Action::CommitEntry).unwrap_err();
        let entry = s.editor.as_ref().unwrap().entry.as_ref().unwrap();
        assert!(entry.error.is_some());
    }


    #[test]
    fn unified_search_filters_case_insensitive_unicode() {
        let mut s = open();
        assert_eq!(s.visible_presets().len(), 4, "empty search shows all");
        s.preset_search.replace_text("LONG");
        assert_eq!(s.visible_presets().len(), 1);
        assert_eq!(s.visible_presets()[0].1.name, "Long ring");
        s.preset_search.replace_text("ring");
        assert_eq!(s.visible_presets().len(), 1, "case-insensitive substring");
        s.preset_search.replace_text("");
        assert_eq!(s.visible_presets().len(), 4);
    }

    #[test]
    fn favorites_only_composes_with_search() {
        let mut s = open();
        reduce(&mut s, Action::ToggleFavoritesOnly).unwrap();
        assert_eq!(s.visible_presets().len(), 1, "one factory favorite");
        assert_eq!(s.visible_presets()[0].1.name, "Factory default");
        // Star another and it joins the filtered list.
        reduce(&mut s, Action::ToggleFavorite(2)).unwrap();
        assert_eq!(s.visible_presets().len(), 2);
        // Search narrows inside the favorites view.
        s.preset_search.replace_text("dull");
        assert_eq!(s.visible_presets().len(), 1);
        assert_eq!(s.visible_presets()[0].1.name, "Dull snap");
    }

    #[test]
    fn list_cursor_wraps_and_choose_uses_protection() {
        let mut s = open();
        // Cursor walks the visible list with wraparound.
        reduce(&mut s, Action::MoveListCursor(-1)).unwrap();
        assert_eq!(s.list_cursor, 3, "wraps to last");
        reduce(&mut s, Action::MoveListCursor(1)).unwrap();
        assert_eq!(s.list_cursor, 0);
        // Clean choose loads directly through the same path as a click.
        reduce(&mut s, Action::ChooseHighlighted).unwrap();
        assert_eq!(s.editor.as_ref().unwrap().draft, s.presets[0].values);
        // Dirty choose arms the guard instead of discarding.
        reduce(&mut s, Action::SetExact { param: 0, value: 5.0 }).unwrap();
        reduce(&mut s, Action::MoveListCursor(1)).unwrap();
        reduce(&mut s, Action::ChooseHighlighted).unwrap();
        assert_eq!(s.editor.as_ref().unwrap().pending_switch, Some(1));
    }



    #[test]
    fn cancelled_replacement_emits_nothing_and_preserves_state() {
        let mut s = open();
        let before = s.clone();
        reduce(&mut s, Action::BeginReplace {
            instance: InstanceId(1),
            candidate_key: "manifold.pluckedString",
            candidate_name: "Plucked String",
        }).unwrap();
        assert!(s.replacement.is_some());
        let intents = reduce(&mut s, Action::CancelReplace).unwrap();
        assert!(intents.is_empty(), "cancel emits nothing");
        assert!(s.replacement.is_none());
        // Instances, editor draft, presets: every byte unchanged.
        assert_eq!(s.instances.len(), before.instances.len());
        for (a, b) in s.instances.iter().zip(before.instances.iter()) {
            assert_eq!(a.applied, b.applied);
        }
        let (ea, eb) = (s.editor.as_ref().unwrap(), before.editor.as_ref().unwrap());
        assert_eq!(ea.draft, eb.draft);
        assert_eq!(ea.undo.len(), eb.undo.len());
    }

    #[test]
    fn confirmed_replacement_claims_only_supplied_preservation() {
        let mut s = open();
        reduce(&mut s, Action::BeginReplace {
            instance: InstanceId(1),
            candidate_key: "manifold.pluckedString",
            candidate_name: "Plucked String",
        }).unwrap();
        // Nothing supplied: the intent must not claim preservation.
        let intents = reduce(&mut s, Action::ConfirmReplace).unwrap();
        assert_eq!(intents, vec![Intent::ReplaceInstance {
            instance: InstanceId(1),
            instrument_key: "manifold.pluckedString",
            preserve_clip_identity: false,
            preserve_midi: false,
        }], "unknown is not yes");
    }

    #[test]
    fn confirmed_replacement_with_supplied_preservation() {
        let mut s = open();
        reduce(&mut s, Action::BeginReplace {
            instance: InstanceId(1),
            candidate_key: "manifold.pluckedString",
            candidate_name: "Plucked String",
        }).unwrap();
        reduce(&mut s, Action::SupplyPreservation {
            instance: InstanceId(1),
            preservation: Preservation { clip_identity: Some(true), midi_notes: Some(128) },
        }).unwrap();
        let intents = reduce(&mut s, Action::ConfirmReplace).unwrap();
        assert_eq!(intents, vec![Intent::ReplaceInstance {
            instance: InstanceId(1),
            instrument_key: "manifold.pluckedString",
            preserve_clip_identity: true,
            preserve_midi: true,
        }]);
    }

    #[test]
    fn replace_of_missing_instance_refused() {
        let mut s = open();
        assert_eq!(
            reduce(&mut s, Action::BeginReplace {
                instance: InstanceId(99),
                candidate_key: "x",
                candidate_name: "x",
            }),
            Err(Refusal::Inert)
        );
        assert!(s.replacement.is_none());
    }




    #[test]
    fn dirty_instance_switch_requires_explicit_choice() {
        let mut s = open_two();
        reduce(&mut s, Action::SetExact { param: 0, value: 5.0 }).unwrap();
        // Switch to a second real handle: armed, not performed.
        reduce(&mut s, Action::OpenEditor(InstanceId(2))).unwrap();
        assert_eq!(s.editor.as_ref().unwrap().instance, InstanceId(1), "switch deferred");
        assert_eq!(s.pending_instance_switch, Some(InstanceId(2)));
        // Discard: draft is gone, fresh session at the target.
        reduce(&mut s, Action::ResolveInstanceSwitch { keep: false }).unwrap();
        assert_eq!(s.editor.as_ref().unwrap().instance, InstanceId(2));
        assert!(s.parked.is_empty(), "discarded, not parked");
    }

    #[test]
    fn kept_draft_resumes_exactly_on_return() {
        let mut s = open_two();
        reduce(&mut s, Action::SetExact { param: 0, value: 5.0 }).unwrap();
        reduce(&mut s, Action::OpenEditor(InstanceId(2))).unwrap();
        reduce(&mut s, Action::ResolveInstanceSwitch { keep: true }).unwrap();
        assert_eq!(s.editor.as_ref().unwrap().instance, InstanceId(2));
        assert!(s.parked.contains_key(&InstanceId(1)));
        // Return: instance 1's session is clean (no edits there yet) — wait,
        // it isn't: switching back must arm again if 2 is dirty. 2 is clean,
        // so the switch is direct and the parked draft resumes.
        reduce(&mut s, Action::OpenEditor(InstanceId(1))).unwrap();
        assert_eq!(s.editor.as_ref().unwrap().instance, InstanceId(1));
        assert_eq!(s.editor.as_ref().unwrap().draft[0], 5.0, "draft resumed byte-exact");
        assert!(s.parked.is_empty(), "resumed draft unparked");
    }

    #[test]
    fn parked_draft_goes_stale_through_host_replacement_and_never_applies() {
        let mut s = open_two();
        reduce(&mut s, Action::SetExact { param: 0, value: 5.0 }).unwrap();
        reduce(&mut s, Action::OpenEditor(InstanceId(2))).unwrap();
        reduce(&mut s, Action::ResolveInstanceSwitch { keep: true }).unwrap();
        // Host replaces instance 1 while its draft is parked.
        let mut applied = s.instances.iter().find(|i| i.id == InstanceId(1)).unwrap().applied;
        applied[0] = 9.0;
        reduce(&mut s, Action::HostReplaced {
            instance: InstanceId(1),
            revision: 42,
            applied,
        }).unwrap();
        assert!(s.parked[&InstanceId(1)].stale, "parked draft marked stale");
        // Resume: stale marking survives — never laundered by the handover.
        reduce(&mut s, Action::OpenEditor(InstanceId(1))).unwrap();
        assert!(s.editor.as_ref().unwrap().stale);
        assert_eq!(
            reduce(&mut s, Action::Apply),
            Err(Refusal::StaleDraft),
            "stale values never apply"
        );
    }

    #[test]
    fn record_disappearance_drops_parked_and_closes_session() {
        let mut s = open_two();
        reduce(&mut s, Action::SetExact { param: 0, value: 5.0 }).unwrap();
        reduce(&mut s, Action::OpenEditor(InstanceId(2))).unwrap();
        reduce(&mut s, Action::ResolveInstanceSwitch { keep: true }).unwrap();
        reduce(&mut s, Action::RemoveInstance(InstanceId(1))).unwrap();
        assert!(!s.parked.contains_key(&InstanceId(1)));
        // Reopening the vanished record refuses.
        assert_eq!(
            reduce(&mut s, Action::OpenEditor(InstanceId(1))),
            Err(Refusal::NoEditor)
        );
        // Removing the open record closes the session with a notice.
        reduce(&mut s, Action::RemoveInstance(InstanceId(2))).unwrap();
        assert!(s.editor.is_none());
        assert!(s.notice.is_some());
    }

    #[test]
    fn stale_redo_refused() {
        let mut s = open();
        reduce(&mut s, Action::SetExact { param: 0, value: 5.0 }).unwrap();
        reduce(&mut s, Action::Apply).unwrap();
        reduce(&mut s, Action::Undo).unwrap();
        assert!(!s.editor.as_ref().unwrap().redo.is_empty());
        let applied = s.instances.iter().find(|i| i.id == InstanceId(1)).unwrap().applied;
        reduce(&mut s, Action::HostReplaced {
            instance: InstanceId(1),
            revision: 99,
            applied,
        }).unwrap();
        assert_eq!(reduce(&mut s, Action::Redo), Err(Refusal::StaleDraft));
    }

    #[test]
    fn parking_is_bounded() {
        let mut s = open_two();
        // Park drafts for instances 1..=4 then a fifth; bound is PARKED_LIMIT.
        for n in 1..=4u64 {
            reduce(&mut s, Action::SetExact { param: 0, value: 4.0 + n as f32 * 0.1 }).unwrap();
            let next = InstanceId(n + 1);
            reduce(&mut s, Action::OpenEditor(next)).unwrap();
            reduce(&mut s, Action::ResolveInstanceSwitch { keep: true }).unwrap();
        }
        assert!(s.parked.len() <= PARKED_LIMIT);
    }


    #[test]
    fn descriptor_identity_mismatch_refuses_mutation_and_recovers() {
        let mut s = open();
        let certified = crate::manifold::descriptor::set_identity(
            &crate::manifold::descriptor::plucked_string_set(),
        );
        reduce(&mut s, Action::SupplyDescriptorIdentity {
            instance: InstanceId(1),
            identity: certified.wrapping_add(1),
        }).unwrap();
        assert_eq!(
            reduce(&mut s, Action::SetExact { param: 0, value: 5.0 }),
            Err(Refusal::DescriptorMismatch),
            "mismatched set: mutation refuses rather than reinterpreting"
        );
        // Host restores the certified set: mutation resumes.
        reduce(&mut s, Action::SupplyDescriptorIdentity {
            instance: InstanceId(1),
            identity: certified,
        }).unwrap();
        assert!(reduce(&mut s, Action::SetExact { param: 0, value: 5.0 }).is_ok());
    }

    #[test]
    fn no_fabricated_feedback_or_automation_badges() {
        let s = open();
        let editor = s.editor.as_ref().unwrap();
        assert!(editor.feedback.is_none(), "no feedback without supply");
        assert!(editor.lanes.is_empty(), "no lane badges without supply");
        assert!(editor.modulation.is_empty(), "no modulation without supply");
        assert!(!editor.modulation_connected);
    }


    #[test]
    fn inert_affordances_emit_navigation_and_copy_without_execution() {
        let mut s = open();
        reduce(&mut s, Action::SetHealth {
            instance: InstanceId(1),
            health: Health::Missing,
        }).unwrap();
        let before = s.instances.iter().find(|i| i.id == InstanceId(1)).unwrap().applied;
        let nav = reduce(&mut s, Action::RequestMidiNavigation).unwrap();
        assert_eq!(nav, vec![Intent::OpenMidiEditor { instance: InstanceId(1) }]);
        let copy = reduce(&mut s, Action::RequestStateCopy).unwrap();
        assert_eq!(copy, vec![Intent::SaveStateCopy { instance: InstanceId(1) }]);
        // Original state bytes preserved exactly through everything.
        let after = s.instances.iter().find(|i| i.id == InstanceId(1)).unwrap().applied;
        assert_eq!(before, after, "state bytes byte-exact");
    }

    #[test]
    fn inert_instance_preserves_bytes_through_host_churn() {
        let mut s = open();
        reduce(&mut s, Action::SetHealth {
            instance: InstanceId(1),
            health: Health::Incompatible { reason: "test".to_owned() },
        }).unwrap();
        let before = s.instances.iter().find(|i| i.id == InstanceId(1)).unwrap().applied;
        // Mutations refuse while inert.
        assert_eq!(
            reduce(&mut s, Action::SetExact { param: 0, value: 9.9 }),
            Err(Refusal::Inert)
        );
        let after = s.instances.iter().find(|i| i.id == InstanceId(1)).unwrap().applied;
        assert_eq!(before, after);
    }


    #[test]
    fn catalog_refresh_preserves_favorites_by_identity_across_reorder() {
        let mut s = open();
        // Favorite "Long ring" (index 1).
        reduce(&mut s, Action::ToggleFavorite(1)).unwrap();
        assert!(s.favorite_keys.contains("long-ring"));
        // Refresh with adversarial order: long-ring now at index 0.
        let base = s.presets[0].values;
        let refreshed = vec![
            Preset {
                key: "long-ring".to_owned(),
                name: "Long ring".to_owned(),
                values: base,
                favorite: false,
            },
            Preset {
                key: "factory-default".to_owned(),
                name: "Factory default".to_owned(),
                values: base,
                favorite: false,
            },
        ];
        reduce(&mut s, Action::RefreshCatalog { presets: refreshed }).unwrap();
        assert!(s.presets[0].favorite, "long-ring favorite survives at new position");
        assert!(s.presets[1].favorite, "factory-default favorite survives too");
        assert!(s.favorite_keys.contains("long-ring"));
    }

    #[test]
    fn catalog_refresh_vanished_presets_lose_mirror_but_key_set_endures() {
        let mut s = open();
        reduce(&mut s, Action::ToggleFavorite(1)).unwrap();
        // Refresh without long-ring at all.
        let base = s.presets[0].values;
        let refreshed = vec![Preset {
            key: "factory-default".to_owned(),
            name: "Factory default".to_owned(),
            values: base,
            favorite: false,
        }];
        reduce(&mut s, Action::RefreshCatalog { presets: refreshed }).unwrap();
        assert_eq!(s.presets.len(), 1);
        assert!(s.favorite_keys.contains("long-ring"),
            "identity endures — a later refresh reinstating the key restores the favorite");
        // Reintroduce: favorite returns.
        let mut restored = s.presets.clone();
        restored.push(Preset {
            key: "long-ring".to_owned(),
            name: "Long ring".to_owned(),
            values: base,
            favorite: false,
        });
        reduce(&mut s, Action::RefreshCatalog { presets: restored }).unwrap();
        assert!(s.presets[1].favorite, "favorite restored when key returns");
    }

    #[test]
    fn catalog_refresh_disarms_position_based_switch() {
        let mut s = open();
        reduce(&mut s, Action::SetExact { param: 0, value: 5.0 }).unwrap();
        reduce(&mut s, Action::SelectPreset(1)).unwrap();
        assert!(s.editor.as_ref().unwrap().pending_switch.is_some());
        let refreshed = s.presets.clone();
        reduce(&mut s, Action::RefreshCatalog { presets: refreshed }).unwrap();
        assert!(s.editor.as_ref().unwrap().pending_switch.is_none(),
            "armed switch disarmed explicitly — never redirected to a different preset");
        assert!(s.notice.is_some());
    }

    #[test]
    fn catalog_refresh_preserves_search_and_cursor_bounded() {
        let mut s = open();
        s.preset_search.replace_text("ring");
        let snapshot = s.presets.clone();
        reduce(&mut s, Action::RefreshCatalog { presets: snapshot }).unwrap();
        assert_eq!(s.preset_search.text, "ring", "search is musician state, never reset");
        assert!(s.list_cursor < s.visible_presets().len().max(1));
    }

    #[test]
    fn waveform_region_navigation_exact() {
        let mut s = open();
        // No data: navigation refuses honestly.
        assert_eq!(
            reduce(&mut s, Action::SetRegion { start: 0, end: 10 }),
            Err(Refusal::BadRegion)
        );
        let peaks = generated_fixture_peaks(64, 48000);
        reduce(&mut s, Action::SupplyWaveform {
            instance: InstanceId(1),
            sample_count: 48000,
            peaks,
        }).unwrap();
        // Exact set inside data emits the typed intent.
        let intents = reduce(&mut s, Action::SetRegion { start: 1000, end: 2000 }).unwrap();
        assert_eq!(intents, vec![Intent::SetRegion {
            instance: InstanceId(1),
            start: 1000,
            end: 2000,
        }]);
        // Outside data refuses without mutating.
        assert_eq!(
            reduce(&mut s, Action::SetRegion { start: 1000, end: 99999 }),
            Err(Refusal::BadRegion)
        );
        assert_eq!(s.editor.as_ref().unwrap().waveform.as_ref().unwrap().region, (1000, 2000));
        // Nudges clamp at boundaries.
        assert!(reduce(&mut s, Action::NudgeRegion { edge_start: true, delta: -5000 }).is_err());
        let intents = reduce(&mut s, Action::NudgeRegion { edge_start: false, delta: 500 }).unwrap();
        assert_eq!(intents.len(), 1);
        assert_eq!(s.editor.as_ref().unwrap().waveform.as_ref().unwrap().region, (1000, 2500));
    }

    #[test]
    fn waveform_view_scroll_and_zoom_clamped() {
        let mut s = open();
        reduce(&mut s, Action::SupplyWaveform {
            instance: InstanceId(1),
            sample_count: 48000,
            peaks: generated_fixture_peaks(64, 48000),
        }).unwrap();
        reduce(&mut s, Action::ZoomView(0.25)).unwrap();
        let view = s.editor.as_ref().unwrap().waveform.as_ref().unwrap().view;
        assert_eq!(view.1 - view.0, 12000, "quarter width");
        reduce(&mut s, Action::ScrollView(10.0)).unwrap();
        let view = s.editor.as_ref().unwrap().waveform.as_ref().unwrap().view;
        assert_eq!(view.1, 48000, "clamped at end");
        reduce(&mut s, Action::ScrollView(-10.0)).unwrap();
        let view = s.editor.as_ref().unwrap().waveform.as_ref().unwrap().view;
        assert_eq!(view.0, 0, "clamped at start");
        reduce(&mut s, Action::ZoomView(100.0)).unwrap();
        let view = s.editor.as_ref().unwrap().waveform.as_ref().unwrap().view;
        assert_eq!(view, (0, 48000), "zoom out saturates at full data");
    }

    #[test]
    fn modulation_only_supplied_finite_known_keys() {
        let mut s = open();
        let supply = |s: &mut State, key, value| reduce(s, Action::SupplyModulation {
            instance: InstanceId(1), key, value, stamp: 1,
        });
        supply(&mut s, "decay", 0.42).unwrap();
        assert_eq!(s.editor.as_ref().unwrap().modulation["decay"].value, 0.42);
        supply(&mut s, "bogus", 1.0).unwrap();
        assert!(!s.editor.as_ref().unwrap().modulation.contains_key("bogus"), "unknown dropped");
        supply(&mut s, "decay", f32::NAN).unwrap();
        assert_eq!(s.editor.as_ref().unwrap().modulation["decay"].value, 0.42, "non-finite dropped");
        assert!(!s.editor.as_ref().unwrap().modulation_connected, "disconnected until host says live");
        reduce(&mut s, Action::ModulationConnected { instance: InstanceId(1), connected: true }).unwrap();
        assert!(s.editor.as_ref().unwrap().modulation_connected);
    }

    #[test]
    fn automation_discovery_covers_exactly_decay_and_brightness() {
        assert!(automatable_first("decay"));
        assert!(automatable_first("brightness"));
        for p in PARAMS.iter() {
            if !["decay", "brightness"].contains(&p.key) {
                assert!(!automatable_first(p.key), "{} not in initial surface", p.key);
            }
        }
    }

    #[test]
    fn lane_state_only_when_supplied() {
        let mut s = open();
        assert!(s.editor.as_ref().unwrap().lanes.is_empty(), "nothing fabricated");
        reduce(&mut s, Action::SupplyLane {
            instance: InstanceId(1),
            key: "decay",
            lane: Lane { exists: true, active: true, supplied_value: Some(3.1), stamp: 1 },
        }).unwrap();
        let lane = s.editor.as_ref().unwrap().lanes.get("decay").unwrap();
        assert!(lane.active);
        // Base edits stay base: the draft is untouched by lane supply.
        assert_eq!(s.editor.as_ref().unwrap().draft[0], 2.5);
        reduce(&mut s, Action::SetExact { param: 0, value: 5.0 }).unwrap();
        assert_eq!(s.editor.as_ref().unwrap().draft[0], 5.0, "base editable while lane active");
    }

    #[test]
    fn writeback_round_trips_through_core_state() {
        let mut s = open();
        reduce(&mut s, Action::SetExact { param: 0, value: 5.0 }).unwrap();
        reduce(&mut s, Action::Apply).unwrap();
        let applied = s.instance(InstanceId(1)).unwrap().applied;
        let json = descriptor::write_core_state(&applied);
        let reparsed = descriptor::parse_core_state(&json).unwrap();
        assert_eq!(applied, reparsed);
    }
}
