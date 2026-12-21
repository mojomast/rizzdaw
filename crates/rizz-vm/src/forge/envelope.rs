//! Host-neutral envelope direct-manipulation contract.
//!
//! Layout values are normalized analysis geometry; hosts own pixels, input
//! routing and drawing. Drag transactions mutate canonical scalar controls in
//! physical units while retaining exact pre-gesture wire representation for
//! no-op commit and cancellation.

use super::analysis::EnvelopeShape;
use super::control::{
    ControlSection, Gesture, LineGeometry, LogicalPoint, LogicalRect, ROTARY_CONTROL_COMPACT_SIZE,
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
/// Logical height of the elapsed-time ruler reserved inside the envelope preview.
pub const ENVELOPE_TIME_RULER_HEIGHT: f32 = 22.;
/// Vertical separation between the envelope plot and its time ruler.
pub const ENVELOPE_TIME_RULER_SPACING: f32 = 4.;
const ENVELOPE_TIME_LABEL_WIDTH: f32 = 48.;
const ENVELOPE_TIME_LABEL_HEIGHT: f32 = 9.;
const ENVELOPE_TIME_LABEL_GAP: f32 = 2.;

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

/// Envelope-preview elapsed-time landmark shown by the shared time ruler.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum EnvelopeTimeBoundary {
    NoteOn,
    AttackEnd,
    DecayEnd,
    GateOff,
    ReleaseEnd,
}

impl EnvelopeTimeBoundary {
    fn caption(self) -> &'static str {
        match self {
            Self::NoteOn => "note on",
            Self::AttackEnd => "attack end",
            Self::DecayEnd => "decay end",
            Self::GateOff => "gate off",
            Self::ReleaseEnd => "release end",
        }
    }
}

fn trim_decimal(mut text: String) -> String {
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text
}

fn format_envelope_milliseconds(milliseconds: f32) -> String {
    let integer = milliseconds.round();
    let body = if milliseconds.abs() >= 1000. || (milliseconds - integer).abs() < 0.005 {
        format!("{}", integer as i64)
    } else if milliseconds.abs() >= 100. {
        trim_decimal(format!("{milliseconds:.1}"))
    } else {
        trim_decimal(format!("{milliseconds:.2}"))
    };
    format!("{body} ms")
}

/// One plotted time-ruler landmark. `x` is normalized preview time; the tick
/// rectangle is the exact plotted position. Labels are collision-resolved
/// callouts in reading order, so dense millisecond-scale attacks remain visible
/// even when the release tail makes their plotted x positions overlap.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EnvelopeTimeRulerTickView {
    pub boundary: EnvelopeTimeBoundary,
    pub x: f32,
    pub time_seconds: f32,
    pub time_milliseconds: f32,
    pub label: String,
    pub accessibility_label: String,
    pub tick_bounds: LogicalRect,
    pub label_bounds: LogicalRect,
    pub leader: Option<LineGeometry>,
}

/// Host-neutral elapsed-time ruler for the canonical gate-on/hold/gate-off
/// preview. The ruler is not a second time model: every tick uses the same
/// normalized preview x coordinate as the envelope handles. Labels preserve
/// order and stay inside the ruler; leaders connect displaced labels back to
/// their exact plotted ticks.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EnvelopeTimeRulerView {
    pub bounds: LogicalRect,
    pub total_seconds: f32,
    pub total_milliseconds: f32,
    pub duration_text: String,
    pub ticks: Vec<EnvelopeTimeRulerTickView>,
    pub accessibility_label: String,
    pub accessibility_help: String,
}

