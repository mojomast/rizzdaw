//! Deterministic in-memory mock plugin host for the AWK01 preview and tests.
//!
//! Applies typed [`Intent`] values from the inspector, records every intent in
//! exact order, and exposes four fixed test effects: KickNull, Long list
//! (1,500 parameters), Empty, and Offline.

use std::sync::Arc;

use crate::awk_controls::{EffectSnapshot, EffectStatus, Intent, ParamSnapshot};

/// Identifiers for the four built-in mock effects.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EffectId {
    KickNull,
    LongList,
    Empty,
    Offline,
}

impl EffectId {
    pub const ALL: [Self; 4] = [Self::KickNull, Self::LongList, Self::Empty, Self::Offline];

    pub fn label(self) -> &'static str {
        match self {
            Self::KickNull => "KickNull",
            Self::LongList => "Long list",
            Self::Empty => "Empty",
            Self::Offline => "Offline",
        }
    }

    pub fn button_key(self) -> &'static str {
        match self {
            Self::KickNull => "mock-select-kicknull",
            Self::LongList => "mock-select-long",
            Self::Empty => "mock-select-empty",
            Self::Offline => "mock-select-offline",
        }
    }
}

/// Real parameter IDs for the KickNull fixture.
pub mod kicknull_ids {
    pub const AMOUNT: u32 = 733_630_552;
    pub const MODE_SHAPE: u32 = 95_709_191;
    pub const MODE_CURVE: u32 = 3_357_091;
    pub const KICK_COPY: u32 = 3_282_483;
    pub const LOOKAHEAD: u32 = 3_327_647;
    pub const BYPASS: u32 = 773_352_680;
}

#[derive(Clone, Debug)]
enum ValueFormat {
    Percent,
    Milliseconds(f64),
    Choices(&'static [&'static str]),
    OnOff,
    None,
    #[cfg(test)]
    Fixed(String),
}

fn normalize_unit(v: f64) -> f64 {
    let clamped = v.clamp(0.0, 1.0);
    if clamped == 0.0 { 0.0 } else { clamped }
}

impl ValueFormat {
    fn format(&self, normalized: f64) -> Option<String> {
        let v = normalize_unit(normalized);
        match self {
            Self::Percent => Some(format!("{:.1}%", v * 100.0)),
            Self::Milliseconds(max_ms) => Some(format!("{:.1} ms", v * max_ms)),
            Self::Choices(list) => {
                if list.is_empty() {
                    return None;
                }
                let idx = ((v * (list.len() - 1) as f64).round() as usize).min(list.len() - 1);
                Some(list[idx].to_owned())
            }
            Self::OnOff => Some(if v >= 0.5 { "On" } else { "Off" }.to_owned()),
            Self::None => None,
            #[cfg(test)]
            Self::Fixed(text) => Some(text.clone()),
        }
    }
}

#[derive(Clone, Debug)]
struct MockParam {
    id: u32,
    name: String,
    module: String,
    normalized: Option<f64>,
    default: Option<f64>,
    step_count: Option<u32>,
    read_only: bool,
    automated: bool,
    format: ValueFormat,
}

impl MockParam {
    fn snapshot(&self) -> ParamSnapshot {
        let value_text = self.normalized.and_then(|v| self.format.format(v));
        ParamSnapshot {
            id: self.id,
            name: self.name.clone(),
            module: self.module.clone(),
            normalized: self.normalized,
            default: self.default,
            value_text,
            step_count: self.step_count,
            read_only: self.read_only,
            automated: self.automated,
        }
    }

    fn quantize(&self, normalized: f64) -> f64 {
        let clamped = normalize_unit(normalized);
        if let Some(steps) = self.step_count.filter(|&n| n >= 2) {
            let max_idx = (steps - 1) as f64;
            normalize_unit((clamped * max_idx).round() / max_idx)
        } else {
            clamped
        }
    }
}

#[derive(Clone, Debug)]
struct MockEffect {
    kind: EffectId,
    target: u128,
    instance: u128,
    track_name: String,
    effect_name: String,
    status: EffectStatus,
    editor: Option<bool>,
    last_touched: Option<u32>,
    params: Vec<MockParam>,
}

/// Deterministic mock host storing effects, current selection, snapshot cache,
/// and the exact sequence of intents applied.
pub struct MockHost {
    effects: Vec<MockEffect>,
    selected: Option<EffectId>,
    generation: u64,
    snapshot: Option<EffectSnapshot>,
    recorded: Vec<Intent>,
    outside_step: u32,
}

