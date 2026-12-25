//! U25 descriptor-driven insert editor: per-instance effect chains where
//! every insert is descriptor-driven, bypass is explicit typed state, and
//! automation discovery surfaces exactly what the host certifies. The
//! upstream Manifold FX pack is still landing (issue #14); the four effect
//! descriptors here are the interface proposal, shared as the type contract
//! before host integration and visibly development content in the preview.
//!
//! Contract: the host supplies the chain — order, effect types, bypass
//! truth, automatable keys. The module never fabricates inserts, never
//! fabricates parameters, and never shows a bypass state the host did not
//! certify. Musician edits write local truth and emit typed intents keyed
//! by instance + chain slot + stable parameter key, exactly like the
//! instrument surface.

use std::collections::BTreeSet;
use super::state::Refusal;

/// One saved parameter of an insert effect, in the same keyed style as the
/// instrument contract. Physical units where the contract names one.
pub struct InsertParam {
    pub key: &'static str,
    pub label: &'static str,
    pub unit: Option<&'static str>,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    pub step: f32,
    /// Automatable when the host certifies discovery — never assumed.
    pub automatable: bool,
    pub help: &'static str,
}

impl InsertParam {
    pub fn clamp(&self, value: f32) -> f32 {
        value.clamp(self.min, self.max)
    }
    pub fn in_range(&self, value: f32) -> bool {
        value.is_finite() && value >= self.min && value <= self.max
    }
    pub fn fraction(&self, value: f32) -> f32 {
        ((self.clamp(value) - self.min) / (self.max - self.min)).clamp(0.0, 1.0)
    }
    pub fn readout(&self, value: f32) -> String {
        let two = format!("{:.2}", value);
        let body = if two.parse::<f32>() == Ok(value) {
            two
        } else {
            format!("{}", value)
        };
        match self.unit {
            Some(unit) => format!("{} {}", body, unit),
            None => body,
        }
    }
}

/// One insert effect type as the interface contract proposal.
pub struct EffectDescriptor {
    /// Stable effect type key — insert identity in every intent.
    pub type_key: &'static str,
    pub name: &'static str,
    pub params: &'static [InsertParam],
}

/// The four effects of the U25 fixture chain, grounded in upstream Manifold
/// FX pack devices (filter/shimmer/compressor/reverb). Ranges are the
/// interface proposal, not device measurements.
pub const INSERT_EFFECTS: [EffectDescriptor; 4] = [
    EffectDescriptor {
        type_key: "manifold/svf",
        name: "Filter",
        params: &[
            InsertParam {
                key: "cutoff",
                label: "Cutoff",
                unit: Some("Hz"),
                min: 20.0,
                max: 20000.0,
                default: 3200.0,
                step: 100.0,
                automatable: true,
                help: "Filter cutoff frequency in hertz.",
            },
            InsertParam {
                key: "resonance",
                label: "Resonance",
                unit: None,
                min: 0.0,
                max: 1.0,
                default: 0.75,
                step: 0.05,
                automatable: true,
                help: "Filter resonance; zero is a flat response.",
            },
        ],
    },
    EffectDescriptor {
        type_key: "manifold/shimmer",
        name: "Shimmer",
        params: &[
            InsertParam {
                key: "shift",
                label: "Shift",
                unit: Some("st"),
                min: -12.0,
                max: 24.0,
                default: 12.0,
                step: 1.0,
                automatable: false,
                help: "Pitch shift of the shimmer voice in semitones.",
            },
            InsertParam {
                key: "mix",
                label: "Mix",
                unit: None,
                min: 0.0,
                max: 1.0,
                default: 0.3,
                step: 0.05,
                automatable: true,
                help: "Wet/dry mix of the shimmer voice.",
            },
        ],
    },
    EffectDescriptor {
        type_key: "manifold/compressor",
        name: "Compressor",
        params: &[
            InsertParam {
                key: "threshold",
                label: "Threshold",
                unit: Some("dBFS"),
                min: -60.0,
                max: 0.0,
                default: -12.0,
                step: 1.0,
                automatable: false,
                help: "Level where compression engages.",
            },
            InsertParam {
                key: "ratio",
                label: "Ratio",
                unit: Some(":1"),
                min: 1.0,
                max: 20.0,
                default: 4.0,
                step: 0.5,
                automatable: false,
                help: "Compression ratio above threshold.",
            },
        ],
    },
    EffectDescriptor {
        type_key: "manifold/reverb",
        name: "Reverb",
        params: &[
            InsertParam {
                key: "decay",
                label: "Decay",
                unit: Some("s"),
                min: 0.1,
                max: 20.0,
                default: 2.0,
                step: 0.2,
                automatable: false,
                help: "Reverb tail decay time in seconds.",
            },
            InsertParam {
                key: "mix",
                label: "Mix",
                unit: None,
                min: 0.0,
                max: 1.0,
                default: 0.25,
                step: 0.05,
                automatable: true,
                help: "Wet/dry mix of the reverb.",
            },
        ],
    },
];

