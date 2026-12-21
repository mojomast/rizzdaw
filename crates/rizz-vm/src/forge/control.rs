//! Descriptor-driven scalar control contract shared by Forge hosts.
//!
//! The model owns canonical wire conversion, stepping, reset, formatting and
//! accessibility text. Hosts still own drawing, focus, gestures, undo and
//! publication.
use super::pitch::{comma_grouping_candidate, parse_pitch_cents, pitch_readout};
use super::{Draft, Target, json};
use rizz_dsp::forge::params::{DESCRIPTORS, Descriptor, Taper, V1};
use serde::Serialize;
use serde_json::Value;

mod rotary;
pub use rotary::*;

#[derive(Clone, Debug, PartialEq)]
pub enum Gesture {
    /// Set the host-independent normalized control position.
    SetPosition(f64),
    /// Set a continuous control in physical units.
    SetPlain(f64),
    /// One unit is one coarse keyboard increment. Continuous controls use one
    /// percent of the normalized span; discrete controls use one item.
    Step(f64),
    Reset,
    /// Parse direct numeric entry or an exact choice label.
    Type(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Role {
    Slider,
    SpinButton,
    CheckBox,
    Choice,
}

/// Ratio applied to a coarse continuous step when the host's fine modifier
/// is active. Discrete controls still move exactly one item.
pub const FINE_STEP_RATIO: f64 = 0.1;

/// Logical-point pointer travel for one full normalized knob span. Hosts
/// translate physical pixels to logical points through their embedding scale.
pub const KNOB_DRAG_SPAN_POINTS: f32 = 180.;

/// Host-independent accumulator for fractional wheel input on discrete
/// controls. Continuous controls consume fractional detents directly; discrete
/// controls retain sub-detent movement here until it forms a whole item step.
/// Keep one accumulator per visible discrete control/editor session. Reset it
/// when focus, host automation, preset replacement or another input modality
/// supersedes that control.
#[derive(Clone, Debug, Default)]
pub struct DiscreteStepAccumulator {
    remainder: f64,
}

impl DiscreteStepAccumulator {
    pub fn reset(&mut self) {
        self.remainder = 0.;
    }

    /// Signed fractional item movement not yet emitted as a whole step.
    pub fn pending(&self) -> f64 {
        self.remainder
    }

    /// Add canonical wheel detents and return the whole discrete step count to
    /// pass through [`ScalarControl::step_gesture`]. Opposite fractions cancel
    /// before either direction emits. Movement is clamped at the control
    /// bounds without invisible debt: input accumulated beyond an edge is
    /// discarded rather than delaying the first reverse step.
    pub fn push(&mut self, control: &ScalarControl, detents: f64) -> Result<f64, String> {
        if matches!(control.descriptor.taper, Taper::Linear | Taper::Log) {
            return Err("Discrete step accumulator requires a discrete Forge control".into());
        }
        if !detents.is_finite() {
            return Err("Unsupported Forge gesture".into());
        }
        let step = control.normalized_step();
        let current = (control.normalized() / step).round();
        let last = (1. / step).round();
        self.remainder += detents;
        if !self.remainder.is_finite() {
            self.reset();
            return Err("Unsupported Forge gesture".into());
        }
        if (current == last && self.remainder > 0.) || (current == 0. && self.remainder < 0.) {
            self.remainder = 0.;
        }
        let whole = self.remainder.trunc();
        self.remainder -= whole;
        if whole == 0. {
            return Ok(0.);
        }

        let desired = current + whole;
        let target = desired.clamp(0., last);
        let emitted = target - current;
        if target != desired
            || (target == last && self.remainder > 0.)
            || (target == 0. && self.remainder < 0.)
        {
            self.remainder = 0.;
        }
        Ok(emitted)
    }
}

/// Canonical linear knob-drag conversion: right or upward pointer travel is
/// positive (`dy` is positive downward), the dominant axis wins, and fine mode
/// multiplies travel by ten.
/// Returns `None` for non-finite input. Hosts still own pointer capture,
/// cancellation routing and whether a control uses linear or rotary drawing.
pub fn knob_position_delta(dx: f32, dy: f32, fine: bool) -> Option<f64> {
    if !dx.is_finite() || !dy.is_finite() {
        return None;
    }
    let axis = if dx.abs() > dy.abs() { dx } else { -dy };
    let travel = if fine {
        f64::from(KNOB_DRAG_SPAN_POINTS) / FINE_STEP_RATIO
    } else {
        f64::from(KNOB_DRAG_SPAN_POINTS)
    };
    Some(f64::from(axis) / travel)
}

/// Semantic groups used by deep scalar editors and keyboard roving order.
/// Matrix slots are deliberately excluded: their source/via/destination and
/// depth controls belong to the modulation-matrix surface instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ControlSection {
    Voice,
    Oscillator1,
    Oscillator2,
    Filter1,
    Filter2,
    Envelope1,
    Envelope2,
    Envelope3,
    Lfo1,
    Lfo2,
    Lfo3,
    Lfo4,
    Steps1,
    Steps2,
    Steps3,
    Steps4,
    Macros,
}

impl ControlSection {
    pub const ALL: [Self; 17] = [
        Self::Voice,
        Self::Oscillator1,
        Self::Oscillator2,
        Self::Filter1,
        Self::Filter2,
        Self::Envelope1,
        Self::Envelope2,
        Self::Envelope3,
        Self::Lfo1,
        Self::Lfo2,
        Self::Lfo3,
        Self::Lfo4,
        Self::Steps1,
        Self::Steps2,
        Self::Steps3,
        Self::Steps4,
        Self::Macros,
    ];