impl Default for MockHost {
    fn default() -> Self {
        Self::new()
    }
}

impl MockHost {
    pub fn new() -> Self {
        let mut host = Self {
            effects: vec![
                build_kicknull(),
                build_long_list(),
                build_empty(),
                build_offline(),
            ],
            selected: Some(EffectId::KickNull),
            generation: 1,
            snapshot: None,
            recorded: Vec::new(),
            outside_step: 0,
        };
        host.rebuild_snapshot();
        host
    }

    pub fn snapshot(&self) -> Option<&EffectSnapshot> {
        self.snapshot.as_ref()
    }

    pub fn selected(&self) -> Option<EffectId> {
        self.selected
    }

    pub fn recorded_intents(&self) -> &[Intent] {
        &self.recorded
    }

    #[cfg(test)]
    pub fn clear_recorded_intents(&mut self) {
        self.recorded.clear();
    }

    pub fn has_effect(&self, id: EffectId) -> bool {
        self.effects.iter().any(|e| e.kind == id)
    }

    pub fn select(&mut self, id: EffectId) {
        if self.effects.iter().any(|e| e.kind == id) {
            self.selected = Some(id);
            self.generation += 1;
            self.rebuild_snapshot();
        }
    }

    pub fn remove_current(&mut self) {
        if let Some(id) = self.selected.take() {
            self.effects.retain(|e| e.kind != id);
            self.generation += 1;
            self.rebuild_snapshot();
        }
    }

    pub fn set_current_status(&mut self, status: EffectStatus) {
        if let Some(effect) = self.selected_effect_mut() {
            effect.status = status;
            self.generation += 1;
            self.rebuild_snapshot();
        }
    }

    #[cfg(test)]
    pub fn set_param_read_only(&mut self, param_id: u32, read_only: bool) {
        if let Some(effect) = self.selected_effect_mut()
            && let Some(param) = effect.params.iter_mut().find(|p| p.id == param_id)
        {
            param.read_only = read_only;
            self.rebuild_snapshot();
        }
    }

    #[cfg(test)]
    pub fn remove_param(&mut self, param_id: u32) {
        if let Some(effect) = self.selected_effect_mut() {
            effect.params.retain(|p| p.id != param_id);
            self.generation += 1;
            self.rebuild_snapshot();
        }
    }

    #[cfg(test)]
    pub fn remove_param_without_generation_bump(&mut self, param_id: u32) {
        if let Some(effect) = self.selected_effect_mut() {
            effect.params.retain(|p| p.id != param_id);
            self.rebuild_snapshot();
        }
    }

    #[cfg(test)]
    pub fn set_current_editor(&mut self, editor: Option<bool>) {
        if let Some(effect) = self.selected_effect_mut() {
            effect.editor = editor;
            self.generation += 1;
            self.rebuild_snapshot();
        }
    }

    #[cfg(test)]
    pub fn set_selected_params_from_snapshots(
        &mut self,
        params: Vec<ParamSnapshot>,
        bump_generation: bool,
    ) {
        if let Some(effect) = self.selected_effect_mut() {
            effect.params = params
                .into_iter()
                .map(|p| MockParam {
                    id: p.id,
                    name: p.name,
                    module: p.module,
                    normalized: p.normalized,
                    default: p.default,
                    step_count: p.step_count,
                    read_only: p.read_only,
                    automated: p.automated,
                    format: match p.value_text {
                        Some(text) => ValueFormat::Fixed(text),
                        None => ValueFormat::None,
                    },
                })
                .collect();
            if bump_generation {
                self.generation += 1;
            }
            self.rebuild_snapshot();
        }
    }

    /// Simulates an external host / automation / native-editor write without
    /// going through the inspector or recording any intent.
    pub fn apply_outside_change(&mut self, param_id: u32, normalized: f64) -> bool {
        let clamped = normalized.clamp(0.0, 1.0);
        let changed = if let Some(effect) = self.selected_effect_mut()
            && let Some(param) = effect.params.iter_mut().find(|p| p.id == param_id)
        {
            let q = param.quantize(clamped);
            param.normalized = Some(q);
            effect.last_touched = Some(param_id);
            true
        } else {
            false
        };
        if changed {
            self.rebuild_snapshot();
        }
        changed
    }

