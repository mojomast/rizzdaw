//! Host-neutral live adapter runtime for Forge.
//!
//! This module owns the prepared-generation, parameter-bank, event-routing,
//! bounded control-input and render-state machinery shared by external host
//! adapters. It deliberately reuses the canonical [`ForgeNode`] DSP/renderer:
//! no synthesis, voice rendering, recipe generation or score behavior is
//! duplicated here.
//!
//! Threading contract: control threads construct generations and call
//! [`GenerationExchange::publish`]/reclamation; exactly one serialized host
//! audio-processing lane may access the active generation through the unsafe
//! exchange methods. The audio callback must never publish or retire directly.

use crate::{
    forge_node::{ForgeNode, Hooks, LiveEvent, LiveGate},
    forge_patch::{RecipeBanks, table_references},
};
use rizz_core::{ConstantTempoMap, TempoBpm};
use rizz_dsp::forge::{
    params::DESCRIPTORS,
    presets,
    recipes::{self, CATALOG_VERSION},
};
use serde::de::{self, MapAccess, SeqAccess, Visitor};
use std::{
    cell::UnsafeCell,
    ptr::null_mut,
    sync::{
        Arc,
        atomic::{
            AtomicPtr, AtomicU64,
            Ordering::{AcqRel, Acquire, Relaxed, Release},
        },
    },
};

// Canonical host-independent control positions. Numeric host parameter IDs
// remain adapter-local mappings; these indices describe the shared semantic
// bank order used by prepared generations and session state.
pub const WHEEL: usize = 7;
pub const PRESSURE: usize = 8;
pub const BEND: usize = 9;
pub const SUSTAIN: usize = 10;
pub const ALL_NOTES_OFF: usize = 11;
pub const PANIC: usize = 12;
pub const PROGRAM: usize = 13;
pub const PARAM_COUNT: usize = 14;
pub const MAX_POINTS: usize = 128;
pub const MAX_HOST_EVENTS: usize = 256;
// Sustain, all-notes-off and panic each have an independent point queue
// and can each add one initial edge before their first explicit point.
pub const MAX_CONTROL_EVENTS: usize = 3 * (MAX_POINTS + 1);
// Each host note-on can produce one attack and at most one eventual
// release (including retriggers and steals). Up to 32 carried lanes can
// also release. Host panic consumes a host event; automation panic does
// not, so reserve its whole queue separately. No growth on the callback.
pub const MAX_LIVE_EVENTS: usize = 2 * MAX_HOST_EVENTS + 32 + MAX_POINTS + 1;

pub fn normalized(index: usize, value: f64) -> f64 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        default_normalized(index)
    }
}

pub fn program_count() -> usize {
    presets::ALL.len()
}

pub fn program_steps() -> i32 {
    program_count().saturating_sub(1) as i32
}

pub fn normalized_program(index: usize) -> f64 {
    if program_count() <= 1 {
        0.
    } else {
        index as f64 / program_steps() as f64
    }
}

pub fn program_index_for_normalized(value: f64) -> usize {
    if !value.is_finite() || program_count() == 0 {
        return 0;
    }
    ((value.clamp(0., 1.) * program_steps() as f64).round() as usize)
        .min(program_count().saturating_sub(1))
}

pub fn factory_program_index() -> usize {
    presets::ALL
        .iter()
        .position(|preset| preset.name == "Wobble 1/8T")
        .unwrap_or(0)
}

pub fn default_normalized(index: usize) -> f64 {
    match index {
        0..=6 => DESCRIPTORS[index]
            .normalize(f64::from(DESCRIPTORS[index].default))
            .unwrap_or(0.),
        BEND => 0.5,
        PROGRAM => normalized_program(factory_program_index()),
        _ => 0.,
    }
}

pub fn patch_parameters(raw: &str) -> [f64; PARAM_COUNT] {
    let mut values = std::array::from_fn(default_normalized);
    if let Ok(json) = serde_json::from_str::<serde_json::Value>(raw) {
        if let Some(program) = json
            .get("preset")
            .and_then(|v| v.as_str())
            .and_then(|name| presets::ALL.iter().position(|preset| preset.name == name))
        {
            values[PROGRAM] = normalized_program(program);
        }
        if let Some(set) = json.get("set").and_then(|v| v.as_object()) {
            for index in 0..7 {
                if let Some(value) = set
                    .get(DESCRIPTORS[index].key)
                    .and_then(|v| v.as_f64())
                    .filter(|v| (0.0..=1.0).contains(v))
                {
                    values[index] = value;
                }
            }
        }
    }
    values
}

pub fn factory_patch() -> String {
    presets::find("Wobble 1/8T")
        .expect("canonical factory preset")
        .patch_json()
}

/// Error classification for host-neutral preparation and session-state input.
/// Adapter control code treats every variant as a rejection before mutation;
/// distinctions exist for diagnostics and future migration hooks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForgeLiveError {
    /// Patch JSON or render preparation could not be bound through the
    /// canonical Forge patch path.
    InvalidPatch,
    /// Session envelope fields, parameter representation or portable recipe
    /// identity failed validation.
    InvalidSessionState,
}

impl std::fmt::Display for ForgeLiveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidPatch => f.write_str("invalid Forge patch or preparation input"),
            Self::InvalidSessionState => f.write_str("invalid Forge session state"),
        }
    }
}

impl std::error::Error for ForgeLiveError {}

pub struct AutomationBlock {
    pub points: [[(i32, f64); MAX_POINTS]; PARAM_COUNT],
    pub count: [usize; PARAM_COUNT],
    pub initial: [f64; PARAM_COUNT],
    /// Serialized adapter-local channel-pressure overlay for one block. This
    /// is performance input parallel to host automation, never a parameter
    /// writeback value; `None` preserves the host automation lane exactly.
    pub pressure_override: Option<f64>,
}

impl Default for AutomationBlock {
    fn default() -> Self {
        Self::new()
    }
}