/// Parse exact typed text for one insert parameter: a plain physical
/// value, optionally carrying the descriptor's exact unit suffix. Out-of-
/// range handling is the caller's — this is representation only.
pub fn parse_entry(p: &InsertParam, text: &str) -> Result<f32, ()> {
    let trimmed = text.trim();
    let body = match p.unit {
        Some(unit) => trimmed
            .strip_suffix(unit)
            .map(str::trim_end)
            .unwrap_or(trimmed),
        None => trimmed,
    };
    body.parse::<f32>().map_err(|_| ())
}

/// Look up an effect descriptor by stable type key.
pub fn effect(type_key: &str) -> Option<&'static EffectDescriptor> {
    INSERT_EFFECTS.iter().find(|e| e.type_key == type_key)
}

/// One insert in a chain: host-supplied identity, bypass truth and current
/// values. Values are plain physical f32 in descriptor order.
#[derive(Clone, Debug, PartialEq)]
pub struct Insert {
    /// Chain slot: stable for the chain's lifetime, position in the chain.
    pub slot: u32,
    /// Effect type key into [`INSERT_EFFECTS`]; unknown types render an
    /// honest inert state, never fabricated controls.
    pub type_key: String,
    /// Bypass truth as the host certified it. The musician's toggle emits
    /// a typed intent; display is always the latest supplied truth.
    pub bypassed: bool,
    /// Current values in the effect's descriptor order.
    pub values: Vec<f32>,
    /// Automation discovery: exactly the keys the host certified as
    /// automatable. Absent keys are never shown as automatable.
    pub automatable: BTreeSet<String>,
}

/// The insert chain of one instance, host-supplied wholesale.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InsertChain {
    pub inserts: Vec<Insert>,
}

/// Validate a supplied chain wholesale: slots must be unique; for known
/// effect types value counts must match the descriptor exactly, values must
/// be finite and in range, and automation discovery must name real keys.
/// Unknown effect types are tolerated deliberately — a host running a newer
/// effect than this interface knows must still show the rest of the chain;
/// the unknown insert renders explicitly inert instead of refusing every
/// other insert with it. Any other violation refuses everything, because
/// partial truth would mislabel the chain.
pub fn validate_chain(chain: &InsertChain) -> Result<(), Refusal> {
    let mut slots = BTreeSet::new();
    for insert in &chain.inserts {
        if !slots.insert(insert.slot) {
            return Err(Refusal::BadInsertChain);
        }
        let Some(desc) = effect(&insert.type_key) else {
            continue;
        };
        if insert.values.len() != desc.params.len() {
            return Err(Refusal::BadInsertChain);
        }
        for (value, p) in insert.values.iter().zip(desc.params) {
            if !p.in_range(*value) {
                return Err(Refusal::BadInsertChain);
            }
        }
        for key in &insert.automatable {
            if !desc.params.iter().any(|p| p.key == key.as_str()) {
                return Err(Refusal::BadInsertChain);
            }
        }
    }
    Ok(())
}

/// The U25 development-fixture chain: the four contract effects in a
/// canonical order with development values. Visibly fixture content; real
/// chains are always host-supplied.
pub fn fixture_chain() -> InsertChain {
    let insert = |slot: u32, type_key: &str, values: &[f32], automatable: &[&str]| {
        let desc = effect(type_key).expect("fixture uses contract effects");
        assert_eq!(values.len(), desc.params.len(), "fixture value count matches");
        Insert {
            slot,
            type_key: type_key.to_owned(),
            bypassed: false,
            values: values.to_vec(),
            automatable: automatable.iter().map(|k| k.to_string()).collect(),
        }
    };
    InsertChain {
        inserts: vec![
            insert(0, "manifold/svf", &[3200.0, 0.75], &["cutoff", "resonance"]),
            insert(1, "manifold/shimmer", &[12.0, 0.3], &["mix"]),
            insert(2, "manifold/compressor", &[-12.0, 4.0], &[]),
            insert(3, "manifold/reverb", &[2.0, 0.25], &["mix"]),
        ],
    }
}
