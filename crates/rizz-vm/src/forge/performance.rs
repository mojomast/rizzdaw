//! Host-neutral factory performance-mapping feedback and edit semantics.
//!
//! Factory performance mappings are the preset-authored shortcuts exposed in
//! `inputs.mappings`. They are distinct from patch-owned `macro1..macro8`
//! matrix sources: a mapping writes an existing destination through a narrower
//! musically useful span. This contract only interprets canonical patch state
//! and existing mapping metadata. It does not create host parameter IDs,
//! synthesis features, or host undo.

use rizz_dsp::forge::params::V1;
use serde::Serialize;
use serde_json::Value;

use super::control::ScalarTransaction;
use super::{Draft, Mapping, WOBBLE_RATES, control};

/// Canonical kind of one factory performance shortcut.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PerformanceMappingKind {
    /// Continuous scalar span `0..=performance_max` on the target.
    Continuous,
    /// Four-division Wobble Rate bucket control over canonical `WOBBLE_RATES`.
    WobbleRate,
    /// The mapping metadata does not identify a supported performance target.
    Unsupported,
}

/// One performance-mapping lane. Positions are normalized in the mapping's own
/// `0..=1` performance coordinate. `start_normalized` and `end_normalized` are
/// the corresponding canonical destination-normalized endpoints, which are
/// intentionally not always `0..=1` on the destination (for example matrix
/// depth and narrowed drive spans).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PerformanceMappingView {
    pub label: String,
    pub key: String,
    pub target_caption: String,
    pub kind: PerformanceMappingKind,
    pub supported: bool,
    pub enabled: bool,
    pub position: f64,
    pub outside_range: bool,
    pub value_text: String,
    pub range_text: String,
    pub start_normalized: f64,
    pub end_normalized: f64,
    pub endpoint_text: String,
    pub state_text: String,
    pub help: String,
}

/// True when this mapping is the canonical four-division Wobble Rate shortcut.
pub fn is_wobble_rate_mapping(mapping: &Mapping) -> bool {
    mapping.key == "lfo1.sync" && mapping.label == "Wobble Rate"
}

fn continuous_max(mapping: &Mapping) -> Option<f64> {
    mapping.performance_max().map(f64::from)
}

/// Map a normalized performance position to one canonical Wobble division.
pub fn wobble_rate_at_position(position: f64) -> Option<&'static str> {
    if !position.is_finite() || !(0. ..=1.).contains(&position) {
        return None;
    }
    WOBBLE_RATES
        .get(((position * WOBBLE_RATES.len() as f64) as usize).min(WOBBLE_RATES.len() - 1))
        .copied()
}

/// Current normalized position of a supported performance mapping. Wobble Rate
/// positions are bucket centers so exact endpoint edits remain stable under the
/// factory bucket expansion.
pub fn performance_mapping_position(draft: &Draft, mapping: &Mapping) -> Option<f64> {
    if is_wobble_rate_mapping(mapping) {
        let rate = draft.value("lfo1.sync")?;
        let rate = rate.as_str()?;
        let index = WOBBLE_RATES
            .iter()
            .position(|candidate| *candidate == rate)?;
        return Some((index as f64 + 0.5) / WOBBLE_RATES.len() as f64);
    }
    let max = continuous_max(mapping)?;
    let plain = draft.plain(&mapping.key)?;
    Some((plain / max).clamp(0., 1.))
}

/// Begin a scalar transaction for a continuous performance mapping. Hosts can
/// use this for pointer gestures whose cancellation must restore the exact
/// destination representation without discarding unrelated draft edits.
pub fn performance_mapping_transaction_begin(
    draft: &Draft,
    mapping: &Mapping,
) -> Result<ScalarTransaction, String> {
    if is_wobble_rate_mapping(mapping) || continuous_max(mapping).is_none() {
        return Err(format!(
            "{}: continuous performance transaction unavailable",
            mapping.label
        ));
    }
    ScalarTransaction::begin(draft, &mapping.key)
        .ok_or_else(|| format!("{}: missing performance destination", mapping.label))
}