    /// Deterministic button handler for "Outside change": moves the first
    /// editable parameter of the selected effect to a new value.
    pub fn trigger_outside_change_button(&mut self) {
        let target_param = self.selected_effect().and_then(|e| {
            e.params
                .iter()
                .find(|p| !p.read_only && p.normalized.is_some())
                .map(|p| p.id)
        });
        let Some(pid) = target_param else {
            return;
        };
        self.outside_step = self.outside_step.wrapping_add(1);
        let cycle = [0.25, 0.75, 0.4, 0.9];
        let next = cycle[(self.outside_step as usize) % cycle.len()];
        self.apply_outside_change(pid, next);
    }

    /// Reads the host's current normalized value for a parameter on an effect.
    #[cfg(test)]
    pub fn param_value(&self, effect_id: EffectId, param_id: u32) -> Option<f64> {
        self.effects
            .iter()
            .find(|e| e.kind == effect_id)
            .and_then(|e| e.params.iter().find(|p| p.id == param_id))
            .and_then(|p| p.normalized)
    }

    /// Applies and records a batch of intents drained from the inspector.
    pub fn apply_intents(&mut self, intents: impl IntoIterator<Item = Intent>) {
        let mut dirty = false;
        for intent in intents {
            self.recorded.push(intent.clone());
            match intent {
                Intent::Begin { .. } | Intent::Commit { .. } => {}
                Intent::Set { at, normalized } => {
                    if !normalized.is_finite() || !(0.0..=1.0).contains(&normalized) {
                        continue;
                    }
                    let current_gen = self.generation;
                    if let Some(effect) = self.selected_effect_mut()
                        && effect.status.is_live()
                        && effect.target == at.target
                        && effect.instance == at.instance
                        && current_gen == at.generation
                        && let Some(param) = effect.params.iter_mut().find(|p| p.id == at.param)
                        && !param.read_only
                    {
                        param.normalized = Some(param.quantize(normalized));
                        effect.last_touched = Some(at.param);
                        dirty = true;
                    }
                }
                Intent::Cancel { at, restore } => {
                    if !restore.is_finite() || !(0.0..=1.0).contains(&restore) {
                        continue;
                    }
                    let current_gen = self.generation;
                    if let Some(effect) = self.selected_effect_mut()
                        && effect.status.is_live()
                        && effect.target == at.target
                        && effect.instance == at.instance
                        && current_gen == at.generation
                        && let Some(param) = effect.params.iter_mut().find(|p| p.id == at.param)
                        && !param.read_only
                    {
                        param.normalized = Some(param.quantize(restore));
                        dirty = true;
                    }
                }
                Intent::OpenEditor {
                    target,
                    instance,
                    generation,
                    open,
                } => {
                    let current_gen = self.generation;
                    if let Some(effect) = self.selected_effect_mut()
                        && !effect.status.is_offline()
                        && effect.target == target
                        && effect.instance == instance
                        && current_gen == generation
                        && effect.editor.is_some()
                    {
                        effect.editor = Some(open);
                        dirty = true;
                    }
                }
            }
        }
        if dirty {
            self.rebuild_snapshot();
        }
    }

    fn selected_effect(&self) -> Option<&MockEffect> {
        let id = self.selected?;
        self.effects.iter().find(|e| e.kind == id)
    }

    fn selected_effect_mut(&mut self) -> Option<&mut MockEffect> {
        let id = self.selected?;
        self.effects.iter_mut().find(|e| e.kind == id)
    }

    fn rebuild_snapshot(&mut self) {
        self.snapshot = self.selected_effect().map(|e| EffectSnapshot {
            target: e.target,
            instance: e.instance,
            generation: self.generation,
            track_name: e.track_name.clone(),
            effect_name: e.effect_name.clone(),
            status: e.status.clone(),
            editor: e.editor,
            last_touched: e.last_touched,
            params: Arc::from(e.params.iter().map(MockParam::snapshot).collect::<Vec<_>>()),
        });
    }
}