impl AutomationBlock {
    pub fn new() -> Self {
        Self {
            points: [[(0, 0.); MAX_POINTS]; PARAM_COUNT],
            count: [0; PARAM_COUNT],
            initial: [0.; PARAM_COUNT],
            pressure_override: None,
        }
    }

    pub fn reset(&mut self, params: &[AtomicU64; PARAM_COUNT]) {
        self.count = [0; PARAM_COUNT];
        self.initial = std::array::from_fn(|i| f64::from_bits(params[i].load(Relaxed)));
        self.pressure_override = None;
    }

    pub fn push(&mut self, index: usize, offset: i32, value: f64, frames: i32) {
        if self.count[index] < MAX_POINTS
            && (0..frames.max(1)).contains(&offset)
            && (0.0..=1.0).contains(&value)
        {
            self.points[index][self.count[index]] = (offset, value);
            self.count[index] += 1;
        }
    }

    pub fn value_at(&self, index: usize, frame: i32) -> f64 {
        let count = self.count[index];
        let valid = &self.points[index][..count];
        let mut previous = (-1, self.initial[index]);
        for &(offset, value) in valid.iter().take_while(|p| p.0 <= frame) {
            previous = (offset, value);
        }
        let Some(&(end, target)) = valid.iter().find(|p| p.0 > frame) else {
            return previous.1;
        };
        let (start, value) = previous;
        if end == start {
            target
        } else {
            value + (target - value) * f64::from(frame - start) / f64::from(end - start)
        }
    }

    pub fn final_value(&self, index: usize, frames: i32) -> f64 {
        self.value_at(index, frames.saturating_sub(1).max(0))
    }
}

pub struct ControlHook<'a> {
    automation: &'a AutomationBlock,
    cursors: [usize; PARAM_COUNT],
    previous: [(i32, f64); PARAM_COUNT],
    frame: i32,
}

impl<'a> ControlHook<'a> {
    pub fn new(automation: &'a AutomationBlock) -> Self {
        Self {
            automation,
            cursors: [0; PARAM_COUNT],
            previous: std::array::from_fn(|i| (-1, automation.initial[i])),
            frame: 0,
        }
    }

    fn value(&mut self, index: usize, frame: i32) -> f64 {
        let count = self.automation.count[index];
        while self.cursors[index] < count
            && self.automation.points[index][self.cursors[index]].0 <= frame
        {
            self.previous[index] = self.automation.points[index][self.cursors[index]];
            self.cursors[index] += 1;
        }
        let (start, value) = self.previous[index];
        if self.cursors[index] < count {
            let (end, target) = self.automation.points[index][self.cursors[index]];
            if end != start {
                return value
                    + (target - value) * f64::from(frame - start) / f64::from(end - start);
            }
        }
        value
    }
}

impl Hooks for ControlHook<'_> {
    fn controls(&mut self, inputs: &mut [rizz_dsp::forge::matrix::TrackInput; 7]) {
        let frame = self.frame;
        for (index, input) in inputs.iter_mut().enumerate().take(7) {
            let x = self.value(index, frame);
            if let Some(plain) = DESCRIPTORS[index].denormalize(x) {
                // Canonical patch binding stores these controls as f32 DSP values.
                // Quantize the host plain value through the same representation;
                // otherwise an untouched factory patch would differ numerically
                // between native Forge and the adapter.
                input.base_plain = f64::from(plain as f32);
                input.offset = 0.;
            }
        }
        self.frame += 1;
    }

    fn performance(&mut self) -> [f32; 3] {
        let frame = self.frame.saturating_sub(1);
        [
            self.value(WHEEL, frame) as f32,
            (self.value(BEND, frame) * 2. - 1.) as f32,
            self.value(PRESSURE, frame) as f32,
        ]
    }

    fn pressure_override(&mut self) -> Option<f32> {
        self.automation.pressure_override.map(|value| value as f32)
    }
}

#[derive(Clone, Copy, Debug)]
pub enum AdapterEvent {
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
    AllNotesOff {
        sample: u32,
    },
    Panic {
        sample: u32,
    },
}

impl AdapterEvent {
    pub fn sample(self) -> u32 {
        match self {
            Self::NoteOn { sample, .. }
            | Self::NoteOff { sample, .. }
            | Self::Sustain { sample, .. }
            | Self::AllNotesOff { sample }
            | Self::Panic { sample } => sample,
        }
    }
}

pub struct Lanes {
    pub key_lane: [u8; 2048],
    pub lane_key: [u16; 32],
    pub lane_note_id: [i32; 32],
    pub lane_age: [u64; 32],
    pub sustained: [bool; 32],
    pub sustain: bool,
    pub serial: u64,
}

impl Default for Lanes {
    fn default() -> Self {
        Self::new()
    }
}

fn plugin_generated_note_id(note_id: i32) -> bool {
    (-10000..=-1000).contains(&note_id)
}

impl Lanes {
    pub fn new() -> Self {
        Self {
            key_lane: [u8::MAX; 2048],
            lane_key: [u16::MAX; 32],
            lane_note_id: [-1; 32],
            lane_age: [0; 32],
            sustained: [false; 32],
            sustain: false,
            serial: 0,
        }
    }

    pub fn key(channel: u8, pitch: u8) -> usize {
        usize::from(channel.min(15)) * 128 + usize::from(pitch.min(127))
    }

    pub fn clear(&mut self) {
        self.key_lane.fill(u8::MAX);
        self.lane_key.fill(u16::MAX);
        self.lane_note_id.fill(-1);
        self.sustained.fill(false);
    }

    pub fn lane_for(&self, key: usize, note_id: i32) -> u8 {
        // Non-negative IDs are host-owned exact identities. VST3 additionally
        // reserves -10000..=-1000 for plug-in-generated identities; adapter
        // audition playback depends on the same exact matching there. Other
        // negative values remain the historical same-key wildcard behavior,
        // with -1 as the ordinary no-ID sentinel.
        let exact_identity = note_id >= 0 || plugin_generated_note_id(note_id);
        if exact_identity {
            return (0..32)
                .find(|&lane| {
                    // A key-up transfers ownership to the pedal. A new key
                    // can reuse the host ID while that lane is still audible.
                    self.lane_key[lane] == key as u16
                        && self.lane_note_id[lane] == note_id
                        && !self.sustained[lane]
                })
                .map_or(u8::MAX, |lane| lane as u8);
        }
        self.key_lane[key]
    }

