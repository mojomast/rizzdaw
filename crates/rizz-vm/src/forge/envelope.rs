//! Host-neutral envelope direct-manipulation contract.
//!
//! Layout values are normalized analysis geometry; hosts own pixels, input
//! routing and drawing. Drag transactions mutate canonical scalar controls in
//! physical units while retaining exact pre-gesture wire representation for
//! no-op commit and cancellation.

use super::analysis::EnvelopeShape;
use super::control::{
    ControlSection, Gesture, LogicalRect, ROTARY_CONTROL_COMPACT_SIZE,
    ROTARY_CONTROL_EXPANDED_SIZE, Role, ScalarControl, ScalarGestureEnd,
};
use super::direct::{
    DirectScalar as DragParam, restore_representation as restore_scalar_representation, write_wires,
};
use super::modulation::{modulation_depth_accessibility_text, modulation_depth_display_text};
use super::{Draft, Target};
use rizz_dsp::forge::{env::Retrigger, params::Taper};
use serde::Serialize;

/// One draggable junction in the canonical envelope preview.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum EnvelopeHandle {
    /// End of the attack segment; horizontal motion edits attack time.
    AttackEnd,
    /// End of the decay segment; horizontal motion edits decay time and
    /// vertical motion edits sustain level.
    DecayEnd,
    /// Start of the release segment; horizontal motion edits release time.
    ReleaseStart,
}

/// Canonical scalar keys controlled by one envelope handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EnvelopeHandleKeys {
    pub time: &'static str,
    pub level: Option<&'static str>,
}

impl EnvelopeHandle {
    /// Resolve the canonical keys for envelope `n` (`1..=3`). Keeping this
    /// table shared prevents every host from duplicating fixed key strings.
    pub fn keys(self, n: usize) -> Option<EnvelopeHandleKeys> {
        fn key(n: usize, suffix: &str) -> Option<&'static str> {
            match (n, suffix) {
                (1, "attack") => Some("env1.attack"),
                (1, "decay") => Some("env1.decay"),
                (1, "sustain") => Some("env1.sustain"),
                (1, "release") => Some("env1.release"),
                (2, "attack") => Some("env2.attack"),
                (2, "decay") => Some("env2.decay"),
                (2, "sustain") => Some("env2.sustain"),
                (2, "release") => Some("env2.release"),
                (3, "attack") => Some("env3.attack"),
                (3, "decay") => Some("env3.decay"),
                (3, "sustain") => Some("env3.sustain"),
                (3, "release") => Some("env3.release"),
                _ => None,
            }
        }
        let suffix = match self {
            Self::AttackEnd => "attack",
            Self::DecayEnd => "decay",
            Self::ReleaseStart => "release",
        };
        Some(EnvelopeHandleKeys {
            time: key(n, suffix)?,
            level: (self == Self::DecayEnd)
                .then(|| key(n, "sustain"))
                .flatten(),
        })
    }

    pub fn accessibility_caption(self) -> &'static str {
        match self {
            Self::AttackEnd => "attack time",
            Self::DecayEnd => "decay time and sustain level",
            Self::ReleaseStart => "release time",
        }
    }
}

/// Normalized position of one handle in the canonical preview.
///
/// `x` is `0..1` across attack + decay + the fixed preview hold + release.
/// `level` is amplitude `0..1`, where `1` is the top of the envelope; hosts
/// invert it when mapping to top-down screen coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct EnvelopeHandleLayout {
    pub handle: EnvelopeHandle,
    pub x: f32,
    pub level: f32,
}

/// Compute the three draggable junction positions for an envelope preview.
pub fn handle_layout(shape: &EnvelopeShape) -> [EnvelopeHandleLayout; 3] {
    let total = shape.preview_total_seconds();
    let x = |seconds: f32| (seconds / total).clamp(0., 1.);
    let sustain = shape.sustain.clamp(0., 1.);
    [
        EnvelopeHandleLayout {
            handle: EnvelopeHandle::AttackEnd,
            x: x(shape.attack_s),
            level: 1.,
        },
        EnvelopeHandleLayout {
            handle: EnvelopeHandle::DecayEnd,
            x: x(shape.attack_s + shape.decay_s),
            level: sustain,
        },
        EnvelopeHandleLayout {
            handle: EnvelopeHandle::ReleaseStart,
            x: x(shape.attack_s + shape.decay_s + EnvelopeShape::PREVIEW_HOLD_S),
            level: sustain,
        },
    ]
}

