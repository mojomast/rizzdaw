//! U42–44: preview-only typed adapter for the supported Strings keys —
//! the interface-side model of how keyed `SetParam` batches become typed
//! native writes on the host's strings patch. This mirrors the production
//! binding's contract (`native_part.rs::emit_batch` at 4k6) as evidence for
//! the integration decision; it is not production dispatch and touches no
//! production binding. Two deliberate divergences from the 4k6 binding are
//! documented honestly:
//!
//! 1. CORRECTED (U45, per Astra): the production binding stages edits in a
//!    local base and calls `apply_string_patch` only after the loop — an
//!    unknown key returns BEFORE any document mutation, so production is
//!    atomic too. The accurate difference is refusal *quality*, not
//!    atomicity: production drops the whole batch silently, while this
//!    adapter's refusal names the offending key exactly so the musician
//!    surface can say what happened. An earlier version of this comment
//!    claimed a partial-patch hazard; that claim was wrong.
//! 2. The production binding drops stale-identity batches with only a
//!    notice string. This adapter surfaces a typed refusal the host can
//!    route exactly.

use super::state::{InstanceId, Intent};

/// The seven Strings keys the production binding routes — exactly the set
/// `native_part.rs::emit_batch` matches at 4k6 `20b76f87`.
pub const SUPPORTED_STRINGS_KEYS: [&str; 7] = [
    "decay",
    "brightness",
    "pickPosition",
    "stiffness",
    "bowPressure",
    "stereoWidth",
    "level",
];

/// One typed native write on the host's strings patch — the exact
/// key-to-field routing the production binding performs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StringsWrite {
    Decay(f32),
    Brightness(f32),
    PickPosition(f32),
    Stiffness(f32),
    BowPressure(f32),
    StereoWidth(f32),
    Level(f32),
}

/// Typed refusal — never a silent drop. Atomic: nothing writes when any
/// check fails.
#[derive(Clone, Debug, PartialEq)]
pub enum AdapterRefusal {
    /// The host's bound identity moved since the batch was prepared — the
    /// production binding's "Selection changed · reopen the instrument"
    /// truth, typed. Nothing writes.
    StaleIdentity,
    /// One key is outside the seven the host routes. Named exactly; the
    /// whole batch refuses so a gesture never splits into a partial patch.
    UnsupportedKey { key: &'static str },
    /// The batch mixes instances or carries non-parameter intents — the
    /// strings adapter routes single-instance parameter batches only.
    NotAParamBatch,
}

/// The host's bound identity triple, mirroring the production binding's
/// `(track, owner, document_revision)` guard.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HostIdentity {
    pub track: u64,
    pub owner: u64,
    pub revision: u64,
}

/// Adapt one emitted batch into typed native writes. Validation is
/// wholesale and ordered exactly: identity first (stale batches never
/// write), then batch shape, then every key — before any write is
/// produced. The returned writes are in batch order, one per intent.
pub fn adapt_strings_batch(
    intents: &[Intent],
    batch_identity: HostIdentity,
    current_identity: HostIdentity,
) -> Result<Vec<StringsWrite>, AdapterRefusal> {
    if batch_identity != current_identity {
        return Err(AdapterRefusal::StaleIdentity);
    }
    let mut instance: Option<InstanceId> = None;
    let mut writes = Vec::with_capacity(intents.len());
    for intent in intents {
        let Intent::SetParam {
            instance: handle,
            key,
            value,
        } = intent
        else {
            return Err(AdapterRefusal::NotAParamBatch);
        };
        match instance {
            None => instance = Some(*handle),
            Some(existing) if existing != *handle => return Err(AdapterRefusal::NotAParamBatch),
            _ => {}
        }
        if !value.is_finite() {
            return Err(AdapterRefusal::NotAParamBatch);
        }
        writes.push(match *key {
            "decay" => StringsWrite::Decay(*value),
            "brightness" => StringsWrite::Brightness(*value),
            "pickPosition" => StringsWrite::PickPosition(*value),
            "stiffness" => StringsWrite::Stiffness(*value),
            "bowPressure" => StringsWrite::BowPressure(*value),
            "stereoWidth" => StringsWrite::StereoWidth(*value),
            "level" => StringsWrite::Level(*value),
            other => return Err(AdapterRefusal::UnsupportedKey { key: other }),
        });
    }
    Ok(writes)
}