    pub fn release_lane(&mut self, lane: u8) {
        let key = self.lane_key[usize::from(lane)];
        if key != u16::MAX {
            let key = usize::from(key).min(2047);
            if self.key_lane[key] == lane {
                self.key_lane[key] = u8::MAX;
            }
        }
        self.lane_key[usize::from(lane)] = u16::MAX;
        self.lane_note_id[usize::from(lane)] = -1;
    }

    pub fn allocate(&mut self, key: usize, note_id: i32) -> (u8, Option<u8>) {
        self.serial = self.serial.wrapping_add(1);
        let lane = if let Some(free) = self.lane_key.iter().position(|&k| k == u16::MAX) {
            free as u8
        } else {
            self.lane_age
                .iter()
                .enumerate()
                .min_by_key(|(_, age)| **age)
                .map(|(lane, _)| lane as u8)
                .unwrap_or(0)
        };
        let old = (self.lane_key[usize::from(lane)] != u16::MAX).then_some(lane);
        if let Some(old_key) = self
            .lane_key
            .get(usize::from(lane))
            .copied()
            .filter(|&k| k != u16::MAX)
        {
            let old_key = usize::from(old_key).min(2047);
            if self.key_lane[old_key] == lane {
                self.key_lane[old_key] = u8::MAX;
            }
        }
        self.lane_key[usize::from(lane)] = key as u16;
        self.lane_note_id[usize::from(lane)] = note_id;
        self.lane_age[usize::from(lane)] = self.serial;
        self.key_lane[key] = lane;
        (lane, old)
    }
}

pub struct RenderState {
    pub node: Option<ForgeNode>,
    pub positions: Vec<i64>,
    pub adapter_events: Vec<AdapterEvent>,
    pub control_events: Vec<AdapterEvent>,
    pub live_events: Vec<LiveEvent>,
    pub automation: AutomationBlock,
    pub lanes: Lanes,
    pub all_notes_level: bool,
    pub panic_level: bool,
    pub frame: i64,
    pub dropped_events: u64,
    pub dropped_adapter_events: u64,
    pub dropped_live_events: u64,
    pub reset_generation: u64,
}

impl Default for RenderState {
    fn default() -> Self {
        Self::new()
    }
}

fn fill_live_positions(positions: &mut [i64], base: i64, cycle: Option<(i64, i64)>) -> i64 {
    let valid_cycle = cycle.filter(|&(start, end)| end > start);
    let mut position = if let Some((start, end)) = valid_cycle
        && base >= end
    {
        let cycle_len = i128::from(end) - i128::from(start);
        let offset = (i128::from(base) - i128::from(end)) % cycle_len;
        (i128::from(start) + offset) as i64
    } else {
        base
    };
    for slot in positions {
        *slot = position;
        position = if let Some((start, end)) = valid_cycle {
            if position == end - 1 {
                start
            } else {
                position.wrapping_add(1)
            }
        } else {
            position.wrapping_add(1)
        };
    }
    position
}

impl RenderState {
    pub fn new() -> Self {
        Self {
            node: None,
            positions: Vec::new(),
            adapter_events: Vec::with_capacity(MAX_HOST_EVENTS),
            control_events: Vec::with_capacity(MAX_CONTROL_EVENTS),
            live_events: Vec::with_capacity(MAX_LIVE_EVENTS),
            automation: AutomationBlock::new(),
            lanes: Lanes::new(),
            all_notes_level: false,
            panic_level: false,
            frame: 0,
            dropped_events: 0,
            dropped_adapter_events: 0,
            dropped_live_events: 0,
            reset_generation: 0,
        }
    }

    pub fn prepared(node: ForgeNode, maxblock: usize) -> Self {
        let mut state = Self::new();
        state.node = Some(node);
        state.positions.resize(maxblock, 0);
        state
    }
}

/// One host-visible parameter bank. A bank belongs to exactly one prepared
/// render generation. Audio automation writeback uses the bank captured with
/// the active render at the block boundary, so writes belonging to an outgoing
/// generation can never reach its replacement.
pub struct ParameterBank {
    pub values: [AtomicU64; PARAM_COUNT],
}

impl ParameterBank {
    pub fn new(values: [f64; PARAM_COUNT]) -> Self {
        Self {
            values: std::array::from_fn(|index| {
                AtomicU64::new(normalized(index, values[index]).to_bits())
            }),
        }
    }
}

/// Render state and its matching parameter bank are transferred as one
/// generation. Control preparation owns the box until publication; after the
/// block-boundary swap the audio callback owns it until retirement.
pub struct Generation {
    pub render: RenderState,
    pub params: Arc<ParameterBank>,
    /// Opt-in handoff for structural replacements whose patch intentionally
    /// preserves the current dynamic control overlay. At adoption, final
    /// values from lanes with explicit writeback in the outgoing generation's
    /// last control block are carried into this bank before its first render.
    /// Preset/program replacements leave this false so their authored values
    /// remain authoritative.
    pub carry_writeback_values: bool,
    /// Shared writeback epochs captured at publication. A lane is carried only
    /// when the outgoing generation advanced after that capture; otherwise the
    /// incoming prepared/controller value is newer than the old writeback.
    pub carry_writeback_sequences: [u64; PARAM_COUNT],
}

impl Generation {
    pub fn with_bank(params: Arc<ParameterBank>) -> Self {
        Self {
            render: RenderState::new(),
            params,
            carry_writeback_values: false,
            carry_writeback_sequences: [0; PARAM_COUNT],
        }
    }