/// Narrowest logical width supported by the cohesive ADSR section.
pub const ENVELOPE_ADSR_MINIMUM_WIDTH: f32 = 280.;
/// Width below which the section uses compact controls and preview height.
pub const ENVELOPE_ADSR_COMPACT_WIDTH: f32 = 560.;
/// Canonical point count for the reusable envelope preview. Hosts may cache
/// the samples but must not replace them with a linear approximation.
pub const ENVELOPE_ADSR_PREVIEW_POINTS: usize = 192;
pub const ENVELOPE_ADSR_TITLE_HEIGHT: f32 = 18.;
pub const ENVELOPE_ADSR_STATUS_HEIGHT: f32 = 18.;
pub const ENVELOPE_ADSR_COMPACT_PREVIEW_HEIGHT: f32 = 96.;
pub const ENVELOPE_ADSR_EXPANDED_PREVIEW_HEIGHT: f32 = 128.;
pub const ENVELOPE_ADSR_RETRIGGER_HEIGHT: f32 = 28.;
pub const ENVELOPE_ADSR_SPACING: f32 = 6.;
/// Additional horizontal clearance for the three bend captions. It is wider
/// than the rotary body spacing so compact captions retain a visible gap.
pub const ENVELOPE_ADSR_CURVE_SPACING: f32 = 16.;

fn envelope_section(n: usize) -> Option<ControlSection> {
    match n {
        1 => Some(ControlSection::Envelope1),
        2 => Some(ControlSection::Envelope2),
        3 => Some(ControlSection::Envelope3),
        _ => None,
    }
}

fn envelope_control_size(compact: bool) -> super::embedding::LogicalSize {
    if compact {
        ROTARY_CONTROL_COMPACT_SIZE
    } else {
        ROTARY_CONTROL_EXPANDED_SIZE
    }
}

fn envelope_preview_height(compact: bool) -> f32 {
    if compact {
        ENVELOPE_ADSR_COMPACT_PREVIEW_HEIGHT
    } else {
        ENVELOPE_ADSR_EXPANDED_PREVIEW_HEIGHT
    }
}

/// Minimum logical height required by the cohesive ADSR section for the given
/// sizing mode. Hosts may allocate more height; the shared contract keeps the
/// additional space outside its deterministic rows.
pub fn envelope_adsr_required_height(compact: bool) -> f32 {
    let control = envelope_control_size(compact).height;
    ENVELOPE_ADSR_TITLE_HEIGHT
        + ENVELOPE_ADSR_SPACING
        + envelope_preview_height(compact)
        + ENVELOPE_ADSR_SPACING
        + ENVELOPE_ADSR_STATUS_HEIGHT
        + ENVELOPE_ADSR_SPACING
        + control
        + ENVELOPE_ADSR_SPACING * 2.
        + control
        + ENVELOPE_ADSR_SPACING * 2.
        + ENVELOPE_ADSR_RETRIGGER_HEIGHT
}

/// Deterministic logical geometry for one cohesive ADSR section. Coordinates
/// are y-down logical points relative to the section origin before host scale.
/// Controls are left-aligned in canonical keyboard order; hosts own centering,
/// scrolling, rasterization and platform focus chrome.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct EnvelopeAdsrFrame {
    pub width: f32,
    pub height: f32,
    pub required_height: f32,
    pub compact: bool,
    pub title_bounds: LogicalRect,
    pub preview_bounds: LogicalRect,
    pub status_bounds: LogicalRect,
    pub adsr_control_bounds: [LogicalRect; 4],
    pub curve_control_bounds: [LogicalRect; 3],
    pub retrigger_bounds: LogicalRect,
    pub reset_bounds: LogicalRect,
}