    /// Concise visual title for tabs, menus and section headers.
    pub fn title(self) -> &'static str {
        match self {
            Self::Voice => "Voice",
            Self::Oscillator1 => "Osc 1",
            Self::Oscillator2 => "Osc 2",
            Self::Filter1 => "Filter 1",
            Self::Filter2 => "Filter 2",
            Self::Envelope1 => "Env 1",
            Self::Envelope2 => "Env 2",
            Self::Envelope3 => "Env 3",
            Self::Lfo1 => "LFO 1",
            Self::Lfo2 => "LFO 2",
            Self::Lfo3 => "LFO 3",
            Self::Lfo4 => "LFO 4",
            Self::Steps1 => "Steps 1",
            Self::Steps2 => "Steps 2",
            Self::Steps3 => "Steps 3",
            Self::Steps4 => "Steps 4",
            Self::Macros => "Macros",
        }
    }

    /// Full spoken section name for accessibility consumers.
    pub fn accessibility_caption(self) -> &'static str {
        match self {
            Self::Voice => "Voice and routing",
            Self::Oscillator1 => "Oscillator 1",
            Self::Oscillator2 => "Oscillator 2",
            Self::Filter1 => "Filter 1",
            Self::Filter2 => "Filter 2",
            Self::Envelope1 => "Envelope 1",
            Self::Envelope2 => "Envelope 2",
            Self::Envelope3 => "Envelope 3",
            Self::Lfo1 => "LFO 1",
            Self::Lfo2 => "LFO 2",
            Self::Lfo3 => "LFO 3",
            Self::Lfo4 => "LFO 4",
            Self::Steps1 => "LFO 1 steps",
            Self::Steps2 => "LFO 2 steps",
            Self::Steps3 => "LFO 3 steps",
            Self::Steps4 => "LFO 4 steps",
            Self::Macros => "Performance macros",
        }
    }

    /// Canonical descriptors in registry order. This is the stable roving
    /// keyboard order for one section; visual layout remains responsive.
    pub fn controls(self) -> impl Iterator<Item = &'static Descriptor> {
        DESCRIPTORS
            .iter()
            .filter(move |descriptor| section_for_valid_key(descriptor.key) == Some(self))
    }
}

fn section_for_valid_key(key: &str) -> Option<ControlSection> {
    if key.starts_with("matrix.") {
        return None;
    }
    if matches!(key, "mode" | "polyphony" | "routing") || key.starts_with("glide.") {
        return Some(ControlSection::Voice);
    }
    if key.starts_with("macro") {
        return Some(ControlSection::Macros);
    }
    let (family, rest) = key.split_once('.')?;
    Some(match family {
        "osc1" => ControlSection::Oscillator1,
        "osc2" => ControlSection::Oscillator2,
        "filter1" => ControlSection::Filter1,
        "filter2" => ControlSection::Filter2,
        "env1" => ControlSection::Envelope1,
        "env2" => ControlSection::Envelope2,
        "env3" => ControlSection::Envelope3,
        "lfo1" if rest.starts_with("step.") => ControlSection::Steps1,
        "lfo2" if rest.starts_with("step.") => ControlSection::Steps2,
        "lfo3" if rest.starts_with("step.") => ControlSection::Steps3,
        "lfo4" if rest.starts_with("step.") => ControlSection::Steps4,
        "lfo1" => ControlSection::Lfo1,
        "lfo2" => ControlSection::Lfo2,
        "lfo3" => ControlSection::Lfo3,
        "lfo4" => ControlSection::Lfo4,
        _ => return None,
    })
}