fn build_kicknull() -> MockEffect {
    use kicknull_ids::*;
    MockEffect {
        kind: EffectId::KickNull,
        target: 0x0001_0000_0000_0001,
        instance: 0xA001_0000_0000_0001,
        track_name: "Bass".to_owned(),
        effect_name: "KickNull".to_owned(),
        status: EffectStatus::Live,
        editor: Some(false),
        last_touched: Some(AMOUNT),
        params: vec![
            MockParam {
                id: AMOUNT,
                name: "Amount".to_owned(),
                module: "Duck".to_owned(),
                normalized: Some(0.8),
                default: Some(1.0),
                step_count: None,
                read_only: false,
                automated: false,
                format: ValueFormat::Percent,
            },
            MockParam {
                id: MODE_SHAPE,
                name: "Mode".to_owned(),
                module: "Duck".to_owned(),
                normalized: Some(0.0),
                default: Some(0.5),
                step_count: Some(5),
                read_only: false,
                automated: false,
                format: ValueFormat::Choices(&["Phase", "Volume", "Compress", "Ringmod", "Shape"]),
            },
            MockParam {
                id: MODE_CURVE,
                name: "Mode".to_owned(),
                module: "Duck".to_owned(),
                normalized: Some(0.0),
                default: Some(0.0),
                step_count: Some(2),
                read_only: false,
                automated: false,
                format: ValueFormat::Choices(&["Follow", "Curve"]),
            },
            MockParam {
                id: KICK_COPY,
                name: "Kick Copy".to_owned(),
                module: String::new(),
                normalized: Some(1.0),
                default: Some(1.0),
                step_count: Some(2),
                read_only: false,
                automated: false,
                format: ValueFormat::OnOff,
            },
            MockParam {
                id: LOOKAHEAD,
                name: "Lookahead".to_owned(),
                module: String::new(),
                normalized: Some(1.0),
                default: Some(1.0),
                step_count: None,
                read_only: false,
                automated: true,
                format: ValueFormat::Milliseconds(10.0),
            },
            MockParam {
                id: BYPASS,
                name: "Bypass".to_owned(),
                module: String::new(),
                normalized: Some(0.0),
                default: Some(0.0),
                step_count: Some(2),
                read_only: false,
                automated: false,
                format: ValueFormat::OnOff,
            },
        ],
    }
}

fn build_long_list() -> MockEffect {
    let modules = [
        "Oscillator",
        "Filter",
        "Envelope",
        "Modulation",
        "Dynamics",
        "Output",
    ];
    let mut params = Vec::with_capacity(1500);
    for idx in 0..1500_u32 {
        let module = modules[(idx as usize) / 250];
        let id = 10_000 + idx;
        let read_only = idx % 20 == 19;
        let has_text = !idx.is_multiple_of(5);
        let step_count = if idx % 37 == 3 {
            Some(2)
        } else if idx % 29 == 4 {
            Some(5)
        } else {
            None
        };
        let initial = match step_count {
            Some(2) => {
                if idx.is_multiple_of(2) {
                    0.0
                } else {
                    1.0
                }
            }
            Some(5) => 0.25,
            _ => 0.4,
        };
        let format = if !has_text {
            ValueFormat::None
        } else if step_count == Some(2) {
            ValueFormat::OnOff
        } else {
            ValueFormat::Percent
        };
        params.push(MockParam {
            id,
            name: format!("Param {:04}", idx + 1),
            module: module.to_owned(),
            normalized: Some(initial),
            default: Some(0.5),
            step_count,
            read_only,
            automated: idx.is_multiple_of(50),
            format,
        });
    }
    MockEffect {
        kind: EffectId::LongList,
        target: 0x0001_0000_0000_0002,
        instance: 0xA002_0000_0000_0002,
        track_name: "Synth Lead".to_owned(),
        effect_name: "Long list".to_owned(),
        status: EffectStatus::Live,
        editor: None,
        last_touched: Some(10_000),
        params,
    }
}

fn build_empty() -> MockEffect {
    MockEffect {
        kind: EffectId::Empty,
        target: 0x0001_0000_0000_0003,
        instance: 0xA003_0000_0000_0003,
        track_name: "Master".to_owned(),
        effect_name: "Empty".to_owned(),
        status: EffectStatus::Live,
        editor: None,
        last_touched: None,
        params: Vec::new(),
    }
}

fn build_offline() -> MockEffect {
    MockEffect {
        kind: EffectId::Offline,
        target: 0x0001_0000_0000_0004,
        instance: 0xA004_0000_0000_0004,
        track_name: "Drums".to_owned(),
        effect_name: "Offline".to_owned(),
        status: EffectStatus::Offline("Plugin binary is not activated in this session.".to_owned()),
        editor: None,
        last_touched: None,
        params: vec![
            MockParam {
                id: 50_001,
                name: "Drive".to_owned(),
                module: "Input".to_owned(),
                normalized: Some(0.5),
                default: Some(0.5),
                step_count: None,
                read_only: false,
                automated: false,
                format: ValueFormat::Percent,
            },
            MockParam {
                id: 50_002,
                name: "Mix".to_owned(),
                module: "Output".to_owned(),
                normalized: Some(1.0),
                default: Some(1.0),
                step_count: None,
                read_only: false,
                automated: false,
                format: ValueFormat::Percent,
            },
        ],
    }
}