/// Validate deterministic compact/expanded ADSR section geometry. The width
/// compact threshold is `560`; compact surfaces are `280` logical points or
/// wider. Heights below the canonical required height are rejected rather than
/// shrinking hit targets.
pub fn envelope_adsr_frame(width: f32, height: f32) -> Result<EnvelopeAdsrFrame, String> {
    if !width.is_finite() || !height.is_finite() {
        return Err("Forge envelope ADSR geometry must be finite".into());
    }
    if width < ENVELOPE_ADSR_MINIMUM_WIDTH {
        return Err(format!(
            "Forge envelope ADSR width must be at least {ENVELOPE_ADSR_MINIMUM_WIDTH} logical points"
        ));
    }
    let compact = width < ENVELOPE_ADSR_COMPACT_WIDTH;
    let required_height = envelope_adsr_required_height(compact);
    if height < required_height {
        return Err(format!(
            "Forge envelope ADSR height must be at least {required_height} logical points"
        ));
    }
    let size = envelope_control_size(compact);
    let spacing = ENVELOPE_ADSR_SPACING;
    let control_spacing = super::control::ROTARY_CONTROL_FLOW_SPACING;
    let title_bounds = LogicalRect::new(0., 0., width, ENVELOPE_ADSR_TITLE_HEIGHT);
    let preview_y = title_bounds.bottom() + spacing;
    let preview_bounds = LogicalRect::new(0., preview_y, width, envelope_preview_height(compact));
    let status_y = preview_bounds.bottom() + spacing;
    let status_bounds = LogicalRect::new(0., status_y, width, ENVELOPE_ADSR_STATUS_HEIGHT);
    let adsr_y = status_bounds.bottom() + spacing;
    let adsr_control_bounds = std::array::from_fn(|index| {
        LogicalRect::new(
            index as f32 * (size.width + control_spacing),
            adsr_y,
            size.width,
            size.height,
        )
    });
    let curve_y = adsr_y + size.height + spacing * 2.;
    let curve_control_bounds = std::array::from_fn(|index| {
        LogicalRect::new(
            index as f32 * (size.width + ENVELOPE_ADSR_CURVE_SPACING),
            curve_y,
            size.width,
            size.height,
        )
    });
    let retrigger_y = curve_y + size.height + spacing * 2.;
    let retrigger_bounds = LogicalRect::new(
        0.,
        retrigger_y,
        width.min(180.),
        ENVELOPE_ADSR_RETRIGGER_HEIGHT,
    );
    let reset_bounds = LogicalRect::new(
        retrigger_bounds.right() + spacing,
        retrigger_y,
        92.,
        ENVELOPE_ADSR_RETRIGGER_HEIGHT,
    );
    Ok(EnvelopeAdsrFrame {
        width,
        height,
        required_height,
        compact,
        title_bounds,
        preview_bounds,
        status_bounds,
        adsr_control_bounds,
        curve_control_bounds,
        retrigger_bounds,
        reset_bounds,
    })
}

/// Canonical continuous-taper identity exposed to hosts. Attack and bend
/// controls are linear; decay and release use the descriptor log taper.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum EnvelopeAdsrTaper {
    Linear,
    Log,
}

/// Editable continuous scalar in the cohesive ADSR section. `keyboard_step`
/// is normalized coarse movement and `keyboard_fine_step` is exactly one
/// tenth of it. Exact entry is canonical physical-unit input through the
/// existing scalar transaction; hosts must not invent a second parser.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EnvelopeAdsrScalarView {
    pub key: String,
    pub caption: String,
    pub value_text: String,
    pub physical_value: f64,
    pub unit: String,
    pub normalized: f64,
    pub taper: EnvelopeAdsrTaper,
    pub keyboard_step: f64,
    pub keyboard_fine_step: f64,
    pub role: Role,
    pub accessibility_label: String,
    pub accessibility_value: String,
    pub accessibility_help: String,
    pub bounds: LogicalRect,
    pub focus_order: usize,
}

/// Canonical retrigger choice lane. The choices are the patch/DSP values;
/// hosts must not translate them into host parameter IDs or invent aliases.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EnvelopeAdsrChoiceView {
    pub key: String,
    pub caption: String,
    pub value: String,
    pub choices: Vec<String>,
    pub role: Role,
    pub keyboard_step: f64,
    pub accessibility_label: String,
    pub accessibility_value: String,
    pub accessibility_help: String,
    pub bounds: LogicalRect,
    pub focus_order: usize,
}

/// Canonical DSP preview and direct-manipulation landmarks. `samples` are
/// max-preserving reductions of the actual Forge envelope processor over a
/// gate-on/hold/gate-off cycle; `handles` use normalized x/amplitude geometry.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EnvelopeAdsrPreviewView {
    pub bounds: LogicalRect,
    pub samples: Vec<f32>,
    pub handles: [EnvelopeHandleLayout; 3],
    pub total_seconds: f32,
    pub sustain_level: f32,
    pub sustain_start_x: f32,
    pub sustain_end_x: f32,
    pub gate_off_x: f32,
    pub retrigger_mode: String,
    pub accessibility_label: String,
    pub accessibility_help: String,
}