/// Apply a normalized position inside a continuous performance transaction.
pub fn performance_mapping_transaction_set_position(
    transaction: &mut ScalarTransaction,
    draft: &mut Draft,
    mapping: &Mapping,
    position: f64,
) -> Result<bool, String> {
    if !position.is_finite() || !(0. ..=1.).contains(&position) {
        return Err(format!(
            "{}: expected normalized performance position 0–1",
            mapping.label
        ));
    }
    let max = continuous_max(mapping)
        .ok_or_else(|| format!("{}: unsupported performance mapping", mapping.label))?;
    transaction.change_performance(draft, mapping, position * max)
}

/// Apply a normalized performance-mapping position through canonical patch
/// semantics. Continuous spans use `Draft::performance`; Wobble Rate uses
/// `Draft::wobble_rate`, including its canonical rate-pattern clearing.
pub fn performance_mapping_set_position(
    draft: &mut Draft,
    mapping: &Mapping,
    position: f64,
) -> Result<bool, String> {
    if !position.is_finite() || !(0. ..=1.).contains(&position) {
        return Err(format!(
            "{}: expected normalized performance position 0–1",
            mapping.label
        ));
    }
    if is_wobble_rate_mapping(mapping) {
        let rate = wobble_rate_at_position(position)
            .ok_or_else(|| format!("{}: invalid Wobble Rate position", mapping.label))?;
        let before = draft.edit_revision();
        draft.wobble_rate(rate)?;
        return Ok(draft.edit_revision() != before);
    }
    let max = continuous_max(mapping)
        .ok_or_else(|| format!("{}: unsupported performance mapping", mapping.label))?;
    let before = draft.edit_revision();
    draft.performance(mapping, position * max)?;
    Ok(draft.edit_revision() != before)
}

/// Keyboard stepping in the normalized performance coordinate. Coarse steps
/// are 1% of the performance span and fine steps are 0.1%.
pub fn performance_mapping_step(
    draft: &mut Draft,
    mapping: &Mapping,
    steps: f64,
    fine: bool,
) -> Result<bool, String> {
    if !steps.is_finite() {
        return Err("Performance keyboard step count must be finite".into());
    }
    let current = performance_mapping_position(draft, mapping)
        .or_else(|| is_wobble_rate_mapping(mapping).then_some(0.))
        .ok_or_else(|| format!("{}: unsupported performance mapping", mapping.label))?;
    let step = if fine { 0.001 } else { 0.01 };
    performance_mapping_set_position(draft, mapping, (current + steps * step).clamp(0., 1.))
}

/// Parse exact performance text. Continuous mappings accept canonical target
/// text and constrain it to the narrowed performance span; Wobble Rate accepts
/// only one of its four canonical divisions.
pub fn performance_mapping_type(
    draft: &mut Draft,
    mapping: &Mapping,
    text: &str,
) -> Result<bool, String> {
    if is_wobble_rate_mapping(mapping) {
        let rate = text.trim();
        if !WOBBLE_RATES.contains(&rate) {
            return Err(format!("{}: choose 1/4, 1/8, 1/8T or 1/16", mapping.label));
        }
        let before = draft.edit_revision();
        draft.wobble_rate(rate)?;
        return Ok(draft.edit_revision() != before);
    }
    let max = continuous_max(mapping)
        .ok_or_else(|| format!("{}: unsupported performance mapping", mapping.label))?;
    let descriptor = V1::get(&mapping.key)
        .ok_or_else(|| format!("{}: unknown performance destination", mapping.label))?;
    let wire = control::parse(descriptor, text)?;
    let plain = wire
        .as_f64()
        .and_then(|wire| descriptor.denormalize(wire))
        .ok_or_else(|| format!("{}: invalid performance value", mapping.label))?;
    if !(0. ..=max).contains(&plain) {
        return Err(format!("{}: expected 0–{max}", mapping.label));
    }
    let before = draft.edit_revision();
    draft.performance(mapping, plain)?;
    Ok(draft.edit_revision() != before)
}