/// Resolve the semantic deep-editor section for one canonical scalar key.
/// Unknown keys and matrix-slot depth overrides return `None`.
pub fn control_section(key: &str) -> Option<ControlSection> {
    V1::get(key)?;
    section_for_valid_key(key)
}

#[derive(Clone, Debug)]
pub struct ScalarControl {
    descriptor: &'static Descriptor,
    value: Value,
}

/// Scalar-scoped, revision-checked view of one canonical control.
///
/// This is the native-consumer snapshot shape: it never serializes the patch
/// and clones at most the addressed scalar wire value. Poll
/// [`Draft::edit_revision`] once per frame; when it changes, rebind visible
/// snapshots. Target/revision mismatches must invalidate the host control
/// rather than write stale state back.
#[derive(Clone, Debug)]
pub struct ScalarSnapshot {
    control: ScalarControl,
    target: Target,
    edit_revision: u64,
}

impl ScalarSnapshot {
    pub fn bind(draft: &Draft, key: &str) -> Option<Self> {
        let control = ScalarControl::bind(draft, key)?;
        Some(Self {
            control,
            target: draft.target(),
            edit_revision: draft.edit_revision(),
        })
    }

    pub fn control(&self) -> &ScalarControl {
        &self.control
    }

    pub fn edit_revision(&self) -> u64 {
        self.edit_revision
    }

    pub fn validate(&self, draft: &Draft) -> Result<(), String> {
        if draft.target() != self.target {
            return Err("Stale Forge scalar snapshot target".into());
        }
        if draft.edit_revision() != self.edit_revision {
            return Err("Stale Forge scalar snapshot revision".into());
        }
        Ok(())
    }
}

/// Terminal result of one host scalar gesture. Hosts use this to decide
/// whether the gesture produced a canonical wire edit; undo, publication and
/// automation notification remain host responsibilities.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum ScalarGestureEnd {
    Commit { changed: bool },
    Cancel { restored: bool },
}

/// One focused scalar edit session against a draft.
///
/// The transaction applies every `change` through the canonical `ScalarControl`
/// immediately, while retaining the pre-gesture wire representation so exact
/// reversal or cancellation restores even an originally implicit value. Hosts
/// serialize scalar transactions and still own physical input routing, undo and
/// publication.
#[derive(Clone, Debug)]
pub struct ScalarTransaction {
    control: ScalarControl,
    target: Target,
    baseline: Value,
    baseline_entry: Option<Value>,
    current_entry: Option<Value>,
    last_touched: Option<&'static str>,
    grit: Option<f64>,
}

fn explicit_entry(draft: &Draft, key: &str) -> Option<Value> {
    draft.patch()["set"].as_object()?.get(key).cloned()
}

fn restore_entry(draft: &mut Draft, key: &str, entry: &Option<Value>) -> Result<(), String> {
    let mut next = draft.patch().clone();
    if let Some(value) = entry {
        next["set"][key] = value.clone();
    } else if let Some(set) = next["set"].as_object_mut() {
        set.remove(key);
    }
    super::modulation::check(&next)?;
    draft.current = next;
    draft.bumped();
    Ok(())
}

impl ScalarTransaction {
    pub fn begin(draft: &Draft, key: &str) -> Option<Self> {
        let control = ScalarControl::bind(draft, key)?;
        let entry = explicit_entry(draft, key);
        Some(Self {
            baseline: control.value.clone(),
            control,
            target: draft.target(),
            baseline_entry: entry.clone(),
            current_entry: entry,
            last_touched: draft.last_touched(),
            grit: draft.grit,
        })
    }

    pub fn control(&self) -> &ScalarControl {
        &self.control
    }

    /// Validate that the draft still contains the exact scalar state captured
    /// by this transaction. Hosts can use this when focus, host automation or
    /// a UI refresh may invalidate an open gesture before the next mutation.
    pub fn validate(&self, draft: &Draft) -> Result<(), String> {
        self.validate_draft(draft)
    }

    /// Canonical wire value captured when the gesture began.
    pub fn baseline(&self) -> &Value {
        &self.baseline
    }

    /// Explicit patch entry captured when the gesture began. `None` means the
    /// opening value was an implicit descriptor default, so exact rollback
    /// must remove any override written during the gesture rather than write
    /// the default back explicitly.
    pub fn baseline_override(&self) -> Option<&Value> {
        self.baseline_entry.as_ref()
    }