/// One selectable envelope instance in the shared ENV1/ENV2/ENV3 target
/// selector. Selection is editor-local navigation, never patch mutation; the
/// canonical `key` is the modulation-source identity used by matrix routes.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EnvelopeTargetView {
    pub number: usize,
    pub key: String,
    pub title: String,
    pub selected: bool,
    pub assigned_target_count: usize,
    pub changed_control_count: usize,
    pub accessibility_label: String,
    pub accessibility_help: String,
}

/// Complete independent envelope target selector state. Hosts own tab focus
/// and rendering; changing `selected` only chooses which envelope instance is
/// inspected and never rewrites modulation routes or envelope values.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EnvelopeTargetSelectionView {
    pub selected: usize,
    pub targets: Vec<EnvelopeTargetView>,
}

/// Build the independent ENV1/ENV2/ENV3 selector state for one editor. The
/// selected envelope is explicit navigation state supplied by the host, so
/// auxiliary envelopes retain their own values and target assignments when the
/// selection changes.
pub fn envelope_target_selection_view(
    draft: &Draft,
    selected: usize,
) -> Result<EnvelopeTargetSelectionView, String> {
    if !(1..=3).contains(&selected) {
        return Err("Forge envelope selection must be 1, 2 or 3".into());
    }
    let mut targets = Vec::with_capacity(3);
    for number in 1..=3 {
        let key = format!("env{number}");
        let assigned_target_count = draft.routes_from(&key).len() + draft.routes_via(&key).len();
        let changed_control_count = envelope_reset_needed(draft, number)?;
        targets.push(EnvelopeTargetView {
            number,
            key: key.clone(),
            title: format!("Env {number}"),
            selected: number == selected,
            assigned_target_count,
            changed_control_count,
            accessibility_label: format!("Select Envelope {number}"),
            accessibility_help: format!(
                "Inspect and edit Envelope {number}. This selection does not mutate the patch; {key} has {assigned_target_count} assigned modulation target{}.",
                if assigned_target_count == 1 { "" } else { "s" }
            ),
        });
    }
    Ok(EnvelopeTargetSelectionView { selected, targets })
}

/// How one matrix assignment uses the displayed envelope.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum EnvelopeRouteRole {
    /// The envelope is the primary modulation source.
    Source,
    /// The envelope scales another primary source through the route `via` lane.
    Via,
}

/// Canonical machine-readable visualization row for one target assigned to
/// the displayed envelope. Rows are patch topology only: selecting or editing
/// a target remains matrix-owned, while this section makes the assignments
/// visible beside the envelope being inspected.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EnvelopeAssignedRouteView {
    pub slot: u64,
    pub role: EnvelopeRouteRole,
    pub source: String,
    pub via: Option<String>,
    pub destination: String,
    pub depth: f64,
    pub depth_overridden: bool,
    pub summary: String,
    pub compact_summary: String,
    pub accessibility_label: String,
}

/// Canonical reset lane for the eight controls owned by the displayed
/// envelope. Reset is enabled only when at least one of those controls differs
/// semantically from its descriptor default; matrix routes and the other two
/// envelopes are deliberately outside its scope.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EnvelopeResetView {
    pub enabled: bool,
    pub changed_control_count: usize,
    pub label: String,
    pub accessibility_label: String,
    pub accessibility_help: String,
    pub bounds: LogicalRect,
    pub focus_order: usize,
}

/// Complete host-neutral cohesive ADSR section. Focus order is attack `1`,
/// decay `2`, sustain `3`, release `4`, attack/decay/release bend `5..=7`,
/// retrigger `8`, reset `9`. Preview handles are direct-manipulation affordances, not
/// separate keyboard stops, because every handle mutation is duplicated by a
/// precise editable scalar lane.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EnvelopeAdsrSectionView {
    pub number: usize,
    pub title: String,
    pub frame: EnvelopeAdsrFrame,
    pub status_text: String,
    pub sustain_text: String,
    pub retrigger_text: String,
    pub accessibility_status: String,
    pub preview: EnvelopeAdsrPreviewView,
    pub adsr_controls: Vec<EnvelopeAdsrScalarView>,
    pub curve_controls: Vec<EnvelopeAdsrScalarView>,
    pub retrigger: EnvelopeAdsrChoiceView,
    pub reset: EnvelopeResetView,
    pub routes_text: String,
    pub assigned_routes: Vec<EnvelopeAssignedRouteView>,
}