/// Build deterministic time-ruler geometry for one preview width. The five
/// landmarks are note-on, attack end, decay end, gate off and release end.
/// Label positions are logical points in the same section coordinate space as
/// `bounds`; hosts own fonts, pixels and rasterization.
pub fn envelope_time_ruler(
    shape: &EnvelopeShape,
    bounds: LogicalRect,
    envelope_number: usize,
) -> EnvelopeTimeRulerView {
    let total = shape.preview_total_seconds().max(f32::EPSILON);
    let hold_end = shape.attack_s + shape.decay_s + EnvelopeShape::PREVIEW_HOLD_S;
    let landmarks = [
        (EnvelopeTimeBoundary::NoteOn, 0.),
        (EnvelopeTimeBoundary::AttackEnd, shape.attack_s.max(0.)),
        (
            EnvelopeTimeBoundary::DecayEnd,
            (shape.attack_s + shape.decay_s).max(0.),
        ),
        (EnvelopeTimeBoundary::GateOff, hold_end.max(0.)),
        (EnvelopeTimeBoundary::ReleaseEnd, total),
    ];
    let width = bounds.width.max(1.);
    let half_label = ENVELOPE_TIME_LABEL_WIDTH * 0.5;
    let min_center = bounds.x + half_label;
    let max_center = bounds.right() - half_label;
    let mut centers: Vec<f32> = landmarks
        .iter()
        .map(|(_, seconds)| {
            let x = (seconds / total).clamp(0., 1.);
            (bounds.x + x * width).clamp(min_center, max_center)
        })
        .collect();
    for index in 1..centers.len() {
        let minimum = centers[index - 1] + ENVELOPE_TIME_LABEL_WIDTH + ENVELOPE_TIME_LABEL_GAP;
        if centers[index] < minimum {
            centers[index] = minimum;
        }
    }
    if let Some(last) = centers.last_mut()
        && *last > max_center
    {
        *last = max_center;
        for index in (0..centers.len() - 1).rev() {
            let maximum = centers[index + 1] - ENVELOPE_TIME_LABEL_WIDTH - ENVELOPE_TIME_LABEL_GAP;
            if centers[index] > maximum {
                centers[index] = maximum;
            }
        }
    }
    if centers[0] < min_center {
        let shift = min_center - centers[0];
        for center in &mut centers {
            *center += shift;
        }
    }

    let ticks = landmarks
        .into_iter()
        .zip(centers)
        .map(|((boundary, seconds), label_center)| {
            let milliseconds = seconds * 1000.;
            let label = format_envelope_milliseconds(milliseconds);
            let x = (seconds / total).clamp(0., 1.);
            let tick_x = bounds.x + x * width;
            let tick_bounds = LogicalRect::new(tick_x - 0.5, bounds.y + 2., 1., 7.);
            let label_bounds = LogicalRect::new(
                label_center - half_label,
                bounds.y + 11.,
                ENVELOPE_TIME_LABEL_WIDTH,
                ENVELOPE_TIME_LABEL_HEIGHT,
            );
            let leader = ((label_center - tick_x).abs() > 2.).then(|| LineGeometry {
                start: LogicalPoint::new(label_center, label_bounds.y),
                end: LogicalPoint::new(tick_x, tick_bounds.bottom()),
                width: 0.75,
            });
            EnvelopeTimeRulerTickView {
                boundary,
                x,
                time_seconds: seconds,
                time_milliseconds: milliseconds,
                label: label.clone(),
                accessibility_label: format!("{} at {label}", boundary.caption()),
                tick_bounds,
                label_bounds,
                leader,
            }
        })
        .collect::<Vec<_>>();
    let total_milliseconds = total * 1000.;
    let duration_text = format!("0 ms–{}", format_envelope_milliseconds(total_milliseconds));
    let spoken_ticks = ticks
        .iter()
        .map(|tick| tick.accessibility_label.clone())
        .collect::<Vec<_>>()
        .join(", ");
    EnvelopeTimeRulerView {
        bounds,
        total_seconds: total,
        total_milliseconds,
        duration_text,
        ticks,
        accessibility_label: format!("Envelope {envelope_number} time ruler"),
        accessibility_help: format!(
            "Elapsed milliseconds across the canonical preview: {spoken_ticks}. Vertical ticks are plotted at exact linear preview positions; labels are ordered callouts when dense fast-attack landmarks overlap."
        ),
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
    /// Plot area inside `bounds` after reserving the shared time-ruler strip.
    /// Direct-manipulation x coordinates still span the full width; only the
    /// vertical drawing area is reduced.
    pub plot_bounds: LogicalRect,
    pub ruler: EnvelopeTimeRulerView,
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
    let plot_height =
        (frame.preview_bounds.height - ENVELOPE_TIME_RULER_HEIGHT - ENVELOPE_TIME_RULER_SPACING)
            .max(1.);
    let plot_bounds = LogicalRect::new(
        frame.preview_bounds.x,
        frame.preview_bounds.y,
        frame.preview_bounds.width,
        plot_height,
    );
    let ruler_bounds = LogicalRect::new(
        frame.preview_bounds.x,
        frame.preview_bounds.y + plot_height + ENVELOPE_TIME_RULER_SPACING,
        frame.preview_bounds.width,
        ENVELOPE_TIME_RULER_HEIGHT,
    );
    let preview = EnvelopeAdsrPreviewView {
        bounds: frame.preview_bounds,
        plot_bounds,
        ruler: envelope_time_ruler(&shape, ruler_bounds, n),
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

/// Axis constraint for an envelope handle gesture: horizontal (time) or
/// vertical (level) movement only.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvelopeDragAxis {
    Time,
    Level,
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

    /// Apply an axis-constrained cumulative delta measured from pointer-down:
    /// horizontal motion edits only the time scalar and vertical motion only
    /// the level scalar. The perpendicular axis is never written, so its wire
    /// stays bit-identical to whatever it was before the call. `fine` scales
    /// the delta by the canonical fine-adjustment ratio. Constraining to the
    /// level axis on a handle that has no level scalar is an explicit
    /// rejection rather than a silent no-op. Bounds behavior is unchanged:
    /// values saturate at descriptor range ends.
    pub fn change_axis(
        &mut self,
        draft: &mut Draft,
        axis: EnvelopeDragAxis,
        delta: f64,
        fine: bool,
    ) -> Result<bool, String> {
        if !delta.is_finite() {
            return Err("Forge envelope axis drag delta must be finite".into());
        }
        self.validate_draft(draft)?;
        let delta = if fine {
            delta * super::control::FINE_STEP_RATIO
        } else {
            delta
        };
        // The perpendicular axis must not be written at all: routing through
        // `change` with a zero delta would recompute that axis from the drag
        // baseline and snap it back, which is correct for a genuine 2D drag
        // returning to origin but wrong for an axis-locked gesture.
        match axis {
            EnvelopeDragAxis::Time => {
                let time_next = self.time.next_physical_wire(delta)?;
                if time_next == *self.time.control.value() {
                    return Ok(false);
                }
                write_wires(draft, &[(&self.time, time_next)])?;
                self.time.refresh(draft)?;
                Ok(true)
            }
            EnvelopeDragAxis::Level => {
                let Some(level) = self.level.as_mut() else {
                    return Err(
                        "Forge envelope handle has no level scalar; vertical-axis drags are unsupported for it"
                            .into(),
                    );
                };
                let level_next = level.next_physical_wire(delta)?;
                if level_next == *level.control.value() {
                    return Ok(false);
                }
                write_wires(draft, &[(level, level_next)])?;
                level.refresh(draft)?;
                Ok(true)
            }
        }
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

/// Exact envelope segment endpoints in physical units for visualization.
/// Times are canonical wire-roundtrip-honest seconds (never quantized),
/// cumulative from gate-on; the sustain ratio and per-segment implicit
/// disclosure are exact. The hold segment is display-only and explicitly
/// separated so hosts never mistake it for patch state.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EnvelopeEndpointView {
    pub envelope: usize,
    pub attack_s: f64,
    pub decay_s: f64,
    pub sustain: f64,
    pub release_s: f64,
    pub attack_end_s: f64,
    pub decay_end_s: f64,
    pub release_duration_s: f64,
    pub sustain_level: f64,
    pub attack_implicit: bool,
    pub decay_implicit: bool,
    pub sustain_implicit: bool,
    pub release_implicit: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read exact envelope endpoints from canonical descriptor state. Values are
/// physical f64s straight from the canonical wires — f32-corrected descriptor
/// endpoints included — so a dialed decay of 0.5 s is honestly
/// `0.5000000119209289` when the wire roundtrip lands there. No quantization,
/// no mutation.
pub fn envelope_endpoint_view(
    draft: &Draft,
    envelope: usize,
    bounds: super::control::LogicalRect,
) -> Result<EnvelopeEndpointView, String> {
    if !(1..=3).contains(&envelope) {
        return Err("Forge envelope endpoints require envelope index 1..=3".into());
    }
    let read = |part: &str| -> Result<(f64, bool), String> {
        let key = format!("env{envelope}.{part}");
        let control = super::control::ScalarControl::bind(draft, key.as_str())
            .ok_or_else(|| format!("Forge envelope endpoints missing {key}"))?;
        let physical = control
            .plain()
            .ok_or_else(|| format!("Forge envelope endpoints missing {key} conversion"))?;
        let implicit = draft.patch()["set"].get(key.as_str()).is_none()
            || draft.patch()["set"][key.as_str()].is_null();
        Ok((physical, implicit))
    };
    let (attack_s, attack_implicit) = read("attack")?;
    let (decay_s, decay_implicit) = read("decay")?;
    let (sustain, sustain_implicit) = read("sustain")?;
    let (release_s, release_implicit) = read("release")?;
    let attack_end_s = attack_s;
    let decay_end_s = attack_s + decay_s;
    let text = format!(
        "env{envelope} · attack ends {attack_end_s}s · decay ends {decay_end_s}s at sustain {sustain} · release {release_s}s"
    );
    let accessibility_text = format!(
        "Envelope {envelope} exact endpoints: attack peaks at {attack_end_s} seconds, decays for {decay_s} seconds reaching sustain level {sustain} at {decay_end_s} seconds, and releases to zero over {release_s} seconds after gate-off."
    );
    Ok(EnvelopeEndpointView {
        envelope,
        attack_s,
        decay_s,
        sustain,
        release_s,
        attack_end_s,
        decay_end_s,
        release_duration_s: release_s,
        sustain_level: sustain,
        attack_implicit,
        decay_implicit,
        sustain_implicit,
        release_implicit,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral curve presentation for one envelope segment. The canonical
/// curve wire is signed percent −100..=100 bending the segment around
/// linear: exactly 0 is linear, positive and negative bend in opposite
/// directions. Values are exact — never quantized — and the linear center
/// is disclosed.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EnvelopeCurveView {
    pub envelope: usize,
    pub segment: &'static str,
    /// Exact signed percent.
    pub curve: f64,
    pub linear: bool,
    pub implicit: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read-only segment curve presentation exact in signed percent.
pub fn envelope_curve_view(
    draft: &Draft,
    envelope: usize,
    segment: &'static str,
    bounds: super::control::LogicalRect,
) -> Result<EnvelopeCurveView, String> {
    if !(1..=3).contains(&envelope) {
        return Err("Forge envelope curve missing envelope".into());
    }
    if !matches!(segment, "attack" | "decay" | "release") {
        return Err("Forge envelope curve missing segment".into());
    }
    let key = format!("env{envelope}.{segment}_curve");
    let control = super::control::ScalarControl::bind(draft, &key)
        .ok_or("Forge envelope curve missing control")?;
    let curve = control
        .plain()
        .ok_or("Forge envelope curve missing conversion")?;
    let linear = curve == 0.;
    let implicit = draft.patch()["set"].get(&key).is_none() || draft.patch()["set"][&key].is_null();
    let shape = if linear {
        "linear".to_owned()
    } else if curve > 0. {
        format!("bent +{curve}%")
    } else {
        format!("bent {curve}%")
    };
    let text = format!("env{envelope} {segment} curve · {shape}");
    let accessibility_text = if linear {
        format!("Envelope {envelope} {segment} curve is exactly linear at zero percent.")
    } else {
        format!("Envelope {envelope} {segment} curve is bent {curve:+.1} percent away from linear.")
    };
    Ok(EnvelopeCurveView {
        envelope,
        segment,
        curve,
        linear,
        implicit,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral envelope retrigger-mode presentation. Canonical DSP gate
/// semantics (pinned in the engine conformance tests): `restart` begins the
/// attack from the level already reached, rising only the remaining distance
/// over the full attack time; `legato` ignores the new gate while the
/// envelope is still running, continuing the full attack slope; and
/// `reset-to-zero` snaps the level to exactly zero so the attack starts from
/// scratch. The three modes are distinguishable at any partial level, and
/// the presentation must not understate or invent the audible difference.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EnvelopeRetriggerTextView {
    pub envelope: usize,
    pub mode: String,
    /// One-line exact semantic description of the mode's gate interaction.
    pub semantic: String,
    pub text: String,
    pub accessibility_text: String,
    pub implicit: bool,
    pub bounds: super::control::LogicalRect,
}

/// Exact gate interaction per canonical mode. Shared between presentation
/// and vectors so the wording is single-sourced.
pub fn retrigger_mode_semantic(mode: &str) -> Option<&'static str> {
    match mode {
        "restart" => Some(
            "a new gate restarts the attack from the current level, rising only the remaining distance over the full attack time",
        ),
        "legato" => Some(
            "a new gate while the envelope is running changes nothing: the full attack slope continues uninterrupted",
        ),
        "reset-to-zero" => {
            Some("a new gate snaps the level to exactly zero and the attack starts from scratch")
        }
        _ => None,
    }
}

/// Read-only retrigger-mode presentation exact across all three modes.
pub fn envelope_retrigger_text_view(
    draft: &Draft,
    envelope: usize,
    bounds: super::control::LogicalRect,
) -> Result<EnvelopeRetriggerTextView, String> {
    if !(1..=3).contains(&envelope) {
        return Err("Forge retrigger text missing envelope".into());
    }
    let key = format!("env{envelope}.retrigger");
    let control = super::control::ScalarControl::bind(draft, &key)
        .ok_or("Forge retrigger text missing control")?;
    let mode = control
        .value()
        .as_str()
        .ok_or("Forge retrigger text missing value")?
        .to_owned();
    let semantic = retrigger_mode_semantic(&mode)
        .ok_or("Forge retrigger text missing semantics")?
        .to_owned();
    let implicit = draft.patch()["set"].get(&key).is_none() || draft.patch()["set"][&key].is_null();
    let text = format!("env{envelope} retrigger · {mode}");
    let accessibility_text = format!("Envelope {envelope} retrigger mode is {mode}: {semantic}.");
    Ok(EnvelopeRetriggerTextView {
        envelope,
        mode,
        semantic,
        text,
        accessibility_text,
        implicit,
        bounds,
    })
}

/// Host-neutral total envelope duration readout in milliseconds: exact sum
/// of attack, decay and release times, excluding the sustain hold which is
/// a level, not a duration. No quantization — the sum is the exact f64
/// total of the canonical wire values.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EnvelopeTimeSumView {
    pub envelope: usize,
    pub attack_s: f64,
    pub decay_s: f64,
    pub release_s: f64,
    /// Exact total of the three timed segments in seconds.
    pub total_s: f64,
    /// Exact total in milliseconds (total_s * 1000).
    pub total_ms: f64,
    pub implicit: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read-only total envelope duration readout exact in milliseconds.
pub fn envelope_time_sum_view(
    draft: &Draft,
    envelope: usize,
    bounds: super::control::LogicalRect,
) -> Result<EnvelopeTimeSumView, String> {
    if !(1..=3).contains(&envelope) {
        return Err("Forge envelope time sum missing envelope".into());
    }
    let read = |stage: &str| -> Result<(f64, bool), String> {
        let key = format!("env{envelope}.{stage}");
        let control = super::control::ScalarControl::bind(draft, &key)
            .ok_or("Forge envelope time sum missing control")?;
        let plain = control
            .plain()
            .ok_or("Forge envelope time sum missing conversion")?;
        let implicit =
            draft.patch()["set"].get(&key).is_none() || draft.patch()["set"][&key].is_null();
        Ok((plain, implicit))
    };
    let (attack_s, attack_implicit) = read("attack")?;
    let (decay_s, decay_implicit) = read("decay")?;
    let (release_s, release_implicit) = read("release")?;
    let total_s = attack_s + decay_s + release_s;
    let total_ms = total_s * 1000.;
    let implicit = attack_implicit && decay_implicit && release_implicit;
    let text = format!(
        "env{envelope} total duration · {} ms excluding sustain hold",
        super::control::precision_label(total_ms, 1)
    );
    let accessibility_text = format!(
        "Envelope {envelope} attack, decay and release sum to exactly {} milliseconds excluding the sustain hold, which is a level rather than a duration.",
        super::control::precision_label(total_ms, 1)
    );
    Ok(EnvelopeTimeSumView {
        envelope,
        attack_s,
        decay_s,
        release_s,
        total_s,
        total_ms,
        implicit,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral voice-mode presentation. Canonical DSP semantics: `poly`
/// gives each note an independent voice up to the polyphony limit; `mono`
/// shares one voice and re-gates the envelopes on every new note
/// (`retrigger: matches!(mode, Mode::Mono)` in the canonical voice
/// allocator); `legato` shares one voice without retriggering, so envelope
/// state carries across notes. Presentation must state the envelope
/// interaction exactly and never conflate mono with legato.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct VoiceModeView {
    pub mode: String,
    /// Exact envelope gate interaction of the canonical mode.
    pub envelope_interaction: String,
    /// True when the mode retriggers envelopes on every new note (mono).
    pub retriggers_envelopes: bool,
    pub implicit: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Exact envelope interaction per canonical voice mode.
pub fn voice_mode_interaction(mode: &str) -> Option<(&'static str, bool)> {
    match mode {
        "poly" => Some((
            "each note gets an independent voice and independent envelopes up to the polyphony limit",
            false,
        )),
        "mono" => Some((
            "all notes share one voice and every new note re-gates the envelopes",
            true,
        )),
        "legato" => Some((
            "all notes share one voice and envelopes carry across notes without retriggering",
            false,
        )),
        _ => None,
    }
}

/// Read-only voice-mode presentation exact across poly, mono and legato.
pub fn voice_mode_view(
    draft: &Draft,
    bounds: super::control::LogicalRect,
) -> Result<VoiceModeView, String> {
    let control = super::control::ScalarControl::bind(draft, "mode")
        .ok_or("Forge voice mode missing control")?;
    let mode = control
        .value()
        .as_str()
        .ok_or("Forge voice mode missing value")?
        .to_owned();
    let (interaction, retriggers) =
        voice_mode_interaction(&mode).ok_or("Forge voice mode missing interaction")?;
    let implicit =
        draft.patch()["set"].get("mode").is_none() || draft.patch()["set"]["mode"].is_null();
    let text = format!("voice mode · {mode}");
    let accessibility_text = format!("Voice mode is {mode}: {interaction}.");
    Ok(VoiceModeView {
        mode,
        envelope_interaction: interaction.to_owned(),
        retriggers_envelopes: retriggers,
        implicit,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral glide trigger presentation. Canonical engine semantics:
/// with `legato` triggering, a new note glides from the previous pitch only
/// when the notes overlap; without overlap the new note starts exactly at
/// its own pitch. With `always` triggering every new note glides from the
/// previous pitch whether or not the notes overlap. Presentation must state
/// the overlap condition exactly and never imply glide time changes.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GlideTriggerView {
    pub trigger: String,
    /// Exact overlap interaction of the canonical trigger mode.
    pub overlap_interaction: String,
    pub implicit: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Exact overlap interaction per canonical glide trigger mode.
pub fn glide_trigger_interaction(mode: &str) -> Option<&'static str> {
    match mode {
        "always" => {
            Some("every new note glides from the previous pitch whether or not the notes overlap")
        }
        "legato" => Some(
            "a new note glides from the previous pitch only when the notes overlap; without overlap it starts exactly at its own pitch",
        ),
        _ => None,
    }
}

/// Read-only glide trigger presentation exact across always and legato.
pub fn glide_trigger_view(
    draft: &Draft,
    bounds: super::control::LogicalRect,
) -> Result<GlideTriggerView, String> {
    let control = super::control::ScalarControl::bind(draft, "glide.trigger")
        .ok_or("Forge glide trigger missing control")?;
    let trigger = control
        .value()
        .as_str()
        .ok_or("Forge glide trigger missing value")?
        .to_owned();
    let interaction =
        glide_trigger_interaction(&trigger).ok_or("Forge glide trigger missing interaction")?;
    let implicit = draft.patch()["set"].get("glide.trigger").is_none()
        || draft.patch()["set"]["glide.trigger"].is_null();
    let text = format!("glide trigger · {trigger}");
    let accessibility_text = format!("Glide trigger is {trigger}: {interaction}.");
    Ok(GlideTriggerView {
        trigger,
        overlap_interaction: interaction.to_owned(),
        implicit,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral polyphony limit readout. Canonical truth: `polyphony` is an
/// integer voice cap 1..=32 defaulting to 32. In mono and legato voice
/// modes the cap is irrelevant because the modes share a single voice; in
/// poly mode it bounds simultaneous voices exactly. Presentation must state
/// the mode interaction rather than implying the cap always applies.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PolyphonyView {
    pub limit: u64,
    pub mode: String,
    /// True when the voice mode makes the cap irrelevant (mono/legato).
    pub cap_irrelevant: bool,
    pub implicit: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read-only polyphony limit readout exact as integer voices.
pub fn polyphony_view(
    draft: &Draft,
    bounds: super::control::LogicalRect,
) -> Result<PolyphonyView, String> {
    let control = super::control::ScalarControl::bind(draft, "polyphony")
        .ok_or("Forge polyphony missing control")?;
    let limit = control
        .value()
        .as_u64()
        .ok_or("Forge polyphony missing value")?;
    let mode = super::control::ScalarControl::bind(draft, "mode")
        .and_then(|control| control.value().as_str().map(str::to_owned))
        .unwrap_or_else(|| "poly".to_owned());
    let cap_irrelevant = matches!(mode.as_str(), "mono" | "legato");
    let implicit = draft.patch()["set"].get("polyphony").is_none()
        || draft.patch()["set"]["polyphony"].is_null();
    let text = format!("polyphony · {limit} voices");
    let accessibility_text = if cap_irrelevant {
        format!(
            "Polyphony limit is {limit} voices, but the voice mode is {mode}, which shares a single voice, so the limit does not apply."
        )
    } else {
        format!("Polyphony limit is exactly {limit} simultaneous voices in poly mode.")
    };
    Ok(PolyphonyView {
        limit,
        mode,
        cap_irrelevant,
        implicit,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral envelope sustain level readout exact in percent. Canonical
/// ratio units 0..=1; exactly zero sustain means the envelope decays fully
/// to silence while gated, which must be disclosed rather than implying a
/// floor. The sustain level is a level, not a duration.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EnvelopeSustainView {
    pub envelope: usize,
    pub ratio: f64,
    pub percent: f64,
    /// True at exactly zero: the envelope decays to silence while gated.
    pub decays_to_silence: bool,
    pub implicit: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read-only sustain level readout exact in percent.
pub fn envelope_sustain_view(
    draft: &Draft,
    envelope: usize,
    bounds: super::control::LogicalRect,
) -> Result<EnvelopeSustainView, String> {
    if !(1..=3).contains(&envelope) {
        return Err("Forge sustain missing envelope".into());
    }
    let key = format!("env{envelope}.sustain");
    let control =
        super::control::ScalarControl::bind(draft, &key).ok_or("Forge sustain missing control")?;
    let ratio = control.plain().ok_or("Forge sustain missing conversion")?;
    let percent = ratio * 100.;
    let decays_to_silence = ratio == 0.;
    let implicit = draft.patch()["set"].get(&key).is_none() || draft.patch()["set"][&key].is_null();
    let text = format!(
        "env{envelope} sustain · {} %",
        super::control::precision_label(percent, 1)
    );
    let accessibility_text = if decays_to_silence {
        format!(
            "Envelope {envelope} sustain is exactly zero percent: the envelope decays fully to silence even while the note is held."
        )
    } else {
        format!(
            "Envelope {envelope} sustains at exactly {} percent of peak while the note is held.",
            super::control::precision_label(percent, 1)
        )
    };
    Ok(EnvelopeSustainView {
        envelope,
        ratio,
        percent,
        decays_to_silence,
        implicit,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral voice stealing presentation. Canonical allocator semantics:
/// mono and legato modes always use exactly one voice — the allocator
/// forces the polyphony cap to 1 regardless of the patch value — and a new
/// note retargets the sounding voice. In poly mode voices allocate in a
/// total order: free slots first, then the oldest released voice, then the
/// quietest held voice; ties resolve in slot order. Presentation states
/// this order exactly and never implies random or round-robin stealing.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct VoiceStealingView {
    pub mode: String,
    /// Effective voice count the allocator uses: exactly 1 in mono/legato.
    pub effective_voices: u64,
    /// Exact allocation order description.
    pub allocation_order: String,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read-only voice stealing presentation exact per canonical allocator.
pub fn voice_stealing_view(
    draft: &Draft,
    bounds: super::control::LogicalRect,
) -> Result<VoiceStealingView, String> {
    let mode = super::control::ScalarControl::bind(draft, "mode")
        .and_then(|control| control.value().as_str().map(str::to_owned))
        .unwrap_or_else(|| "poly".to_owned());
    let limit = super::control::ScalarControl::bind(draft, "polyphony")
        .and_then(|control| control.value().as_u64())
        .unwrap_or(32)
        .clamp(1, 32);
    let effective_voices = if mode == "poly" { limit } else { 1 };
    let allocation_order = if mode == "poly" {
        "free slots first, then the oldest released voice, then the quietest held voice, ties in slot order"
    } else {
        "a single shared voice retargeted by each new note"
    };
    let text = format!("voice allocation · {mode} · {effective_voices} voices");
    let accessibility_text = if mode == "poly" {
        format!(
            "In poly mode up to {effective_voices} voices sound at once. When every voice is busy a new note takes a voice in exact order: a free slot first, then the oldest released voice, then the quietest held voice, with ties resolved in slot order."
        )
    } else {
        format!(
            "In {mode} mode exactly one voice sounds: every new note retargets that single voice, so the previous note stops regardless of the polyphony setting."
        )
    };
    Ok(VoiceStealingView {
        mode,
        effective_voices,
        allocation_order: allocation_order.to_owned(),
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral envelope segment dominance readout: which of attack,
/// decay, release contributes the largest share of total duration.
/// Sustain hold is excluded — it has no fixed duration. Ties resolve in
/// stage order (attack before decay before release) deterministically.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EnvelopeSegmentDominance {
    pub attack_seconds: f64,
    pub decay_seconds: f64,
    pub release_seconds: f64,
    pub total_seconds: f64,
    pub dominant: String,
    /// Dominant segment's share of total duration in percent; zero when the
    /// total is zero.
    pub share_percent: f64,
    /// True when another segment matches the dominant share.
    pub tied: bool,
    pub text: String,
    pub accessibility_text: String,
}

/// Read-only envelope segment dominance exact per canonical times.
pub fn envelope_segment_dominance(
    draft: &Draft,
    env: u8,
) -> Result<EnvelopeSegmentDominance, String> {
    if !(1..=3).contains(&env) {
        return Err(format!("unknown envelope {env}"));
    }
    let read = |key: &str| -> Result<f64, String> {
        super::control::ScalarControl::bind(draft, key)
            .and_then(|control| control.plain())
            .ok_or_else(|| format!("missing canonical conversion for {key}"))
    };
    let attack_seconds = read(&format!("env{env}.attack"))?;
    let decay_seconds = read(&format!("env{env}.decay"))?;
    let release_seconds = read(&format!("env{env}.release"))?;
    let total_seconds = attack_seconds + decay_seconds + release_seconds;
    let times = [
        ("attack", attack_seconds),
        ("decay", decay_seconds),
        ("release", release_seconds),
    ];
    let dominant_time = times
        .iter()
        .map(|(_, time)| *time)
        .fold(f64::NEG_INFINITY, f64::max);
    let dominant = times
        .iter()
        .find(|(_, time)| *time == dominant_time)
        .map(|(name, _)| (*name).to_owned())
        .unwrap_or_else(|| "attack".to_owned());
    let tied = times
        .iter()
        .filter(|(_, time)| *time == dominant_time)
        .count()
        > 1;
    let share_percent = if total_seconds > 0. {
        dominant_time / total_seconds * 100.
    } else {
        0.
    };
    let text = format!("{dominant} dominates · {share_percent:.1}% of motion");
    let accessibility_text = if total_seconds == 0. {
        "Attack, decay and release are all zero: the envelope has no duration to divide.".to_owned()
    } else if tied {
        format!(
            "Attack, decay and release tie at {share_percent:.1}% or share the longest time; ties resolve in stage order. Sustain hold is excluded because it has no fixed duration."
        )
    } else {
        format!(
            "{dominant} dominates the envelope motion at {share_percent:.1}% of the {total_seconds:.2} second attack plus decay plus release. Sustain hold is excluded because it has no fixed duration."
        )
    };
    Ok(EnvelopeSegmentDominance {
        attack_seconds,
        decay_seconds,
        release_seconds,
        total_seconds,
        dominant,
        share_percent,
        tied,
        text,
        accessibility_text,
    })
}

/// Host-neutral effective voice budget readout: combines mode and the
/// polyphony cap exactly as the canonical allocator clamps them — mono and
/// legato force exactly one voice regardless of the cap, poly clamps the
/// cap to 1..=32.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct VoiceBudgetView {
    pub mode: String,
    /// Polyphony cap as patched.
    pub patched_cap: u64,
    /// Effective voices the allocator will use.
    pub effective_voices: u64,
    /// True when the patched cap differs from the effective count.
    pub cap_overridden: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read-only effective voice budget exact per canonical allocator.
pub fn voice_budget_view(
    draft: &Draft,
    bounds: super::control::LogicalRect,
) -> Result<VoiceBudgetView, String> {
    let mode = super::control::ScalarControl::bind(draft, "mode")
        .and_then(|control| control.value().as_str().map(str::to_owned))
        .unwrap_or_else(|| "poly".to_owned());
    let patched_cap = super::control::ScalarControl::bind(draft, "polyphony")
        .and_then(|control| control.value().as_u64())
        .unwrap_or(32);
    let effective_voices = if mode == "poly" {
        patched_cap.clamp(1, 32)
    } else {
        1
    };
    let cap_overridden = patched_cap != effective_voices;
    let text = format!("voice budget · {effective_voices} voices");
    let accessibility_text = if cap_overridden {
        format!(
            "Patched polyphony {patched_cap} yields exactly {effective_voices} effective voices in {mode} mode: the allocator clamps the cap to 1-32 in poly and forces one voice in mono and legato."
        )
    } else {
        format!(
            "Voice budget is exactly {effective_voices} voices in {mode} mode, matching the patched cap."
        )
    };
    Ok(VoiceBudgetView {
        mode,
        patched_cap,
        effective_voices,
        cap_overridden,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral envelope assignment visibility: which matrix destinations
/// each of the three envelopes routes to. Unassigned envelopes are
/// disclosed rather than hidden.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EnvelopeAssignmentView {
    pub envelope: u8,
    /// Canonical matrix destinations this envelope routes to, in slot
    /// order.
    pub destinations: Vec<String>,
    pub assigned: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read-only envelope assignment visibility exact from patch matrix rows.
pub fn envelope_assignment_view(
    draft: &Draft,
    envelope: u8,
    bounds: super::control::LogicalRect,
) -> Result<EnvelopeAssignmentView, String> {
    if !(1..=3).contains(&envelope) {
        return Err(format!("unknown envelope {envelope}"));
    }
    let source = format!("env{envelope}");
    let rows = draft
        .patch()
        .get("route")
        .and_then(|value| value.as_array())
        .cloned()
        .unwrap_or_default();
    let mut rows_sorted: Vec<_> = rows
        .iter()
        .filter(|row| row.get("source").and_then(|value| value.as_str()) == Some(source.as_str()))
        .collect();
    rows_sorted.sort_by_key(|row| {
        row.get("slot")
            .and_then(|value| value.as_u64())
            .unwrap_or(0)
    });
    let destinations: Vec<String> = rows_sorted
        .iter()
        .filter_map(|row| {
            row.get("dest")
                .and_then(|value| value.as_str())
                .map(str::to_owned)
        })
        .collect();
    let assigned = !destinations.is_empty();
    let text = if assigned {
        format!("env{envelope} → {}", destinations.join(", "))
    } else {
        format!("env{envelope} · unassigned")
    };
    let accessibility_text = if assigned {
        format!(
            "Envelope {envelope} routes to {} in slot order.",
            destinations.join(", ")
        )
    } else {
        format!(
            "Envelope {envelope} is unassigned: it modulates nothing, though its time and level controls still shape any future routing."
        )
    };
    Ok(EnvelopeAssignmentView {
        envelope,
        destinations,
        assigned,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral glide behavior readout combining mode and glide time.
/// Canonical semantics: zero time disables glide entirely; legato glides
/// only across note overlap; mono glides with envelope retrigger; poly
/// portamento behavior follows the shared voice allocator.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GlideModeView {
    pub mode: String,
    pub glide_seconds: f64,
    /// True at exactly zero glide time: no glide regardless of mode.
    pub glide_off: bool,
    pub behavior_text: String,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read-only glide behavior exact per canonical mode and time.
pub fn glide_mode_view(
    draft: &Draft,
    bounds: super::control::LogicalRect,
) -> Result<GlideModeView, String> {
    let mode = super::control::ScalarControl::bind(draft, "mode")
        .and_then(|control| control.value().as_str().map(str::to_owned))
        .unwrap_or_else(|| "poly".to_owned());
    let glide_seconds = super::control::ScalarControl::bind(draft, "glide.time")
        .and_then(|control| control.plain())
        .unwrap_or(0.);
    let glide_off = glide_seconds == 0.;
    let behavior_text = if glide_off {
        "glide off: notes start exactly at pitch".to_owned()
    } else {
        match mode.as_str() {
            "legato" => {
                "glides only across overlapping notes; isolated notes start exactly at pitch"
                    .to_owned()
            }
            "mono" => "glides on every note with envelope retrigger".to_owned(),
            _ => "glides across voice allocation in poly playback".to_owned(),
        }
    };
    let text = format!("glide · {mode} · {:.0} ms", glide_seconds * 1000.);
    let accessibility_text = if glide_off {
        "Glide time is zero: every note starts exactly at pitch regardless of mode.".to_owned()
    } else {
        format!(
            "Glide time {} ms in {mode} mode: {behavior_text}.",
            super::control::precision_label(glide_seconds * 1000., 0)
        )
    };
    Ok(GlideModeView {
        mode,
        glide_seconds,
        glide_off,
        behavior_text,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral envelope retrigger choice presentation across the three
/// canonical modes: restart begins attack from the current level rising
/// the remaining distance over the full attack time, legato re-gating
/// changes nothing while running, reset-to-zero snaps exactly to zero.
/// Interaction with voice mode is disclosed: mono always retriggers.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RetriggerChoiceView {
    pub envelope: u8,
    pub choice: String,
    pub behavior_text: String,
    /// True in mono voice mode: retrigger is forced regardless of choice.
    pub mono_forces_retrigger: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read-only retrigger choice presentation exact per canonical semantics.
pub fn retrigger_choice_view(
    draft: &Draft,
    envelope: u8,
    bounds: super::control::LogicalRect,
) -> Result<RetriggerChoiceView, String> {
    if !(1..=3).contains(&envelope) {
        return Err(format!("unknown envelope {envelope}"));
    }
    let choice = super::control::ScalarControl::bind(draft, &format!("env{envelope}.retrigger"))
        .and_then(|control| control.value().as_str().map(str::to_owned))
        .unwrap_or_else(|| "legato".to_owned());
    let mode = super::control::ScalarControl::bind(draft, "mode")
        .and_then(|control| control.value().as_str().map(str::to_owned))
        .unwrap_or_else(|| "poly".to_owned());
    let mono_forces_retrigger = mode == "mono";
    let behavior_text = match choice.as_str() {
        "restart" => "attack restarts from the current level, rising the remaining distance over the full attack time",
        "legato" => "re-gating changes nothing while the envelope is running",
        "reset-to-zero" => "the level snaps exactly to zero before attacking",
        other => return Err(format!("unknown retrigger choice {other}")),
    }
    .to_owned();
    let text = format!("env{envelope} retrigger · {choice}");
    let accessibility_text = if mono_forces_retrigger {
        format!(
            "Retrigger choice is {choice}: {behavior_text}. In mono voice mode notes always retrigger the envelope regardless of this choice."
        )
    } else {
        format!("Retrigger choice is {choice}: {behavior_text}.")
    };
    Ok(RetriggerChoiceView {
        envelope,
        choice,
        behavior_text,
        mono_forces_retrigger,
        text,
        accessibility_text,
        bounds,
    })
}
