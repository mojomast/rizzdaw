//! Shared mechanics for direct-manipulation scalar gestures.
//!
//! This module is internal plumbing for feature-specific contracts such as
//! envelope and filter graph editing. It centralizes freshness validation,
//! atomic multi-scalar patch writes and exact representation restoration;
//! hosts interact with the feature contracts rather than these types.

use super::control::{Gesture, ScalarControl};
use super::{Draft, modulation};
use rizz_dsp::forge::params::V1;
use serde_json::Value;

pub(super) fn explicit_entry(draft: &Draft, key: &str) -> Option<Value> {
    draft.patch()["set"].as_object()?.get(key).cloned()
}

#[derive(Clone, Debug)]
pub(super) struct DirectScalar {
    pub(super) control: ScalarControl,
    pub(super) baseline: Value,
    pub(super) baseline_entry: Option<Value>,
    pub(super) current_entry: Option<Value>,
    baseline_plain: f64,
    baseline_position: f64,
}

impl DirectScalar {
    pub(super) fn bind(draft: &Draft, key: &str) -> Option<Self> {
        let control = ScalarControl::bind(draft, key)?;
        let entry = explicit_entry(draft, key);
        Some(Self {
            baseline: control.value().clone(),
            baseline_plain: control.plain()?,
            baseline_position: control.normalized(),
            control,
            baseline_entry: entry.clone(),
            current_entry: entry,
        })
    }

    pub(super) fn validate(&self, draft: &Draft, stale: &str) -> Result<(), String> {
        let key = self.control.key();
        let current = ScalarControl::bind(draft, key).ok_or("Missing Forge direct control")?;
        if current.value() != self.control.value()
            || explicit_entry(draft, key) != self.current_entry
        {
            return Err(stale.into());
        }
        Ok(())
    }

    /// Compute a wire value from a cumulative physical-unit delta. Exact zero
    /// returns the baseline wire itself so log-taper round-trips cannot make
    /// an exact reversal look changed.
    pub(super) fn next_physical_wire(&self, delta: f64) -> Result<Value, String> {
        if delta == 0. {
            return Ok(self.baseline.clone());
        }
        if !delta.is_finite() {
            return Err("Unsupported Forge direct drag delta".into());
        }
        let descriptor = self.control.descriptor();
        let plain = (self.baseline_plain + delta)
            .clamp(f64::from(descriptor.min), f64::from(descriptor.max));
        self.control.change(Gesture::SetPlain(plain))
    }

    /// Compute a wire value from a cumulative normalized-position delta.
    /// This is the right unit when the manipulated visualization axis already
    /// uses the same normalized domain as the canonical wire taper.
    pub(super) fn next_position_wire(&self, delta: f64) -> Result<Value, String> {
        if delta == 0. {
            return Ok(self.baseline.clone());
        }
        if !delta.is_finite() {
            return Err("Unsupported Forge direct drag delta".into());
        }
        self.control.change(Gesture::SetPosition(
            (self.baseline_position + delta).clamp(0., 1.),
        ))
    }

    pub(super) fn refresh(&mut self, draft: &Draft) -> Result<(), String> {
        let key = self.control.key();
        self.control = ScalarControl::bind(draft, key).ok_or("Missing Forge direct control")?;
        self.current_entry = explicit_entry(draft, key);
        Ok(())
    }
}

/// Atomically write changed scalar wires into one draft revision. Values are
/// expected to come from the matching controls; unrelated patch state is not
/// replaced.
pub(super) fn write_wires(
    draft: &mut Draft,
    wires: &[(&DirectScalar, Value)],
) -> Result<bool, String> {
    let changed: Vec<_> = wires
        .iter()
        .filter(|(param, wire)| wire != param.control.value())
        .collect();
    if changed.is_empty() {
        return Ok(false);
    }
    let mut next = draft.patch().clone();
    let mut touched = None;
    for (param, wire) in changed {
        let key = param.control.key();
        next["set"][key] = wire.clone();
        if V1::destination(key).is_some() {
            touched = Some(key);
        }
    }
    modulation::check(&next)?;
    draft.current = next;
    if let Some(key) = touched {
        draft.last = Some(key);
    }
    draft.bumped();
    Ok(true)
}

/// Restore the exact implicit/explicit representation captured at gesture
/// start in one draft revision. Returns whether restoration was needed.
pub(super) fn restore_representation(
    draft: &mut Draft,
    params: &[&DirectScalar],
) -> Result<bool, String> {
    if !params
        .iter()
        .any(|param| param.baseline_entry != param.current_entry)
    {
        return Ok(false);
    }
    let mut next = draft.patch().clone();
    for param in params {
        let key = param.control.key();
        if let Some(value) = &param.baseline_entry {
            next["set"][key] = value.clone();
        } else if let Some(set) = next["set"].as_object_mut() {
            set.remove(key);
        }
    }
    modulation::check(&next)?;
    draft.current = next;
    draft.bumped();
    Ok(true)
}