fn envelope_scalar_view(
    control: &ScalarControl,
    caption: &str,
    section_title: &str,
    bounds: LogicalRect,
    focus_order: usize,
) -> Result<EnvelopeAdsrScalarView, String> {
    let taper = match control.descriptor().taper {
        Taper::Linear => EnvelopeAdsrTaper::Linear,
        Taper::Log => EnvelopeAdsrTaper::Log,
        _ => {
            return Err(format!(
                "Forge envelope ADSR control {} is not continuous",
                control.key()
            ));
        }
    };
    let keyboard_step = control.normalized_step();
    Ok(EnvelopeAdsrScalarView {
        key: control.key().to_owned(),
        caption: caption.to_owned(),
        value_text: control.readout(),
        physical_value: control.plain().unwrap_or_default(),
        unit: control.descriptor().unit.to_owned(),
        normalized: control.normalized(),
        taper,
        keyboard_step,
        keyboard_fine_step: keyboard_step * super::control::FINE_STEP_RATIO,
        role: control.role(),
        accessibility_label: format!("{caption} {section_title}"),
        accessibility_value: control.readout(),
        accessibility_help: control.accessibility_help().to_owned(),
        bounds,
        focus_order,
    })
}

fn retrigger_mode_name(mode: Retrigger) -> &'static str {
    match mode {
        Retrigger::Restart => "restart",
        Retrigger::Legato => "legato",
        Retrigger::ResetToZero => "reset-to-zero",
    }
}

fn retrigger_behavior(mode: Retrigger) -> &'static str {
    match mode {
        Retrigger::Restart => "new gates attack again from the current level without a click",
        Retrigger::Legato => "new gates continue attack progress from the current level",
        Retrigger::ResetToZero => "new gates snap to zero before attacking",
    }
}

fn envelope_reset_needed(draft: &Draft, n: usize) -> Result<usize, String> {
    let section = envelope_section(n).ok_or("Forge envelope number must be 1, 2 or 3")?;
    let mut changed = 0;
    for descriptor in section.controls() {
        let control = ScalarControl::bind(draft, descriptor.key)
            .ok_or_else(|| format!("Missing Forge envelope control {}", descriptor.key))?;
        let reset = control.change(Gesture::Reset)?;
        if control.value() != &reset {
            changed += 1;
        }
    }
    Ok(changed)
}

/// Reset exactly the eight canonical controls owned by envelope `n` (`1..=3`)
/// to their descriptor defaults as one local semantic edit. Matrix routes
/// using the envelope, matrix depth overrides, the other two envelopes and all
/// unrelated patch state are preserved. Hosts still own undo and publication;
/// the returned boolean is whether any scalar changed.
pub fn reset_envelope(draft: &mut Draft, n: usize) -> Result<bool, String> {
    let section = envelope_section(n).ok_or("Forge envelope number must be 1, 2 or 3")?;
    let mut writes = Vec::with_capacity(8);
    for descriptor in section.controls() {
        let control = ScalarControl::bind(draft, descriptor.key)
            .ok_or_else(|| format!("Missing Forge envelope control {}", descriptor.key))?;
        writes.push((
            descriptor.key,
            control.change(Gesture::Reset)?,
            super::initial(descriptor),
        ));
    }
    let changed = writes
        .iter()
        .any(|(key, value, _)| draft.value(key).as_ref() != Some(value));
    if !changed {
        return Ok(false);
    }
    let original_set = draft.original()["set"].as_object();
    let mut next = draft.patch().clone();
    for (key, reset_value, default_value) in writes {
        let original_entry = original_set.and_then(|set| set.get(key)).cloned();
        let original_value = original_entry
            .clone()
            .unwrap_or_else(|| default_value.clone());
        let target = if original_value == reset_value {
            original_entry
        } else {
            Some(reset_value)
        };
        match target {
            Some(value) => next["set"][key] = value,
            None => {
                if let Some(set) = next["set"].as_object_mut() {
                    set.remove(key);
                }
            }
        }
    }
    super::modulation::check(&next)?;
    draft.current = next;
    draft.bumped();
    Ok(true)
}