    pub fn new(values: [f64; PARAM_COUNT]) -> Self {
        Self::with_bank(Arc::new(ParameterBank::new(values)))
    }

    pub fn prepared(node: ForgeNode, maxblock: usize, values: [f64; PARAM_COUNT]) -> Self {
        Self {
            render: RenderState::prepared(node, maxblock),
            params: Arc::new(ParameterBank::new(values)),
            carry_writeback_values: false,
            carry_writeback_sequences: [0; PARAM_COUNT],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecipeStateClass {
    /// State carried exact portable recipe identities matching this catalog.
    Exact,
    /// Older state omitted the complete recipe identity object. It may load
    /// for compatibility, but exact sonic parity must not be inferred from
    /// recipe names alone.
    Legacy,
}

fn recipe_identity_json(name: &str) -> Option<serde_json::Value> {
    let identity = recipes::identity(name)?;
    Some(serde_json::json!({
        "name": identity.name,
        "revision": identity.revision,
        "catalog_version": identity.catalog_version,
    }))
}

fn recipe_identities_json(patch: &str) -> Option<serde_json::Value> {
    let [osc1, osc2] = table_references(patch).ok()?;
    Some(serde_json::json!({
        "osc1": recipe_identity_json(&osc1)?,
        "osc2": recipe_identity_json(&osc2)?,
    }))
}

fn validate_recipe_identities(
    state: &serde_json::Value,
    patch: &str,
) -> Result<RecipeStateClass, ForgeLiveError> {
    let actual = table_references(patch).map_err(|_| ForgeLiveError::InvalidSessionState)?;
    let Some(recipes_field) = state.get("recipes") else {
        // Older v1 envelopes predate portable recipe identity. They are not
        // malformed, but they are compatibility/legacy state rather than proof
        // of exact recipe-revision parity.
        return Ok(RecipeStateClass::Legacy);
    };
    let entries = recipes_field
        .as_object()
        .ok_or(ForgeLiveError::InvalidSessionState)?;
    if entries.len() != 2 {
        return Err(ForgeLiveError::InvalidSessionState);
    }
    for (slot, actual_name) in [("osc1", &actual[0]), ("osc2", &actual[1])] {
        let entry = entries
            .get(slot)
            .and_then(|v| v.as_object())
            .ok_or(ForgeLiveError::InvalidSessionState)?;
        if entry.len() != 3 {
            return Err(ForgeLiveError::InvalidSessionState);
        }
        let name = entry
            .get("name")
            .and_then(|v| v.as_str())
            .ok_or(ForgeLiveError::InvalidSessionState)?;
        let revision = entry
            .get("revision")
            .and_then(|v| v.as_u64())
            .and_then(|v| u32::try_from(v).ok())
            .ok_or(ForgeLiveError::InvalidSessionState)?;
        let catalog_version = entry
            .get("catalog_version")
            .and_then(|v| v.as_u64())
            .and_then(|v| u32::try_from(v).ok())
            .ok_or(ForgeLiveError::InvalidSessionState)?;
        if name != actual_name {
            return Err(ForgeLiveError::InvalidSessionState);
        }
        let identity = recipes::identity(name).ok_or(ForgeLiveError::InvalidSessionState)?;
        // Only exact current semantic revisions are canonical restores. There
        // is no owner-approved migration mapping yet, so unknown or differing
        // revisions are rejected instead of silently claiming parity.
        if revision != identity.revision || catalog_version != CATALOG_VERSION {
            return Err(ForgeLiveError::InvalidSessionState);
        }
    }
    Ok(RecipeStateClass::Exact)
}

struct StrictJson(serde_json::Value);

struct StrictJsonVisitor;

impl<'de> serde::Deserialize<'de> for StrictJson {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        deserializer.deserialize_any(StrictJsonVisitor)
    }
}

impl<'de> Visitor<'de> for StrictJsonVisitor {
    type Value = StrictJson;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("JSON with unique object keys")
    }

    fn visit_bool<E>(self, value: bool) -> Result<Self::Value, E> {
        Ok(StrictJson(serde_json::Value::Bool(value)))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E> {
        Ok(StrictJson(serde_json::Value::Number(value.into())))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E> {
        Ok(StrictJson(serde_json::Value::Number(value.into())))
    }

    fn visit_f64<E>(self, value: f64) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        let number = serde_json::Number::from_f64(value)
            .ok_or_else(|| de::Error::custom("non-finite JSON number"))?;
        Ok(StrictJson(serde_json::Value::Number(number)))
    }

    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E> {
        Ok(StrictJson(serde_json::Value::String(value.to_owned())))
    }

    fn visit_string<E>(self, value: String) -> Result<Self::Value, E> {
        Ok(StrictJson(serde_json::Value::String(value)))
    }

    fn visit_none<E>(self) -> Result<Self::Value, E> {
        Ok(StrictJson(serde_json::Value::Null))
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(StrictJson(serde_json::Value::Null))
    }

    fn visit_seq<A>(self, mut access: A) -> Result<Self::Value, A::Error>
    where
        A: SeqAccess<'de>,
    {
        let mut values = Vec::new();
        while let Some(StrictJson(value)) = access.next_element::<StrictJson>()? {
            values.push(value);
        }
        Ok(StrictJson(serde_json::Value::Array(values)))
    }

    fn visit_map<A>(self, mut access: A) -> Result<Self::Value, A::Error>
    where
        A: MapAccess<'de>,
    {
        let mut object = serde_json::Map::new();
        while let Some(key) = access.next_key::<String>()? {
            if object.contains_key(&key) {
                return Err(de::Error::custom(format!(
                    "duplicate JSON object key {key:?}"
                )));
            }
            let StrictJson(value) = access.next_value::<StrictJson>()?;
            object.insert(key, value);
        }
        Ok(StrictJson(serde_json::Value::Object(object)))
    }
}

/// Decoded host-neutral session state. Adapters remain responsible only for
/// reading and writing their format-specific byte streams.
pub struct SessionState {
    pub patch_json: String,
    pub params: [f64; PARAM_COUNT],
    pub recipe_state: RecipeStateClass,
}

/// Encode the self-contained session contract shared by external adapters.
/// Legacy-classified runtime state intentionally omits the identity object so
/// saving cannot silently rewrite it into exact revision parity.
pub fn encode_session_state(
    patch_json: &str,
    params: [f64; PARAM_COUNT],
    recipe_state: RecipeStateClass,
) -> Result<String, ForgeLiveError> {
    let recipes = if recipe_state == RecipeStateClass::Exact {
        Some(recipe_identities_json(patch_json).ok_or(ForgeLiveError::InvalidSessionState)?)
    } else {
        None
    };
    let mut state = serde_json::Map::new();
    state.insert("version".into(), serde_json::json!(1));
    state.insert("patch".into(), serde_json::json!(patch_json));
    state.insert("params".into(), serde_json::json!(params));
    if let Some(recipes) = recipes {
        state.insert("recipes".into(), recipes);
    }
    Ok(serde_json::Value::Object(state).to_string())
}

/// Decode and classify session bytes without mutating any live adapter state.
/// Whole recipe-field absence is legacy compatibility state; malformed,
/// partial, unknown or mismatched identity is rejected.
pub fn decode_session_state(bytes: &[u8]) -> Result<SessionState, ForgeLiveError> {
    if bytes.len() > 192 * 1024 {
        return Err(ForgeLiveError::InvalidSessionState);
    }
    let state = serde_json::from_slice::<StrictJson>(bytes)
        .map_err(|_| ForgeLiveError::InvalidSessionState)?
        .0;
    if state.get("version").and_then(|v| v.as_u64()) != Some(1) {
        return Err(ForgeLiveError::InvalidSessionState);
    }
    let patch = state
        .get("patch")
        .and_then(|v| v.as_str())
        .filter(|s| s.len() <= 128 * 1024)
        .ok_or(ForgeLiveError::InvalidSessionState)?;
    let mut values = patch_parameters(patch);
    let saved = state
        .get("params")
        .and_then(|v| v.as_array())
        .ok_or(ForgeLiveError::InvalidSessionState)?;
    if saved.len() > PARAM_COUNT {
        return Err(ForgeLiveError::InvalidSessionState);
    }
    for (index, value) in saved.iter().enumerate() {
        let Some(value) = value.as_f64().filter(|v| (0.0..=1.0).contains(v)) else {
            return Err(ForgeLiveError::InvalidSessionState);
        };
        values[index] = value;
    }
    let recipe_state = validate_recipe_identities(&state, patch)?;
    Ok(SessionState {
        patch_json: patch.to_owned(),
        params: values,
        recipe_state,
    })
}

pub struct ControlState {
    pub patch_json: String,
    pub current_params: Arc<ParameterBank>,
    pub banks: RecipeBanks,
    pub sample_rate: u32,
    pub maxblock: usize,
    pub dirty: bool,
    pub recipe_state: RecipeStateClass,
}

impl ControlState {
    pub fn new(current_params: Arc<ParameterBank>) -> Self {
        Self {
            patch_json: factory_patch(),
            current_params,
            banks: RecipeBanks::default(),
            sample_rate: 0,
            maxblock: 0,
            dirty: true,
            recipe_state: RecipeStateClass::Exact,
        }
    }

    pub fn prepare_generation(
        &mut self,
        patch_json: &str,
        values: [f64; PARAM_COUNT],
    ) -> Result<Box<Generation>, ForgeLiveError> {
        // Validate through the canonical binder even when audio setup has not
        // yet provided a render configuration. A renderless pre-setup generation
        // must never make an invalid patch current.
        let patch = self
            .banks
            .bind(patch_json)
            .map_err(|_| ForgeLiveError::InvalidPatch)?;
        if self.sample_rate == 0 || self.maxblock == 0 {
            // State restore and preset selection remain valid before audio setup.
            // Publish their parameter bank in a renderless generation; setupProcessing
            // later prepares the matching render while preserving those values.
            return Ok(Box::new(Generation::new(values)));
        }
        let map = ConstantTempoMap::new(TempoBpm::DEFAULT, self.sample_rate)
            .map_err(|_| ForgeLiveError::InvalidPatch)?;
        let node = ForgeNode::prepare(map, patch, &[]).map_err(|_| ForgeLiveError::InvalidPatch)?;
        self.dirty = false;
        Ok(Box::new(Generation::prepared(node, self.maxblock, values)))
    }
}

pub fn flush_automation_params(
    params: &[AtomicU64; PARAM_COUNT],
    automation: &AutomationBlock,
    frames: i32,
) {
    for (index, param) in params.iter().enumerate() {
        // Unqueued parameters need no writeback: their final value is the same
        // initial value already present in this generation's bank. Skipping the
        // store is what makes a concurrent control edit impossible to overwrite.
        // Explicit host automation remains authoritative for its described block.
        if automation.count[index] > 0 {
            param.store(automation.final_value(index, frames).to_bits(), Relaxed);
        }
    }
}

pub fn push_adapter(render: &mut RenderState, event: AdapterEvent) {
    if render.adapter_events.len() < MAX_HOST_EVENTS {
        render.adapter_events.push(event);
    } else {
        render.dropped_events += 1;
        render.dropped_adapter_events += 1;
    }
}

fn push_live(render: &mut RenderState, sample: u32, gate: LiveGate) {
    if render.live_events.len() < MAX_LIVE_EVENTS {
        render.live_events.push(LiveEvent { sample, gate });
    } else {
        render.dropped_events += 1;
        render.dropped_live_events += 1;
    }
}

impl RenderState {
    fn note_on(&mut self, sample: u32, channel: u8, pitch: u8, note_id: i32, velocity: f32) {
        let key = Lanes::key(channel, pitch);
        let existing = self.lanes.lane_for(key, note_id);
        if existing != u8::MAX {
            let lane = existing;
            if let Some(node) = &mut self.node {
                node.set_live_pressure_override_lane(lane, plugin_generated_note_id(note_id));
            }
            push_live(self, sample, LiveGate::NoteOff { lane });
            self.lanes.sustained[usize::from(lane)] = false;
            push_live(
                self,
                sample,
                LiveGate::NoteOn {
                    lane,
                    key: pitch,
                    velocity,
                },
            );
            return;
        }
        let (lane, victim) = self.lanes.allocate(key, note_id);
        if let Some(node) = &mut self.node {
            node.set_live_pressure_override_lane(lane, plugin_generated_note_id(note_id));
        }
        if victim == Some(lane) {
            push_live(self, sample, LiveGate::NoteOff { lane });
        }
        self.lanes.sustained[usize::from(lane)] = false;
        push_live(
            self,
            sample,
            LiveGate::NoteOn {
                lane,
                key: pitch,
                velocity,
            },
        );
    }

    fn note_off(&mut self, sample: u32, channel: u8, pitch: u8, note_id: i32) {
        let key = Lanes::key(channel, pitch);
        let lane = self.lanes.lane_for(key, note_id);
        if lane == u8::MAX {
            return;
        }
        // Host sustain is host-owned performance input. Plug-in-generated
        // user-range lanes belong to adapter-local audition playback, whose
        // release lifetimes are owned explicitly by the editor audition
        // controls/keybed; do not let the host pedal capture or reinterpret
        // those exact lifetimes.
        if self.lanes.sustain
            && !plugin_generated_note_id(self.lanes.lane_note_id[usize::from(lane)])
        {
            self.lanes.sustained[usize::from(lane)] = true;
            // The key is no longer held even though the lane's release is
            // deferred. Retriggering the same key must allocate another lane
            // instead of cutting off the sustained voice.
            if self.lanes.key_lane[key] == lane {
                self.lanes.key_lane[key] = u8::MAX;
            }
        } else {
            self.lanes.release_lane(lane);
            push_live(self, sample, LiveGate::NoteOff { lane });
        }
    }

    fn sustain(&mut self, sample: u32, on: bool) {
        self.lanes.sustain = on;
        if on {
            return;
        }
        for lane in 0..32u8 {
            if !self.lanes.sustained[usize::from(lane)] {
                continue;
            }
            self.lanes.sustained[usize::from(lane)] = false;
            let key = self.lanes.lane_key[usize::from(lane)];
            if key != u16::MAX {
                if self.lanes.key_lane[usize::from(key).min(2047)] == lane {
                    self.lanes.key_lane[usize::from(key).min(2047)] = u8::MAX;
                }
                self.lanes.lane_key[usize::from(lane)] = u16::MAX;
                self.lanes.lane_note_id[usize::from(lane)] = -1;
            }
            push_live(self, sample, LiveGate::NoteOff { lane });
        }
    }

    fn all_notes_off(&mut self, sample: u32) {
        for lane in 0..32u8 {
            if self.lanes.lane_key[usize::from(lane)] == u16::MAX {
                continue;
            }
            if self.lanes.sustain
                && !plugin_generated_note_id(self.lanes.lane_note_id[usize::from(lane)])
            {
                self.lanes.sustained[usize::from(lane)] = true;
                let key = self.lanes.lane_key[usize::from(lane)];
                if self.lanes.key_lane[usize::from(key).min(2047)] == lane {
                    self.lanes.key_lane[usize::from(key).min(2047)] = u8::MAX;
                }
            } else {
                self.lanes.release_lane(lane);
                push_live(self, sample, LiveGate::NoteOff { lane });
            }
        }
    }

    fn panic(&mut self, sample: u32) {
        self.lanes.clear();
        push_live(self, sample, LiveGate::Panic);
    }

    fn control_events(&mut self, frames: i32) {
        self.control_events.clear();
        let automation = &self.automation;
        let initial_sustain = automation.initial[SUSTAIN] >= 0.5;
        let mut sustain = self.lanes.sustain;
        if initial_sustain != sustain {
            self.control_events.push(AdapterEvent::Sustain {
                sample: 0,
                on: initial_sustain,
            });
            sustain = initial_sustain;
        }
        for &(offset, value) in automation.points[SUSTAIN][..automation.count[SUSTAIN]].iter() {
            let on = value >= 0.5;
            if on != sustain {
                if self.control_events.len() < MAX_CONTROL_EVENTS {
                    self.control_events.push(AdapterEvent::Sustain {
                        sample: offset as u32,
                        on,
                    });
                }
                sustain = on;
            }
        }
        let initial_all_notes = automation.initial[ALL_NOTES_OFF] >= 0.5;
        if initial_all_notes && !self.all_notes_level {
            self.control_events
                .push(AdapterEvent::AllNotesOff { sample: 0 });
        }
        for &(offset, _) in
            automation.points[ALL_NOTES_OFF][..automation.count[ALL_NOTES_OFF]].iter()
        {
            // Like all-sound-off, MIDI all-notes-off conventionally carries
            // value zero. Explicit points are momentary triggers.
            if self.control_events.len() < MAX_CONTROL_EVENTS {
                self.control_events.push(AdapterEvent::AllNotesOff {
                    sample: offset as u32,
                });
            }
        }
        let initial_panic = automation.initial[PANIC] >= 0.5;
        if initial_panic && !self.panic_level {
            self.control_events.push(AdapterEvent::Panic { sample: 0 });
        }
        for &(offset, _) in automation.points[PANIC][..automation.count[PANIC]].iter() {
            // MIDI all-notes-off/all-sound-off conventionally carries value
            // zero. As a momentary action, every explicit host point is the
            // trigger; the parameter value is only edge-compatible state for
            // direct controller writes.
            if self.control_events.len() < MAX_CONTROL_EVENTS {
                self.control_events.push(AdapterEvent::Panic {
                    sample: offset as u32,
                });
            }
        }
        self.control_events
            .sort_unstable_by_key(|e| (e.sample(), matches!(e, AdapterEvent::Panic { .. }) as u8));
        self.control_events.retain(|e| (e.sample() as i32) < frames);
    }

    pub fn merge_and_convert(&mut self, frames: i32) {
        self.control_events(frames);
        self.live_events.clear();
        let mut host = 0;
        let mut control = 0;
        while host < self.adapter_events.len() || control < self.control_events.len() {
            let use_control = match (
                self.adapter_events.get(host),
                self.control_events.get(control),
            ) {
                (Some(h), Some(c)) => c.sample() <= h.sample(),
                (None, Some(_)) => true,
                _ => false,
            };
            let event = if use_control {
                control += 1;
                self.control_events[control - 1]
            } else {
                host += 1;
                self.adapter_events[host - 1]
            };
            match event {
                AdapterEvent::NoteOn {
                    sample,
                    channel,
                    pitch,
                    note_id,
                    velocity,
                } => self.note_on(sample, channel, pitch, note_id, velocity),
                AdapterEvent::NoteOff {
                    sample,
                    channel,
                    pitch,
                    note_id,
                } => self.note_off(sample, channel, pitch, note_id),
                AdapterEvent::Sustain { sample, on } => self.sustain(sample, on),
                AdapterEvent::AllNotesOff { sample } => self.all_notes_off(sample),
                AdapterEvent::Panic { sample } => self.panic(sample),
            }
        }
    }
}

impl RenderState {
    /// Apply a host/session reset generation without reallocating render
    /// storage. Returns true when a new reset was observed.
    pub fn apply_reset_generation(&mut self, generation: u64) -> bool {
        if self.reset_generation == generation {
            return false;
        }
        self.lanes.clear();
        if let Some(node) = &mut self.node {
            node.reset_live();
        }
        self.reset_generation = generation;
        true
    }

    /// Sort host-neutral events by sample while preserving same-sample input
    /// order. The insertion sort is bounded by the preallocated event vector
    /// and performs no allocation, unlike Rust's stable slice sort.
    pub fn sort_adapter_events(&mut self) {
        for index in 1..self.adapter_events.len() {
            let event = self.adapter_events[index];
            let mut place = index;
            while place > 0 && self.adapter_events[place - 1].sample() > event.sample() {
                self.adapter_events[place] = self.adapter_events[place - 1];
                place -= 1;
            }
            self.adapter_events[place] = event;
        }
    }

    /// Fill musical/sample positions for a block and invoke the canonical
    /// live renderer. Positions are prepared storage owned by this state; no
    /// allocation occurs here.
    pub fn render_live_block(&mut self, base: i64, left: &mut [f32], right: &mut [f32]) -> bool {
        self.render_live_block_with_cycle(base, left, right, None)
    }

    /// Render with an optional exclusive host cycle range in sample positions.
    /// Hosts are not required to split processing at a cycle boundary, so live
    /// modulation positions must reproduce the jump inside a larger block
    /// without treating it as a note gate.
    pub fn render_live_block_with_cycle(
        &mut self,
        base: i64,
        left: &mut [f32],
        right: &mut [f32],
        cycle: Option<(i64, i64)>,
    ) -> bool {
        let len = left.len();
        if len != right.len() || len > self.positions.len() {
            return false;
        }
        self.frame = fill_live_positions(&mut self.positions[..len], base, cycle);
        let Some(node) = &mut self.node else {
            return false;
        };
        let mut hook = ControlHook::new(&self.automation);
        node.render_live(
            &self.positions[..len],
            &self.live_events,
            left,
            right,
            &mut hook,
        );
        true
    }

    /// Apply already merged live events during a zero-frame/control-only
    /// flush, then retire the temporary event list.
    pub fn apply_merged_live_events(&mut self) {
        if let Some(node) = &mut self.node {
            node.apply_live_events(&self.live_events);
        }
        self.live_events.clear();
    }

    /// Record momentary-action level state at the end of a block.
    pub fn finish_control_levels(&mut self, frames: i32) {
        self.all_notes_level = self.automation.final_value(ALL_NOTES_OFF, frames) >= 0.5;
        self.panic_level = self.automation.final_value(PANIC, frames) >= 0.5;
    }
}

/// Host-neutral wait-free prepared-generation exchange. The active generation
/// is audio-owned. Control publishes a fully prepared replacement by atomic
/// pointer handoff; audio swaps it only at a block boundary and retires the
/// outgoing heavyweight state into bounded slots for later control-thread drop.
pub struct GenerationExchange {
    generation: UnsafeCell<Generation>,
    published: AtomicPtr<Generation>,
    retired: [AtomicPtr<Generation>; 2],
    reset_generation: AtomicU64,
    writeback_sequences: [AtomicU64; PARAM_COUNT],
}

// Safety: the host adapter must uphold the module threading contract. Control
// threads only publish/reclaim through atomics; the active UnsafeCell is read
// or mutated exclusively by the serialized audio-processing lane.
unsafe impl Send for GenerationExchange {}
unsafe impl Sync for GenerationExchange {}

impl GenerationExchange {
    pub fn new(initial: Generation) -> Self {
        Self {
            generation: UnsafeCell::new(initial),
            published: AtomicPtr::new(null_mut()),
            retired: [AtomicPtr::new(null_mut()), AtomicPtr::new(null_mut())],
            reset_generation: AtomicU64::new(0),
            writeback_sequences: std::array::from_fn(|_| AtomicU64::new(0)),
        }
    }

    /// Publish a fully prepared generation. Runs off the audio thread with the
    /// control state serialized by the adapter. A previously unconsumed
    /// prepared generation is dropped here because it never entered audio.
    pub fn publish(&self, control: &mut ControlState, mut prepared: Box<Generation>) {
        if prepared.carry_writeback_values {
            prepared.carry_writeback_sequences =
                std::array::from_fn(|index| self.writeback_sequences[index].load(Acquire));
        }
        control.current_params = prepared.params.clone();
        let old = self.published.swap(Box::into_raw(prepared), AcqRel);
        if !old.is_null() {
            drop(unsafe { Box::from_raw(old) });
        }
    }

    /// Record one completed explicit-automation writeback epoch per lane. The
    /// host adapter calls this after applying a control block; the exchange
    /// uses only monotonic epochs and never inspects audio-owned state here.
    pub fn note_automation_writeback(&self, automation: &AutomationBlock) {
        for (index, sequence) in self.writeback_sequences.iter().enumerate() {
            if automation.count[index] > 0 {
                sequence.fetch_add(1, AcqRel);
            }
        }
    }

    /// Reclaim audio-retired states on a control thread.
    pub fn reclaim_retired(&self) {
        for slot in &self.retired {
            let old = slot.swap(null_mut(), Acquire);
            if !old.is_null() {
                drop(unsafe { Box::from_raw(old) });
            }
        }
    }

    /// Drop a still-unconsumed prepared generation during termination.
    pub fn drop_published(&self) {
        let published = self.published.swap(null_mut(), Acquire);
        if !published.is_null() {
            drop(unsafe { Box::from_raw(published) });
        }
    }

    /// Apply a prepared state at an audio block boundary. Moves are bytewise
    /// ownership transfers: no heap allocation, and old heavyweight state is
    /// queued for control-thread retirement rather than dropped here.
    ///
    /// # Safety
    ///
    /// Call only from the serialized host audio-processing lane. No control
    /// thread may access the active generation concurrently; control may only
    /// publish or reclaim through the exchange methods.
    pub unsafe fn apply_published(&self) {
        let prepared = self.published.swap(null_mut(), Acquire);
        if prepared.is_null() {
            return;
        }
        let mut prepared = unsafe { Box::from_raw(prepared) };
        unsafe { std::ptr::swap(self.generation.get(), &mut *prepared) };
        unsafe {
            let incoming = &mut *self.generation.get();
            if incoming.carry_writeback_values {
                for index in 0..PARAM_COUNT {
                    let writeback_advanced = self.writeback_sequences[index].load(Acquire)
                        != incoming.carry_writeback_sequences[index];
                    if writeback_advanced && prepared.render.automation.count[index] > 0 {
                        incoming.params.values[index]
                            .store(prepared.params.values[index].load(Relaxed), Relaxed);
                    }
                }
            }
        }
        let old = Box::into_raw(prepared);
        for slot in &self.retired {
            if slot
                .compare_exchange(null_mut(), old, Release, Acquire)
                .is_ok()
            {
                return;
            }
        }
        // The two-slot retirement ring cannot fill while control operations
        // are serialized and reclaim before publishing. If a nonconforming
        // host violates that threading contract, leak the shell rather than
        // deallocating heavyweight DSP state in the audio callback.
        std::mem::forget(unsafe { Box::from_raw(old) });
    }

    /// Return the active generation as a raw mutable pointer. The pointer is
    /// valid for the lifetime of the exchange, but exclusive access is not
    /// automatic.
    ///
    /// # Safety
    ///
    /// Dereference only from the serialized host audio-processing lane, or
    /// from a single-threaded test/termination path with no concurrent control
    /// publication or audio processing. At most one mutable reference may
    /// exist, and no shared reference may overlap it.
    pub unsafe fn generation_ptr(&self) -> *mut Generation {
        self.generation.get()
    }

    pub fn has_published(&self) -> bool {
        !self.published.load(Acquire).is_null()
    }

    pub fn retired_count(&self) -> usize {
        self.retired
            .iter()
            .filter(|slot| !slot.load(Relaxed).is_null())
            .count()
    }

    pub fn request_live_reset(&self) {
        self.reset_generation.fetch_add(1, Relaxed);
    }

    pub fn live_reset_generation(&self) -> u64 {
        self.reset_generation.load(Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AdapterEvent, LiveGate, MAX_HOST_EVENTS, MAX_LIVE_EVENTS, RenderState, fill_live_positions,
        push_adapter, push_live,
    };

    #[test]
    fn drop_counters_split_adapter_and_live_overflow() {
        let mut render = RenderState::new();
        for index in 0..MAX_HOST_EVENTS {
            push_adapter(
                &mut render,
                AdapterEvent::Panic {
                    sample: index as u32,
                },
            );
        }
        push_adapter(&mut render, AdapterEvent::Panic { sample: 999 });
        assert_eq!(render.dropped_adapter_events, 1);
        assert_eq!(render.dropped_live_events, 0);
        assert_eq!(render.dropped_events, 1);

        for index in 0..MAX_LIVE_EVENTS {
            push_live(&mut render, index as u32, LiveGate::Panic);
        }
        push_live(&mut render, 999, LiveGate::Panic);
        assert_eq!(render.dropped_adapter_events, 1);
        assert_eq!(render.dropped_live_events, 1);
        assert_eq!(render.dropped_events, 2);
    }

    #[test]
    fn live_positions_wrap_inside_one_block_without_a_gate_event() {
        let mut positions = vec![0; 5280];
        let next = fill_live_positions(&mut positions, 28_800, Some((25_680, 30_000)));
        assert_eq!(positions[0], 28_800);
        assert_eq!(positions[1199], 29_999);
        assert_eq!(positions[1200], 25_680);
        assert_eq!(positions[5279], 29_759);
        assert_eq!(next, 29_760);
    }

    #[test]
    fn live_positions_repeat_short_cycles_and_normalize_late_starts() {
        let mut positions = vec![0; 9];
        let next = fill_live_positions(&mut positions, 14, Some((10, 12)));
        assert_eq!(positions, [10, 11, 10, 11, 10, 11, 10, 11, 10]);
        assert_eq!(next, 11);
    }

    #[test]
    fn live_positions_ignore_invalid_cycles() {
        let mut positions = vec![0; 4];
        let next = fill_live_positions(&mut positions, 20, Some((22, 22)));
        assert_eq!(positions, [20, 21, 22, 23]);
        assert_eq!(next, 24);
    }
}