    /// Normalized position captured when the gesture began. Continuous
    /// direct-manipulation input adds cumulative host deltas to this stable
    /// origin rather than accumulating error through the mutable control.
    pub fn baseline_normalized(&self) -> f64 {
        position(self.control.descriptor, &self.baseline).unwrap_or_default()
    }

    fn validate_draft(&self, draft: &Draft) -> Result<(), String> {
        if draft.target() != self.target {
            return Err("Stale Forge scalar transaction target".into());
        }
        let current =
            ScalarControl::bind(draft, self.control.key()).ok_or("Missing Forge control")?;
        if current.value() != self.control.value()
            || explicit_entry(draft, self.control.key()) != self.current_entry
        {
            return Err("Stale Forge scalar control".into());
        }
        Ok(())
    }

    fn restore_metadata(&self, draft: &mut Draft) {
        if draft.last != self.last_touched || draft.grit != self.grit {
            draft.last = self.last_touched;
            draft.grit = self.grit;
            draft.bumped();
        }
    }

    fn finish_noop(&self, draft: &mut Draft) -> Result<(), String> {
        if self.current_entry != self.baseline_entry {
            restore_entry(draft, self.control.key(), &self.baseline_entry)?;
        }
        self.restore_metadata(draft);
        Ok(())
    }

    /// Apply one canonical control input and report whether this input mutated
    /// the wire value. The target and scalar state are validated before any
    /// mutation so a stale transaction cannot overwrite a newer draft.
    pub fn change(&mut self, draft: &mut Draft, gesture: Gesture) -> Result<bool, String> {
        self.validate_draft(draft)?;
        let changed = self.control.apply(draft, gesture)?;
        self.control =
            ScalarControl::bind(draft, self.control.key()).ok_or("Missing Forge control")?;
        self.current_entry = explicit_entry(draft, self.control.key());
        Ok(changed)
    }

    /// Apply one continuous factory-performance input in physical units while
    /// preserving `Draft::performance` metadata such as the explicit Grit
    /// insert association. The transaction still validates, commits and
    /// cancels the destination scalar exactly.
    pub fn change_performance(
        &mut self,
        draft: &mut Draft,
        mapping: &super::Mapping,
        plain: f64,
    ) -> Result<bool, String> {
        if self.control.key() != mapping.key {
            return Err(format!(
                "Performance mapping {} does not target {}",
                mapping.label,
                self.control.key()
            ));
        }
        self.validate_draft(draft)?;
        let before = self.control.value().clone();
        draft.performance(mapping, plain)?;
        self.control =
            ScalarControl::bind(draft, self.control.key()).ok_or("Missing Forge control")?;
        self.current_entry = explicit_entry(draft, self.control.key());
        Ok(self.control.value() != &before)
    }

    /// End the gesture normally. `changed` compares the final canonical wire
    /// value with the value captured at `begin`. Exact reversal also restores
    /// the baseline representation, including an originally absent override.
    pub fn commit(self, draft: &mut Draft) -> Result<ScalarGestureEnd, String> {
        self.validate_draft(draft)?;
        let changed = self.control.value != self.baseline;
        if !changed {
            self.finish_noop(draft)?;
        }
        Ok(ScalarGestureEnd::Commit { changed })
    }

    /// End the gesture as a cancellation, restoring the scalar representation
    /// and edit metadata captured at `begin` without discarding unrelated draft
    /// edits.
    pub fn cancel(self, draft: &mut Draft) -> Result<ScalarGestureEnd, String> {
        self.validate_draft(draft)?;
        let restored = self.current_entry != self.baseline_entry;
        if restored {
            restore_entry(draft, self.control.key(), &self.baseline_entry)?;
        }
        self.restore_metadata(draft);
        Ok(ScalarGestureEnd::Cancel { restored })
    }
}

fn lfo_rate_key(key: &str) -> bool {
    matches!(key, "lfo1.rate" | "lfo2.rate" | "lfo3.rate" | "lfo4.rate")
}

fn explicit_lfo_period_entry(key: &str, text: &str) -> bool {
    if !lfo_rate_key(key) {
        return false;
    }
    let normalized = text.trim().replace('−', "-").to_ascii_lowercase();
    normalized.ends_with("ms") || normalized.ends_with('s')
}