fn envelope_assigned_route(
    route: super::modulation::RouteFeedback<'_>,
    role: EnvelopeRouteRole,
    envelope: &str,
) -> EnvelopeAssignedRouteView {
    let compact_depth = {
        let depth = if route.depth == 0. { 0. } else { route.depth };
        format!("{depth:+.2}")
    };
    let depth_text =
        modulation_depth_display_text(route.base_depth, route.depth, route.depth_overridden);
    let (summary, compact_summary, action) = match role {
        EnvelopeRouteRole::Source => (
            format!(
                "{} → {} depth {depth_text}",
                route.source, route.destination
            ),
            format!("{} {compact_depth}", route.destination),
            "modulates",
        ),
        EnvelopeRouteRole::Via => (
            format!(
                "{} scales {} → {} depth {depth_text}",
                envelope, route.source, route.destination
            ),
            format!("via {} {compact_depth}", route.destination),
            "scales",
        ),
    };
    EnvelopeAssignedRouteView {
        slot: route.slot,
        role,
        source: route.source.to_owned(),
        via: route.via.map(str::to_owned),
        destination: route.destination.to_owned(),
        depth: route.depth,
        depth_overridden: route.depth_overridden,
        summary: summary.clone(),
        compact_summary,
        accessibility_label: format!(
            "Matrix slot {}: envelope {} {} target {} with {}",
            route.slot,
            envelope,
            action,
            route.destination,
            modulation_depth_accessibility_text(
                route.base_depth,
                route.depth,
                route.depth_overridden,
            ),
        ),
    }
}

fn envelope_assigned_routes(draft: &Draft, n: usize) -> Vec<EnvelopeAssignedRouteView> {
    let envelope = format!("env{n}");
    let mut rows: Vec<_> = draft
        .routes_from(&envelope)
        .into_iter()
        .map(|route| envelope_assigned_route(route, EnvelopeRouteRole::Source, &envelope))
        .chain(
            draft
                .routes_via(&envelope)
                .into_iter()
                .map(|route| envelope_assigned_route(route, EnvelopeRouteRole::Via, &envelope)),
        )
        .collect();
    rows.sort_by_key(|row| row.slot);
    rows
}