/// Complete host-neutral presentation state for one supplied performance
/// mapping. Unsupported mappings remain visible and disabled rather than
/// pretending to control sound.
pub fn performance_mapping_view(
    draft: &Draft,
    mapping: &Mapping,
) -> Result<PerformanceMappingView, String> {
    let descriptor = V1::get(&mapping.key);
    let target_caption = if descriptor.is_some() {
        mapping.key.clone()
    } else {
        "Unknown destination".into()
    };
    let wobble = is_wobble_rate_mapping(mapping);
    let max = continuous_max(mapping);
    let supported = descriptor.is_some() && (wobble || max.is_some());
    let kind = if wobble {
        PerformanceMappingKind::WobbleRate
    } else if max.is_some() {
        PerformanceMappingKind::Continuous
    } else {
        PerformanceMappingKind::Unsupported
    };

    let (range_text, start_normalized, end_normalized) = if wobble {
        let positions = WOBBLE_RATES
            .iter()
            .filter_map(|rate| {
                descriptor.and_then(|d| control::position(d, &Value::String((*rate).into())))
            })
            .collect::<Vec<_>>();
        let start = positions.first().copied().unwrap_or(0.);
        let end = positions.last().copied().unwrap_or(1.);
        (
            format!(
                "{} → {}",
                WOBBLE_RATES[0],
                WOBBLE_RATES[WOBBLE_RATES.len() - 1]
            ),
            start,
            end,
        )
    } else if let (Some(descriptor), Some(max)) = (descriptor, max) {
        let start = descriptor.normalize(0.).unwrap_or(0.);
        let end = descriptor.normalize(max).unwrap_or(1.);
        (format!("0–{max} {}", descriptor.unit), start, end)
    } else {
        ("Unsupported mapping".into(), 0., 1.)
    };

    let raw_position = if wobble {
        performance_mapping_position(draft, mapping)
    } else if let (Some(max), Some(plain)) = (max, draft.plain(&mapping.key)) {
        Some((plain / max).clamp(0., 1.))
    } else {
        None
    };
    let unclamped = if wobble {
        raw_position
    } else if let (Some(max), Some(plain)) = (max, draft.plain(&mapping.key)) {
        Some(plain / max)
    } else {
        None
    };
    let rate_outside_range = wobble
        && draft
            .value("lfo1.sync")
            .and_then(|value| value.as_str().map(str::to_owned))
            .is_some_and(|rate| !WOBBLE_RATES.contains(&rate.as_str()));
    let outside_range = rate_outside_range || unclamped.is_some_and(|x| !(0. ..=1.).contains(&x));
    let position = raw_position.unwrap_or(0.).clamp(0., 1.);

    let value_text = if wobble {
        draft
            .value("lfo1.sync")
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_else(|| "unknown".into())
    } else if let Some(descriptor) = descriptor {
        draft
            .value(&mapping.key)
            .map(|wire| control::readout(descriptor, &wire))
            .unwrap_or_else(|| "unknown".into())
    } else {
        "unknown".into()
    };

    let endpoint_text = format!("{start_normalized:.2}→{end_normalized:.2} normalized");
    let state_text = if !supported {
        format!(
            "Unmapped: {label} has no supported performance destination",
            label = mapping.label
        )
    } else if outside_range {
        "Current target is outside this performance span; editing starts at the nearest endpoint"
            .into()
    } else if wobble && draft.value("lfo1.pattern").is_some() {
        "Rate pattern active; the next Wobble Rate edit clears it".into()
    } else {
        format!("{range_text} · {endpoint_text}")
    };
    let help = if supported {
        format!(
            "{} controls {} ({}) over {}. Canonical destination endpoints are {}. The control is normalized 0–1 across that performance span.",
            mapping.label, mapping.key, target_caption, range_text, endpoint_text
        )
    } else {
        format!(
            "Unmapped: {} does not identify a supported performance destination, so it is disabled and cannot affect sound.",
            mapping.label
        )
    };

    Ok(PerformanceMappingView {
        label: mapping.label.clone(),
        key: mapping.key.clone(),
        target_caption,
        kind,
        supported,
        enabled: supported,
        position,
        outside_range,
        value_text,
        range_text,
        start_normalized,
        end_normalized,
        endpoint_text,
        state_text,
        help,
    })
}