fn validate_lfo_period_entry_mode(draft: &Draft, key: &str) -> Result<(), String> {
    let Some(family) = key.strip_suffix(".rate") else {
        return Ok(());
    };
    let pattern_key = format!("{family}.pattern");
    if draft.rate_pattern(&pattern_key).is_some() {
        return Err(
            "LFO period entry requires free-running rate mode; the rate pattern owns step timing"
                .into(),
        );
    }
    let sync_key = format!("{family}.sync");
    if !draft
        .value(&sync_key)
        .is_some_and(|value| value.as_str() == Some("free"))
    {
        return Err(
            "LFO period entry requires free-running rate mode; musical synchronization owns the period"
                .into(),
        );
    }
    Ok(())
}

impl ScalarControl {
    pub fn bind(draft: &Draft, key: &str) -> Option<Self> {
        let descriptor = V1::get(key)?;
        let value = draft.value(key)?;
        (position(descriptor, &value).is_some()).then_some(Self { descriptor, value })
    }

    pub fn descriptor(&self) -> &'static Descriptor {
        self.descriptor
    }

    pub fn key(&self) -> &'static str {
        self.descriptor.key
    }

    pub fn value(&self) -> &Value {
        &self.value
    }

    pub fn normalized(&self) -> f64 {
        position(self.descriptor, &self.value).unwrap_or_default()
    }

    pub fn plain(&self) -> Option<f64> {
        self.value
            .as_f64()
            .and_then(|x| self.descriptor.denormalize(x))
    }

    pub fn readout(&self) -> String {
        readout(self.descriptor, &self.value)
    }

    /// Human-readable value for spoken accessibility. Compact visual pitch
    /// abbreviations are expanded into semitone/cent words; other controls use
    /// their canonical readout unchanged.
    pub fn accessibility_value(&self) -> String {
        if self.descriptor.unit == "cents"
            && let Some(plain) = self.plain()
            && let Ok(pitch) = pitch_readout(plain)
        {
            return pitch.accessibility_text;
        }
        self.readout()
    }

    pub fn role(&self) -> Role {
        match self.descriptor.taper {
            Taper::Linear | Taper::Log => Role::Slider,
            Taper::Integer => Role::SpinButton,
            Taper::Choice(_) if self.descriptor.is_boolean() => Role::CheckBox,
            Taper::Choice(_) => Role::Choice,
        }
    }

    pub fn accessibility_label(&self, caption: &str) -> String {
        format!("{caption} · {}", self.descriptor.key)
    }

    /// Non-localized fallback when the host has no concise visual caption.
    /// Hosts with a visible control name should prefer
    /// [`Self::accessibility_label`]; this fallback still keeps the canonical
    /// key discoverable instead of leaving the control unnamed.
    pub fn accessibility_fallback_label(&self) -> String {
        if self.key().starts_with("matrix.") {
            return format!("Modulation matrix · {}", self.key());
        }
        control_section(self.key()).map_or_else(
            || self.key().to_owned(),
            |section| format!("{} · {}", section.accessibility_caption(), self.key()),
        )
    }

    pub fn accessibility_help(&self) -> &'static str {
        self.descriptor.help
    }

    /// Normalized distance covered by one coarse step.
    pub fn normalized_step(&self) -> f64 {
        let d = self.descriptor;
        let steps = match d.taper {
            Taper::Linear | Taper::Log => 100.,
            _ => f64::from(d.max - d.min).max(1.),
        };
        1. / steps
    }

    /// Canonical keyboard/wheel step input. Fine mode scales continuous
    /// movement by [`FINE_STEP_RATIO`]; discrete controls ignore fine mode
    /// because their smallest useful movement is one item. Fractional wheel
    /// input for a discrete control should first pass through
    /// [`DiscreteStepAccumulator`] so sub-detent movement is not lost.
    pub fn step_gesture(&self, delta: f64, fine: bool) -> Gesture {
        let scale = if fine && matches!(self.descriptor.taper, Taper::Linear | Taper::Log) {
            FINE_STEP_RATIO
        } else {
            1.
        };
        Gesture::Step(delta * scale)
    }

    /// Compute the next canonical wire value without mutating a draft.
    pub fn change(&self, gesture: Gesture) -> Result<Value, String> {
        let d = self.descriptor;
        let current = position(d, &self.value).ok_or("Unsupported Forge value")?;
        Ok(match gesture {
            Gesture::SetPosition(x) if x.is_finite() => wire(d, x),
            Gesture::SetPlain(plain) if plain.is_finite() => {
                let x = d
                    .normalize(plain)
                    .ok_or_else(|| format!("Outside control range: {}", d.key))?;
                wire(d, x)
            }
            Gesture::Step(delta) if delta.is_finite() => {
                wire(d, current + delta * self.normalized_step())
            }
            Gesture::Reset => wire(d, default_position(d)),
            Gesture::Type(text) => parse(d, &text)?,
            _ => return Err("Unsupported Forge gesture".into()),
        })
    }

    /// Apply a validated edit through the canonical patch draft. Returns
    /// whether the wire value changed.
    pub fn apply(&self, draft: &mut Draft, gesture: Gesture) -> Result<bool, String> {
        if let Gesture::Type(text) = &gesture
            && explicit_lfo_period_entry(self.key(), text)
        {
            validate_lfo_period_entry_mode(draft, self.key())?;
        }
        let next = self.change(gesture)?;
        if next == self.value
            || position(self.descriptor, &next) == position(self.descriptor, &self.value)
        {
            return Ok(false);
        }
        draft.set(self.key(), next)?;
        Ok(true)
    }
}