/// Construct the cohesive host-neutral ADSR section for envelope `n`
/// (`1..=3`). The view is pure UI/control-thread state: it contains no host
/// parameter IDs, pixels, platform handles or audio-render state.
pub fn envelope_adsr_view(
    draft: &Draft,
    n: usize,
    width: f32,
    height: f32,
) -> Result<EnvelopeAdsrSectionView, String> {
    let section = envelope_section(n).ok_or("Forge envelope ADSR number must be 1, 2 or 3")?;
    let frame = envelope_adsr_frame(width, height)?;
    let descriptors: Vec<_> = section.controls().collect();
    if descriptors.len() != 8 {
        return Err(format!(
            "Forge envelope ADSR section expects 8 canonical controls, got {}",
            descriptors.len()
        ));
    }
    let mut controls = Vec::with_capacity(8);
    for descriptor in descriptors {
        let control = ScalarControl::bind(draft, descriptor.key)
            .ok_or_else(|| format!("Missing Forge envelope control {}", descriptor.key))?;
        controls.push(control);
    }

    let captions = [
        "Attack",
        "Decay",
        "Sustain",
        "Release",
        "Attack bend",
        "Decay bend",
        "Release bend",
    ];
    let mut adsr_controls = Vec::with_capacity(4);
    for index in 0..4 {
        adsr_controls.push(envelope_scalar_view(
            &controls[index],
            captions[index],
            section.accessibility_caption(),
            frame.adsr_control_bounds[index],
            index + 1,
        )?);
    }
    let mut curve_controls = Vec::with_capacity(3);
    for (index, bounds) in frame.curve_control_bounds.iter().enumerate() {
        let control_index = index + 4;
        curve_controls.push(envelope_scalar_view(
            &controls[control_index],
            captions[control_index],
            section.accessibility_caption(),
            *bounds,
            control_index + 1,
        )?);
    }

    let retrigger_control = &controls[7];
    let choices = match retrigger_control.descriptor().taper {
        Taper::Choice(items) => items.iter().map(|item| (*item).to_owned()).collect(),
        _ => return Err("Forge envelope retrigger control is not a choice".into()),
    };
    let retrigger = EnvelopeAdsrChoiceView {
        key: retrigger_control.key().to_owned(),
        caption: "Retrigger".into(),
        value: retrigger_control.readout(),
        choices,
        role: retrigger_control.role(),
        keyboard_step: retrigger_control.normalized_step(),
        accessibility_label: format!("Retrigger {}", section.accessibility_caption()),
        accessibility_value: retrigger_control.readout(),
        accessibility_help: retrigger_control.accessibility_help().to_owned(),
        bounds: frame.retrigger_bounds,
        focus_order: 8,
    };

    let shape = EnvelopeShape::read(draft, n);
    let handles = handle_layout(&shape);
    let total = shape.preview_total_seconds().max(f32::EPSILON);
    let attack_end = shape.attack_s / total;
    let decay_end = (shape.attack_s + shape.decay_s) / total;
    let gate_off = (shape.attack_s + shape.decay_s + EnvelopeShape::PREVIEW_HOLD_S) / total;
    let sustain_percent = f64::from(shape.sustain.clamp(0., 1.)) * 100.;
    let mode = shape.retrigger;
    let mode_name = retrigger_mode_name(mode);
    let status_text = format!(
        "A {} · D {} · S {sustain_percent:.0}% · R {} · {mode_name}",
        adsr_controls[0].value_text, adsr_controls[1].value_text, adsr_controls[3].value_text,
    );
    let sustain_text = format!("Sustain {sustain_percent:.0}% · level held while gated");
    let retrigger_text = format!("Retrigger {mode_name} · {}", retrigger_behavior(mode));
    let title = format!("{} / ADSR", section.title().to_ascii_uppercase());
    let accessibility_status = format!(
        "Envelope {n}: attack {}, decay {}, sustain {sustain_percent:.0} percent, release {}. Retrigger {mode_name}: {}.",
        adsr_controls[0].value_text,
        adsr_controls[1].value_text,
        adsr_controls[3].value_text,
        retrigger_behavior(mode),
    );
    let preview = EnvelopeAdsrPreviewView {
        bounds: frame.preview_bounds,
        samples: shape.samples(ENVELOPE_ADSR_PREVIEW_POINTS),
        handles,
        total_seconds: total,
        sustain_level: shape.sustain.clamp(0., 1.),
        sustain_start_x: decay_end.clamp(0., 1.),
        sustain_end_x: gate_off.clamp(0., 1.),
        gate_off_x: gate_off.clamp(0., 1.),
        retrigger_mode: mode_name.to_owned(),
        accessibility_label: format!("Envelope {n} ADSR preview"),
        accessibility_help: format!(
            "Canonical envelope preview. Attack ends at {:.1} percent of the preview, sustain begins at {:.1} percent and gate off occurs at {:.1} percent. Drag handles for direct manipulation; use the scalar lanes for keyboard precision.",
            attack_end.clamp(0., 1.) * 100.,
            decay_end.clamp(0., 1.) * 100.,
            gate_off.clamp(0., 1.) * 100.,
        ),
    };

    let changed_control_count = envelope_reset_needed(draft, n)?;
    let reset = EnvelopeResetView {
        enabled: changed_control_count != 0,
        changed_control_count,
        label: "Reset".into(),
        accessibility_label: format!("Reset Envelope {n}"),
        accessibility_help: format!(
            "Reset only Envelope {n} attack, decay, sustain, release, bend and retrigger controls to descriptor defaults. Matrix target assignments and the other envelopes are preserved."
        ),
        bounds: frame.reset_bounds,
        focus_order: 9,
    };
    let assigned_routes = envelope_assigned_routes(draft, n);
    let routes_text = if assigned_routes.is_empty() {
        format!("env{n} has no assigned modulation targets")
    } else {
        format!(
            "env{n} assigned to {} target{}",
            assigned_routes.len(),
            if assigned_routes.len() == 1 { "" } else { "s" }
        )
    };
    Ok(EnvelopeAdsrSectionView {
        number: n,
        title,
        frame,
        status_text,
        sustain_text,
        retrigger_text,
        accessibility_status,
        preview,
        adsr_controls,
        curve_controls,
        retrigger,
        reset,
        routes_text,
        assigned_routes,
    })
}