/// One pinned performance control. Pins are keyed by the canonical descriptor
/// key — never by position, index or caption — so a pin survives patch
/// replacement exactly when the descriptor still exists and remains a
/// continuous performance-meaningful scalar.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PinnedPerformanceEntry {
    pub order: usize,
    pub key: String,
    pub caption: String,
    pub accessibility_label: String,
}

/// Host-neutral pinned performance controls layout. `patch_identity` is the
/// canonical digest of the patch the layout was derived against: after a
/// bank change replaces the patch, hosts must treat the layout as
/// invalidated and re-derive it rather than reusing positional state.
/// Entries preserve the host's pin order deterministically; duplicate keys
/// collapse to the first pin position.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PinnedPerformanceLayout {
    pub entries: Vec<PinnedPerformanceEntry>,
    pub patch_identity: String,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: control::LogicalRect,
}

fn pin_key_valid(key: &str) -> bool {
    // Matrix override wires are modulation implementation detail, not
    // performance controls; continuous scalar descriptors are pin-able.
    !key.starts_with("matrix.")
        && V1::get(key).is_some_and(|descriptor| {
            matches!(
                descriptor.taper,
                rizz_dsp::forge::params::Taper::Linear | rizz_dsp::forge::params::Taper::Log
            )
        })
}

/// Derive the pinned performance layout for the host's pin list. Pin order is
/// preserved exactly and deterministically; duplicate pins collapse to their
/// first position; keys that are not continuous canonical performance
/// scalars reject the whole layout explicitly rather than silently dropping.
pub fn pinned_performance_layout(
    draft: &Draft,
    pinned_keys: &[String],
    bounds: control::LogicalRect,
) -> Result<PinnedPerformanceLayout, String> {
    for key in pinned_keys {
        if !pin_key_valid(key) {
            return Err(format!(
                "Pinned performance key {key} is not a continuous canonical performance scalar"
            ));
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut entries = Vec::new();
    for (order, key) in pinned_keys.iter().enumerate() {
        if !seen.insert(key.as_str()) {
            continue;
        }
        let control = control::ScalarControl::bind(draft, key)
            .ok_or_else(|| format!("Missing Forge control {key}"))?;
        let caption = control::rotary_control_caption(key)
            .unwrap_or_else(|| key.rsplit('.').next().unwrap_or(key))
            .to_owned();
        entries.push(PinnedPerformanceEntry {
            order,
            key: key.clone(),
            caption: caption.clone(),
            accessibility_label: control.accessibility_label(&caption),
        });
    }
    let patch_identity = super::bank::PortablePatch::from_patch(draft.original().clone())
        .map(|portable| portable.sound_digest().to_owned())
        .unwrap_or_else(|_| "unavailable".into());
    let text = format!(
        "{} pinned performance controls keyed by descriptor",
        entries.len()
    );
    let accessibility_text = format!(
        "{} pinned performance controls in pin order: {}. Pins are keyed by canonical descriptor and invalidate after bank changes.",
        entries.len(),
        entries
            .iter()
            .map(|entry| entry.caption.clone())
            .collect::<Vec<_>>()
            .join(", ")
    );
    Ok(PinnedPerformanceLayout {
        entries,
        patch_identity,
        text,
        accessibility_text,
        bounds,
    })
}

/// Invalidation evidence: a layout is current only when the draft's original
/// patch identity still matches the identity the layout was derived against.
/// After a bank change or preset replacement the identity differs and hosts
/// must re-derive; editing scalars within the same patch does not invalidate
/// because the pins key descriptor identity, not patch data.
pub fn pinned_performance_layout_current(layout: &PinnedPerformanceLayout, draft: &Draft) -> bool {
    super::bank::PortablePatch::from_patch(draft.original().clone())
        .map(|portable| portable.sound_digest() == layout.patch_identity)
        .unwrap_or(false)
}