pub fn position(d: &Descriptor, value: &Value) -> Option<f64> {
    let index = match d.taper {
        Taper::Linear | Taper::Log => return value.as_f64().filter(|x| (0.0..=1.).contains(x)),
        Taper::Integer => value.as_u64()? as f64,
        Taper::Choice(_) if d.is_boolean() => return Some(if value.as_bool()? { 1. } else { 0. }),
        Taper::Choice(items) => {
            let name = value.as_str()?;
            items.iter().position(|&item| item == name)? as f64
        }
    };
    let span = f64::from(d.max - d.min);
    (span > 0.).then(|| ((index - f64::from(d.min)) / span).clamp(0., 1.))
}

pub fn wire(d: &Descriptor, x: f64) -> Value {
    let x = x.clamp(0., 1.);
    let index = (f64::from(d.min) + x * f64::from(d.max - d.min)).round();
    match d.taper {
        Taper::Linear | Taper::Log => json!(x),
        Taper::Integer => json!(index as u64),
        Taper::Choice(_) if d.is_boolean() => json!(x >= 0.5),
        Taper::Choice(items) => json!(items[index as usize]),
    }
}

pub fn default_position(d: &Descriptor) -> f64 {
    match d.taper {
        Taper::Linear | Taper::Log => d
            .normalize(f64::from(d.default))
            .unwrap_or_else(|| f64::from(d.default - d.min) / f64::from(d.max - d.min)),
        _ => {
            let span = f64::from(d.max - d.min);
            if span > 0. {
                f64::from(d.default - d.min) / span
            } else {
                0.
            }
        }
    }
    .clamp(0., 1.)
}

fn has_nonzero_digit(text: &str) -> bool {
    text.chars().any(|c| c.is_ascii_digit() && c != '0')
}

/// Format `value` with `decimals` places, but never display a nonzero value
/// as zero. When the base precision would round to zero, precision extends
/// until the first significant digit appears (up to six places); beyond
/// that, an explicit below-precision `<0.000001` label is used rather than
/// printing `0.000000`. The sign is preserved, exact zero (including
/// negative zero) normalizes to positive zero, and non-finite input passes
/// through the plain formatter. Values already showing a nonzero digit at
/// base precision are bit-identical to the plain format.
pub fn precision_label(value: f64, decimals: usize) -> String {
    if !value.is_finite() {
        return format!("{value:.decimals$}");
    }
    if value == 0. {
        return format!("{:.decimals$}", 0.0_f64);
    }
    let base = format!("{value:.decimals$}");
    if has_nonzero_digit(&base) {
        return base;
    }
    for extra in (decimals + 1)..=6usize {
        let text = format!("{value:.extra$}");
        if has_nonzero_digit(&text) {
            return text;
        }
    }
    let sign = if value < 0. { "-" } else { "" };
    format!("{sign}<0.000001")
}

pub fn readout(d: &Descriptor, value: &Value) -> String {
    if let Some(plain) = value.as_f64().and_then(|x| d.denormalize(x)) {
        return match d.unit {
            "r" => precision_label(plain, 3usize),
            "s" if plain < 1. => format!("{} ms", precision_label(plain * 1000., 1usize)),
            "Hz" if plain >= 1000. * (1. - 1e-12) => format!("{:.3} kHz", plain / 1000.),
            "cents" => pitch_readout(plain)
                .map(|pitch| pitch.text)
                .unwrap_or_else(|_| "pitch unavailable".into()),
            "" => precision_label(plain, 2usize),
            unit => format!("{} {unit}", precision_label(plain, 2usize)),
        };
    }
    match value {
        Value::Bool(true) => "On".into(),
        Value::Bool(false) => "Off".into(),
        Value::String(name) => name.clone(),
        _ => value.to_string(),
    }
}