/// Stable ENV1 entry point over the generic cohesive ADSR section contract.
pub fn env1_adsr_view(
    draft: &Draft,
    width: f32,
    height: f32,
) -> Result<EnvelopeAdsrSectionView, String> {
    envelope_adsr_view(draft, 1, width, height)
}

/// One direct-manipulation gesture for an envelope handle.
///
/// `change` receives cumulative deltas measured from pointer-down: seconds
/// for horizontal motion and normalized amplitude for vertical motion. The
/// decay/sustain handle may mutate two scalars; both are validated and then
/// written in one draft revision. Values saturate at descriptor range ends,
/// which is the expected direct-manipulation behavior. Exact zero deltas use
/// the captured baseline wire value directly, so log-taper round-trips cannot
/// make an exact reversal look changed.
#[derive(Clone, Debug)]
pub struct EnvelopeDrag {
    target: Target,
    time: DragParam,
    level: Option<DragParam>,
}

impl EnvelopeDrag {
    pub fn begin(draft: &Draft, handle: EnvelopeHandle, n: usize) -> Option<Self> {
        let keys = handle.keys(n)?;
        let time = DragParam::bind(draft, keys.time)?;
        let level = match keys.level {
            Some(key) => Some(DragParam::bind(draft, key)?),
            None => None,
        };
        Some(Self {
            target: draft.target(),
            time,
            level,
        })
    }

    fn validate_draft(&self, draft: &Draft) -> Result<(), String> {
        if draft.target() != self.target {
            return Err("Stale Forge envelope drag target".into());
        }
        self.time
            .validate(draft, "Stale Forge envelope drag control")?;
        if let Some(level) = &self.level {
            level.validate(draft, "Stale Forge envelope drag control")?;
        }
        Ok(())
    }

    fn restore_representation(&self, draft: &mut Draft) -> Result<bool, String> {
        let mut params = vec![&self.time];
        if let Some(level) = &self.level {
            params.push(level);
        }
        restore_scalar_representation(draft, &params)
    }

    fn finish_noop(&self, draft: &mut Draft) -> Result<(), String> {
        self.restore_representation(draft)?;
        Ok(())
    }

    /// Apply cumulative physical deltas from the beginning of the drag.
    /// Returns whether either canonical wire value changed.
    pub fn change(
        &mut self,
        draft: &mut Draft,
        time_delta_s: f64,
        level_delta: f64,
    ) -> Result<bool, String> {
        self.validate_draft(draft)?;
        let time_next = self.time.next_physical_wire(time_delta_s)?;
        let level_next = self
            .level
            .as_ref()
            .map(|level| level.next_physical_wire(level_delta))
            .transpose()?;

        let time_changed = time_next != *self.time.control.value();
        let level_changed = self
            .level
            .as_ref()
            .zip(level_next.as_ref())
            .is_some_and(|(level, next)| next != level.control.value());
        if !time_changed && !level_changed {
            return Ok(false);
        }

        let mut wires = Vec::new();
        if time_changed {
            wires.push((&self.time, time_next));
        }
        if level_changed && let (Some(level), Some(value)) = (&self.level, level_next) {
            wires.push((level, value));
        }
        write_wires(draft, &wires)?;

        self.time.refresh(draft)?;
        if let Some(level) = &mut self.level {
            level.refresh(draft)?;
        }
        Ok(true)
    }

    /// End the drag normally. Exact reversal restores the baseline
    /// representation, including originally implicit values.
    pub fn commit(self, draft: &mut Draft) -> Result<ScalarGestureEnd, String> {
        self.validate_draft(draft)?;
        let changed = self.time.control.value() != &self.time.baseline
            || self
                .level
                .as_ref()
                .is_some_and(|level| level.control.value() != &level.baseline);
        if !changed {
            self.finish_noop(draft)?;
        }
        Ok(ScalarGestureEnd::Commit { changed })
    }

    /// End the drag as a cancellation, restoring the exact envelope scalar
    /// representation captured at `begin` without replacing unrelated draft edits.
    pub fn cancel(self, draft: &mut Draft) -> Result<ScalarGestureEnd, String> {
        self.validate_draft(draft)?;
        let restored = self.restore_representation(draft)?;
        Ok(ScalarGestureEnd::Cancel { restored })
    }
}