// Thousands groups never have a leading zero; that leaves `0,625`
// unambiguously available as a decimal-comma fraction.
/// Parse continuous physical input without quantizing it through the patch's
/// normalized wire representation. Endpoint input within the descriptor's f32
/// representation tolerance snaps to the exact endpoint, matching `parse`.
pub fn parse_plain(d: &Descriptor, text: &str) -> Result<f64, String> {
    if !matches!(d.taper, Taper::Linear | Taper::Log) {
        return Err(format!("Enter a continuous value for {}", d.key));
    }
    let text = text.trim();
    if d.unit == "cents" {
        let plain = parse_pitch_cents(text)
            .map_err(|_| format!("Enter pitch as semitones/cents for {}", d.key))?;
        if d.normalize(plain).is_none() {
            return Err(format!("Outside control range: {}", d.key));
        }
        return Ok(plain.clamp(f64::from(d.min), f64::from(d.max)));
    }
    let normalized = text.replace('−', "-").to_ascii_lowercase();
    let mut body = normalized.as_str();
    let mut factor = 1.;
    let mut scaled_unit = false;
    let lower = normalized.as_str();
    let period_entry = explicit_lfo_period_entry(d.key, text);
    if period_entry && lower.ends_with("ms") {
        factor = 0.001;
        body = body[..body.len() - 2].trim();
    } else if period_entry && lower.ends_with('s') {
        factor = 1.;
        body = body[..body.len() - 1].trim();
    } else if d.unit == "Hz" && lower.ends_with("khz") {
        factor = 1000.;
        scaled_unit = true;
        body = body[..body.len() - 3].trim();
    } else if d.unit == "Hz" && lower.ends_with('k') {
        factor = 1000.;
        scaled_unit = true;
        body = body[..body.len() - 1].trim();
    } else if d.unit == "s" && lower.ends_with("ms") {
        factor = 0.001;
        body = body[..body.len() - 2].trim();
    } else if !d.unit.is_empty() && lower.ends_with(&d.unit.to_ascii_lowercase()) {
        body = body[..body.len() - d.unit.len()].trim();
    } else if d.unit == "%" && body.ends_with('%') {
        body = body[..body.len() - 1].trim();
    }
    let decimal_body = body.replace(',', ".");
    let decimal_plain = decimal_body.parse::<f64>().ok().map(|v| v * factor);
    let grouped_plain = comma_grouping_candidate(body)
        .and_then(|grouped| grouped.parse::<f64>().ok())
        .map(|v| v * factor);
    let entry_plain = |plain: f64| {
        if period_entry {
            if plain <= 0. { f64::NAN } else { 1. / plain }
        } else {
            plain
        }
    };
    let in_range =
        |plain: Option<f64>| plain.is_some_and(|plain| d.normalize(entry_plain(plain)).is_some());
    let decimal_in_range = in_range(decimal_plain);
    let grouped_in_range = in_range(grouped_plain);
    if decimal_in_range && !scaled_unit && grouped_plain.is_some() && decimal_plain != grouped_plain
    {
        return Err(format!(
            "Ambiguous comma grouping for {}; use a decimal point or remove grouping",
            d.key
        ));
    }
    let plain = if decimal_in_range {
        decimal_plain
    } else if grouped_in_range {
        grouped_plain
    } else {
        decimal_plain.or(grouped_plain)
    };
    let plain = match plain {
        Some(plain) => plain,
        None => {
            if super::filter::cutoff_note_key(d.key)
                && let Some(note) = super::filter::parse_cutoff_note(text)
            {
                let parsed = note?;
                if d.normalize(parsed.exact_hz).is_none() {
                    return Err(super::filter::cutoff_note_range_error(d.key, &parsed));
                }
                parsed.exact_hz
            } else {
                return Err(format!("Enter a number for {}", d.key));
            }
        }
    };
    let plain = entry_plain(plain);
    if d.normalize(plain).is_none() {
        return Err(format!("Outside control range: {}", d.key));
    }
    Ok(plain.clamp(f64::from(d.min), f64::from(d.max)))
}

pub fn parse(d: &Descriptor, text: &str) -> Result<Value, String> {
    let text = text.trim();
    match d.taper {
        Taper::Linear | Taper::Log => {
            let plain = parse_plain(d, text)?;
            let normalized = d
                .normalize(plain)
                .ok_or_else(|| format!("Outside control range: {}", d.key))?;
            Ok(wire(d, normalized))
        }
        Taper::Integer => {
            let index = text
                .parse::<u64>()
                .map_err(|_| format!("Enter a whole number for {}", d.key))?;
            if (d.min as u64..=d.max as u64).contains(&index) {
                Ok(json!(index))
            } else {
                Err(format!("Outside control range: {}", d.key))
            }
        }
        Taper::Choice(_) if d.is_boolean() => match text.to_ascii_lowercase().as_str() {
            "on" | "true" | "1" => Ok(json!(true)),
            "off" | "false" | "0" => Ok(json!(false)),
            _ => Err(format!("Enter on or off for {}", d.key)),
        },
        Taper::Choice(items) => items
            .iter()
            .find(|&&item| item == text)
            .map(|&item| json!(item))
            .ok_or_else(|| format!("Choose a listed value for {}", d.key)),
    }
}

/// Unicode combining-mark ranges covering the blocks in common use. Without a
/// segmentation dependency the elision contract conservatively treats any
/// combining mark as part of the preceding cluster and never severes it.
fn is_combining_mark(c: char) -> bool {
    matches!(c as u32,
        0x0300..=0x036F | 0x0483..=0x0489 | 0x0591..=0x05BD | 0x05BF
        | 0x05C1..=0x05C2 | 0x05C4..=0x05C5 | 0x05C7 | 0x0610..=0x061A
        | 0x064B..=0x065F | 0x0670 | 0x06D6..=0x06DC | 0x06DF..=0x06E4
        | 0x06E7..=0x06E8 | 0x06EA..=0x06ED | 0x0711 | 0x0730..=0x074A
        | 0x07A6..=0x07B0 | 0x07EB..=0x07F3 | 0x0816..=0x0819
        | 0x081B..=0x0823 | 0x0825..=0x0827 | 0x0829..=0x082D
        | 0x0859..=0x085B | 0x08E3..=0x0902 | 0x093A | 0x093C
        | 0x0941..=0x0948 | 0x094D | 0x0951..=0x0957 | 0x0962..=0x0963
        | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF
        | 0xFE00..=0xFE0F | 0xFE20..=0xFE2F | 0xE0100..=0xE01EF)
}

/// Unicode-safe elision of a display label: the visible text never splits a
/// UTF-8 scalar, never severs a base character from its combining marks, and
/// the accessible full name is always the complete untruncated label. Width
/// is counted in Unicode scalar values as a host-neutral approximation;
/// presentation pixels remain host-owned.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LabelElision {
    pub visible: String,
    pub full: String,
    pub elided: bool,
    pub accessibility_text: String,
}

/// Elide `label` to at most `max_chars` scalar values, using a single
/// ellipsis scalar `…` that itself counts toward the budget. A budget of
/// zero yields an empty visible string; a budget too small for the ellipsis
/// truncates without it rather than exceeding the budget. Labels already
/// fitting are returned unchanged with `elided: false`.
pub fn elide_label(label: &str, max_chars: usize) -> LabelElision {
    let total = label.chars().count();
    let full = label.to_owned();
    let accessibility_text = format!("full name: {full}");
    if total <= max_chars {
        return LabelElision {
            visible: full.clone(),
            full,
            elided: false,
            accessibility_text,
        };
    }
    if max_chars == 0 {
        return LabelElision {
            visible: String::new(),
            full,
            elided: true,
            accessibility_text,
        };
    }
    // Reserve one scalar for the ellipsis when it fits.
    let body_budget = max_chars - 1;
    let mut byte_end = 0usize;
    if body_budget == 0 {
        byte_end = 0;
    } else {
        let mut found = false;
        for (cut, (byte, _)) in label.char_indices().enumerate() {
            if cut == body_budget {
                byte_end = byte;
                found = true;
                break;
            }
        }
        if !found {
            byte_end = label.len();
        }
    }
    // Never sever a base character from following combining marks: if the
    // first excluded scalar is a combining mark, back the cut off entirely
    // before the partial cluster.
    let rest: &str = &label[byte_end..];
    if rest.chars().next().is_some_and(is_combining_mark) {
        if let Some((last_byte, _)) = label[..byte_end].char_indices().next_back() {
            byte_end = last_byte;
        } else {
            byte_end = 0;
        }
    }
    let mut visible = label[..byte_end].to_owned();
    visible.push('…');
    LabelElision {
        visible,
        full,
        elided: true,
        accessibility_text,
    }
}
