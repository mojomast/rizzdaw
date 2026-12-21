//! Host-neutral Forge voice, polyphony and glide section contract.
//!
//! Coordinates are y-down logical points relative to the section before host
//! scale. Hosts own pixels, input routing, focus chrome, undo and publication;
//! this module owns canonical descriptors, enabled state, accessible text and
//! deterministic hit geometry. Mutation-producing input must use each lane's
//! `input_permitted` gate: inactive lanes remain visible and inspectable but
//! reject pointer, wheel, keyboard, exact-entry, reset, accessibility-value
//! and host-gesture mutation paths. It does not duplicate voice-stealing DSP.

use super::Draft;
use super::control::{
    LogicalRect, ROTARY_CONTROL_COMPACT_SIZE, ROTARY_CONTROL_EXPANDED_SIZE, Role, ScalarControl,
};
use rizz_dsp::forge::params::Taper;
use serde::Serialize;
use serde_json::Value;

pub const VOICE_SECTION_MINIMUM_WIDTH: f32 = 280.;
pub const VOICE_SECTION_COMPACT_WIDTH: f32 = 560.;
pub const VOICE_SECTION_STATUS_HEIGHT: f32 = 18.;
pub const VOICE_SECTION_CHOICE_HEIGHT: f32 = 52.;
pub const VOICE_SECTION_SPACING: f32 = 6.;
pub const VOICE_SECTION_ITEM_SPACING: f32 = 8.;
pub const VOICE_CHOICE_WIDTH_COMPACT: f32 = 128.;
pub const VOICE_CHOICE_WIDTH_EXPANDED: f32 = 140.;

const MODE: usize = 0;
const POLYPHONY: usize = 1;
const ROUTING: usize = 2;
const GLIDE_TIME: usize = 3;
const GLIDE_TRIGGER: usize = 4;
const GLIDE_TYPE: usize = 5;

const ITEMS: [(&str, VoiceItemKind, &str); 6] = [
    ("mode", VoiceItemKind::Choice, "Voice mode"),
    ("polyphony", VoiceItemKind::Scalar, "Polyphony"),
    ("routing", VoiceItemKind::Choice, "Filter routing"),
    ("glide.time", VoiceItemKind::Scalar, "Glide time"),
    ("glide.trigger", VoiceItemKind::Choice, "Glide trigger"),
    ("glide.type", VoiceItemKind::Choice, "Glide type"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum VoiceItemKind {
    Choice,
    Scalar,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct VoiceItemFrame {
    pub key: &'static str,
    pub kind: VoiceItemKind,
    pub bounds: LogicalRect,
    pub row: usize,
    pub focus_order: usize,
}

/// Deterministic logical geometry for the cohesive voice/glide section.
/// Items use canonical focus order: voice mode, polyphony, filter routing,
/// glide time, glide trigger, then glide type. Geometry is one deterministic
/// width-dependent flow: wide surfaces keep the full row together, while
/// compact surfaces wrap rather than shrinking hit targets.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct VoiceSectionFrame {
    pub width: f32,
    pub height: f32,
    pub required_height: f32,
    pub compact: bool,
    pub status_bounds: LogicalRect,
    pub items: Vec<VoiceItemFrame>,
}

fn scalar_size(compact: bool) -> super::embedding::LogicalSize {
    if compact {
        ROTARY_CONTROL_COMPACT_SIZE
    } else {
        ROTARY_CONTROL_EXPANDED_SIZE
    }
}

fn item_size(kind: VoiceItemKind, compact: bool) -> (f32, f32) {
    match kind {
        VoiceItemKind::Choice => (
            if compact {
                VOICE_CHOICE_WIDTH_COMPACT
            } else {
                VOICE_CHOICE_WIDTH_EXPANDED
            },
            VOICE_SECTION_CHOICE_HEIGHT,
        ),
        VoiceItemKind::Scalar => {
            let size = scalar_size(compact);
            (size.width, size.height)
        }
    }
}

fn layout_group(
    items: &mut [VoiceItemFrame],
    indices: &[usize],
    width: f32,
    compact: bool,
    start_y: f32,
    start_row: usize,
) -> (f32, usize) {
    let mut x = 0.;
    let mut y = start_y;
    let mut row_height = 0.;
    let mut row = start_row;
    for index in indices {
        let (_, kind, _) = ITEMS[*index];
        let (item_width, item_height) = item_size(kind, compact);
        if x > 0. && x + item_width > width + 0.01 {
            y += row_height + VOICE_SECTION_SPACING;
            x = 0.;
            row_height = 0.;
            row += 1;
        }
        items[*index].bounds = LogicalRect::new(x, y, item_width, item_height);
        items[*index].row = row;
        x += item_width + VOICE_SECTION_ITEM_SPACING;
        row_height = row_height.max(item_height);
    }
    (y + row_height + VOICE_SECTION_SPACING, row + 1)
}

fn frame_layout(width: f32, compact: bool) -> (f32, Vec<VoiceItemFrame>) {
    let mut items: Vec<_> = ITEMS
        .iter()
        .enumerate()
        .map(|(index, (key, kind, _))| VoiceItemFrame {
            key,
            kind: *kind,
            bounds: LogicalRect::default(),
            row: 0,
            focus_order: index + 1,
        })
        .collect();
    let (controls_end, _) = layout_group(
        &mut items,
        &[
            MODE,
            POLYPHONY,
            ROUTING,
            GLIDE_TIME,
            GLIDE_TRIGGER,
            GLIDE_TYPE,
        ],
        width,
        compact,
        0.,
        0,
    );
    (controls_end + VOICE_SECTION_STATUS_HEIGHT, items)
}

/// Minimum logical height needed by the current compact/expanded wrapping.
pub fn voice_section_required_height(width: f32) -> Result<f32, String> {
    if !width.is_finite() {
        return Err("Forge voice geometry must be finite".into());
    }
    if width < VOICE_SECTION_MINIMUM_WIDTH {
        return Err(format!(
            "Forge voice width must be at least {VOICE_SECTION_MINIMUM_WIDTH} logical points"
        ));
    }
    let compact = width < VOICE_SECTION_COMPACT_WIDTH;
    Ok(frame_layout(width, compact).0)
}

/// Validate deterministic compact/expanded voice-section geometry. Heights
/// below the required height are rejected so hosts scroll or allocate room
/// instead of shrinking mode, voice-count or glide hit targets.
pub fn voice_section_frame(width: f32, height: f32) -> Result<VoiceSectionFrame, String> {
    if !width.is_finite() || !height.is_finite() {
        return Err("Forge voice geometry must be finite".into());
    }
    let required_height = voice_section_required_height(width)?;
    if height < required_height {
        return Err(format!(
            "Forge voice height must be at least {required_height} logical points"
        ));
    }
    let compact = width < VOICE_SECTION_COMPACT_WIDTH;
    let (_, items) = frame_layout(width, compact);
    Ok(VoiceSectionFrame {
        width,
        height,
        required_height,
        compact,
        status_bounds: LogicalRect::new(
            0.,
            required_height - VOICE_SECTION_STATUS_HEIGHT,
            width,
            VOICE_SECTION_STATUS_HEIGHT,
        ),
        items,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum VoiceScalarTaper {
    Linear,
    Integer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum VoiceControlActivity {
    Active,
    Inactive,
}

/// Mutation-path input modalities hosts must gate through the lane's
/// enabled state. Focus movement, value reading and accessibility inspection
/// are not in this enum: inactive lanes remain visible and inspectable in
/// canonical order, but every mutation-path route here is closed while
/// the lane is inactive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum VoiceLaneInput {
    PointerPress,
    PointerDrag,
    Wheel,
    ArrowStep,
    PageStep,
    ExactEntryOpen,
    ExactEntryCommit,
    Reset,
    DoubleClickReset,
    AccessibilityValueWrite,
    HostGesture,
}

impl VoiceLaneInput {
    pub const ALL: [Self; 11] = [
        Self::PointerPress,
        Self::PointerDrag,
        Self::Wheel,
        Self::ArrowStep,
        Self::PageStep,
        Self::ExactEntryOpen,
        Self::ExactEntryCommit,
        Self::Reset,
        Self::DoubleClickReset,
        Self::AccessibilityValueWrite,
        Self::HostGesture,
    ];
}

fn mutation_input_permitted(enabled: bool, input: VoiceLaneInput) -> bool {
    let _ = input;
    enabled
}

/// Editable scalar lane in the cohesive voice section. Disabled lanes remain
/// visible so latent patch state is inspectable, but hosts must not route
/// mutation-path input to them or imply immediate audible effect.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct VoiceScalarView {
    pub key: String,
    pub caption: String,
    pub value_text: String,
    pub physical_value: f64,
    pub normalized: f64,
    pub taper: VoiceScalarTaper,
    pub keyboard_step: f64,
    pub keyboard_fine_step: f64,
    pub role: Role,
    pub activity: VoiceControlActivity,
    pub enabled: bool,
    pub activity_text: String,
    pub accessibility_label: String,
    pub accessibility_value: String,
    pub accessibility_help: String,
    pub bounds: LogicalRect,
    pub focus_order: usize,
}

impl VoiceScalarView {
    /// Whether a host may route one mutation-path input modality to
    /// this lane. Inspection and focus movement are not covered here and
    /// remain available for inactive lanes.
    pub fn input_permitted(&self, input: VoiceLaneInput) -> bool {
        mutation_input_permitted(self.enabled, input)
    }

    /// Canonical inactive reason to expose when rejecting input.
    pub fn input_rejection_reason(&self, input: VoiceLaneInput) -> Option<&str> {
        (!self.input_permitted(input))
            .then_some(self.activity_text.as_str())
            .filter(|reason| !reason.is_empty())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct VoiceChoiceOptionView {
    pub value: String,
    pub label: String,
    pub wire: Value,
    pub selected: bool,
    pub enabled: bool,
    pub disabled_reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct VoiceChoiceView {
    pub key: String,
    pub caption: String,
    pub value: String,
    pub choices: Vec<VoiceChoiceOptionView>,
    pub role: Role,
    pub activity: VoiceControlActivity,
    pub enabled: bool,
    pub activity_text: String,
    pub accessibility_label: String,
    pub accessibility_value: String,
    pub accessibility_help: String,
    pub bounds: LogicalRect,
    pub focus_order: usize,
}

impl VoiceChoiceView {
    /// Whether a host may route one mutation-path input modality to
    /// this lane. Inspection and focus movement are not covered here and
    /// remain available for inactive lanes.
    pub fn input_permitted(&self, input: VoiceLaneInput) -> bool {
        mutation_input_permitted(self.enabled, input)
    }

    /// Canonical inactive reason to expose when rejecting input.
    pub fn input_rejection_reason(&self, input: VoiceLaneInput) -> Option<&str> {
        (!self.input_permitted(input))
            .then_some(self.activity_text.as_str())
            .filter(|reason| !reason.is_empty())
    }
}

/// Complete host-neutral voice/glide section state. Preview is deliberately
/// textual rather than a simulated voice animation: the host hears real patch
/// state through the existing instrument runtime.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct VoiceSectionView {
    pub title: String,
    pub frame: VoiceSectionFrame,
    pub status_text: String,
    pub accessibility_status: String,
    pub mode: VoiceChoiceView,
    pub polyphony: VoiceScalarView,
    pub routing: VoiceChoiceView,
    pub glide_time: VoiceScalarView,
    pub glide_trigger: VoiceChoiceView,
    pub glide_type: VoiceChoiceView,
    pub inactive_summary: Vec<String>,
}

fn item_frame<'a>(frame: &'a VoiceSectionFrame, key: &str) -> Result<&'a VoiceItemFrame, String> {
    frame
        .items
        .iter()
        .find(|item| item.key == key)
        .ok_or_else(|| format!("missing Forge voice frame item {key}"))
}

fn bind(draft: &Draft, key: &str) -> Result<ScalarControl, String> {
    ScalarControl::bind(draft, key).ok_or_else(|| format!("Missing Forge voice control {key}"))
}

fn choice_label(key: &str, value: &str) -> String {
    match (key, value) {
        ("mode", "poly") => "Poly".into(),
        ("mode", "mono") => "Mono".into(),
        ("mode", "legato") => "Legato".into(),
        ("routing", "serial") => "Serial".into(),
        ("routing", "parallel") => "Parallel".into(),
        ("glide.trigger", "always") => "Always".into(),
        ("glide.trigger", "legato") => "Legato only".into(),
        ("glide.type", "time") => "Constant time".into(),
        ("glide.type", "rate") => "Constant rate".into(),
        (_, other) => other.into(),
    }
}

fn lane_activity(key: &str, mode: &str, glide_active: bool) -> (bool, String) {
    match key {
        "polyphony" if mode != "poly" => (
            false,
            format!("inactive because {mode} uses one shared voice"),
        ),
        "glide.trigger" | "glide.type" if !glide_active => (
            false,
            "inactive while base glide is zero and no route can increase it".into(),
        ),
        _ => (true, String::new()),
    }
}

fn choice_view(
    draft: &Draft,
    key: &str,
    caption: &str,
    mode: &str,
    glide_active: bool,
    frame: &VoiceSectionFrame,
) -> Result<VoiceChoiceView, String> {
    let control = bind(draft, key)?;
    let item = item_frame(frame, key)?;
    let items = match control.descriptor().taper {
        Taper::Choice(items) => items,
        _ => return Err(format!("Forge voice control {key} is not a choice lane")),
    };
    let current = control.value().as_str().unwrap_or_default().to_owned();
    let (enabled, activity_text) = lane_activity(key, mode, glide_active);
    let disabled_reason = (!enabled).then(|| activity_text.clone());
    let choices = items
        .iter()
        .map(|value| VoiceChoiceOptionView {
            value: (*value).into(),
            label: choice_label(key, value),
            wire: Value::String((*value).into()),
            selected: current == *value,
            enabled,
            disabled_reason: disabled_reason.clone(),
        })
        .collect();
    let mut help = control.accessibility_help().to_owned();
    if !activity_text.is_empty() {
        help.push_str(" Currently ");
        help.push_str(&activity_text);
        help.push('.');
    }
    Ok(VoiceChoiceView {
        key: key.into(),
        caption: caption.into(),
        value: choice_label(key, &current),
        choices,
        role: control.role(),
        activity: if enabled {
            VoiceControlActivity::Active
        } else {
            VoiceControlActivity::Inactive
        },
        enabled,
        activity_text,
        accessibility_label: control.accessibility_label(caption),
        accessibility_value: choice_label(key, &current),
        accessibility_help: help,
        bounds: item.bounds,
        focus_order: item.focus_order,
    })
}

fn scalar_view(
    draft: &Draft,
    key: &str,
    caption: &str,
    mode: &str,
    glide_active: bool,
    frame: &VoiceSectionFrame,
) -> Result<VoiceScalarView, String> {
    let control = bind(draft, key)?;
    let item = item_frame(frame, key)?;
    let taper = match control.descriptor().taper {
        Taper::Linear => VoiceScalarTaper::Linear,
        Taper::Integer => VoiceScalarTaper::Integer,
        _ => return Err(format!("Forge voice control {key} is not a scalar lane")),
    };
    let keyboard_step = control.normalized_step();
    let keyboard_fine_step = if taper == VoiceScalarTaper::Integer {
        keyboard_step
    } else {
        keyboard_step * super::control::FINE_STEP_RATIO
    };
    let (enabled, activity_text) = lane_activity(key, mode, glide_active);
    let mut help = control.accessibility_help().to_owned();
    if !activity_text.is_empty() {
        help.push_str(" Currently ");
        help.push_str(&activity_text);
        help.push('.');
    }
    Ok(VoiceScalarView {
        key: key.into(),
        caption: caption.into(),
        value_text: control.readout(),
        physical_value: if taper == VoiceScalarTaper::Integer {
            control.value().as_f64().unwrap_or_default()
        } else {
            control.plain().unwrap_or_default()
        },
        normalized: control.normalized(),
        taper,
        keyboard_step,
        keyboard_fine_step,
        role: control.role(),
        activity: if enabled {
            VoiceControlActivity::Active
        } else {
            VoiceControlActivity::Inactive
        },
        enabled,
        activity_text,
        accessibility_label: control.accessibility_label(caption),
        accessibility_value: control.readout(),
        accessibility_help: help,
        bounds: item.bounds,
        focus_order: item.focus_order,
    })
}

fn voice_value(draft: &Draft, key: &str) -> Result<String, String> {
    Ok(bind(draft, key)?
        .value()
        .as_str()
        .unwrap_or_default()
        .to_owned())
}

/// Build the complete host-neutral voice section for the current patch.
pub fn voice_section_view(
    draft: &Draft,
    width: f32,
    height: f32,
) -> Result<VoiceSectionView, String> {
    let frame = voice_section_frame(width, height)?;
    let mode = voice_value(draft, "mode")?;
    let trigger = voice_value(draft, "glide.trigger")?;
    let glide_type = voice_value(draft, "glide.type")?;
    let glide_time_control = bind(draft, "glide.time")?;
    let glide_seconds = glide_time_control.plain().unwrap_or_default();
    // Base zero does not mean inert when a route can raise the canonical
    // normalized glide destination above zero. Static travel is conservative
    // feedback, but it is exactly the host-neutral bound needed to keep the
    // behavior selectors editable for potentially audible modulated glide.
    let modulated_glide_possible = draft
        .modulation_travel("glide.time")
        .is_some_and(|travel| travel.high > 0.);
    let glide_active = glide_seconds > 0. || modulated_glide_possible;
    let polyphony_control = bind(draft, "polyphony")?;
    let polyphony = polyphony_control
        .value()
        .as_f64()
        .unwrap_or_default()
        .round() as usize;
    let voice_count = if mode == "poly" { polyphony } else { 1 };
    let mode_label = choice_label("mode", &mode);
    let mut status_text = if mode == "poly" {
        format!("{mode_label} · up to {voice_count} voices")
    } else {
        format!("{mode_label} · 1 shared voice")
    };
    status_text.push_str(" · ");
    if glide_active {
        if glide_seconds > 0. {
            status_text.push_str(&glide_time_control.readout());
        } else {
            status_text.push_str("modulated");
        }
        status_text.push_str(" glide");
        if trigger == "legato" {
            status_text.push_str(" on overlapping notes");
        } else {
            status_text.push_str(" on every note");
        }
        status_text.push_str(if glide_type == "rate" {
            " · constant rate"
        } else {
            " · constant time"
        });
    } else {
        status_text.push_str("glide off");
    }

    let mode_view = choice_view(draft, "mode", "Voice mode", &mode, glide_active, &frame)?;
    let polyphony_view = scalar_view(draft, "polyphony", "Polyphony", &mode, glide_active, &frame)?;
    let routing_view = choice_view(
        draft,
        "routing",
        "Filter routing",
        &mode,
        glide_active,
        &frame,
    )?;
    let glide_time_view = scalar_view(
        draft,
        "glide.time",
        "Glide time",
        &mode,
        glide_active,
        &frame,
    )?;
    let glide_trigger_view = choice_view(
        draft,
        "glide.trigger",
        "Glide trigger",
        &mode,
        glide_active,
        &frame,
    )?;
    let glide_type_view = choice_view(
        draft,
        "glide.type",
        "Glide type",
        &mode,
        glide_active,
        &frame,
    )?;
    let mut inactive_summary = Vec::new();
    for (enabled, caption, activity) in [
        (
            polyphony_view.enabled,
            polyphony_view.caption.as_str(),
            polyphony_view.activity_text.as_str(),
        ),
        (
            glide_trigger_view.enabled,
            glide_trigger_view.caption.as_str(),
            glide_trigger_view.activity_text.as_str(),
        ),
        (
            glide_type_view.enabled,
            glide_type_view.caption.as_str(),
            glide_type_view.activity_text.as_str(),
        ),
    ] {
        if !enabled {
            inactive_summary.push(format!("{caption}: {activity}"));
        }
    }
    Ok(VoiceSectionView {
        title: "Voice / routing".into(),
        frame,
        accessibility_status: status_text.clone(),
        status_text,
        mode: mode_view,
        polyphony: polyphony_view,
        routing: routing_view,
        glide_time: glide_time_view,
        glide_trigger: glide_trigger_view,
        glide_type: glide_type_view,
        inactive_summary,
    })
}

/// Host-supplied runtime voice snapshot. Every count is optional because a
/// host may be unable to distinguish lifecycle phases (or may not meter voice
/// state at all): `None` is an honest unknown and must never be presented as
/// zero active voices.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct VoiceCountSnapshot {
    pub held: Option<u32>,
    pub releasing: Option<u32>,
    pub stolen: Option<u32>,
}

/// Shared presentation of held, releasing and stolen voice counts against the
/// canonical polyphony limit. `active` is `held + releasing` only when both
/// phases are known; a partially known snapshot presents the unknown phase
/// explicitly and never derives a total. Saturation against the canonical
/// polyphony limit is only asserted when the active total is fully known.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct VoiceCountView {
    pub held: Option<u32>,
    pub releasing: Option<u32>,
    pub stolen: Option<u32>,
    pub active: Option<u32>,
    pub polyphony_limit: u32,
    pub at_polyphony_limit: bool,
    pub fully_known: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: LogicalRect,
}

fn count_text(count: Option<u32>) -> String {
    count.map_or_else(|| "unknown".into(), |count| count.to_string())
}

/// Read-only voice-count presentation for a host snapshot. The canonical
/// polyphony limit comes from the patch's `polyphony` scalar; voice lifecycle
/// counts come only from the host snapshot — they are runtime playback state,
/// never patch data.
pub fn voice_count_view(
    draft: &Draft,
    snapshot: VoiceCountSnapshot,
    bounds: LogicalRect,
) -> Result<VoiceCountView, String> {
    let control =
        ScalarControl::bind(draft, "polyphony").ok_or("Missing Forge control polyphony")?;
    // Integer taper wires are the raw physical value.
    let polyphony_limit = control
        .value()
        .as_u64()
        .ok_or("Missing Forge integer conversion for polyphony")? as u32;
    let active = match (snapshot.held, snapshot.releasing) {
        (Some(held), Some(releasing)) => Some(held + releasing),
        _ => None,
    };
    let fully_known =
        snapshot.held.is_some() && snapshot.releasing.is_some() && snapshot.stolen.is_some();
    let at_polyphony_limit = active.is_some_and(|active| active >= polyphony_limit);
    let text = format!(
        "voices held {} · releasing {} · stolen {} · active {} of {polyphony_limit}{}",
        count_text(snapshot.held),
        count_text(snapshot.releasing),
        count_text(snapshot.stolen),
        count_text(active),
        if at_polyphony_limit {
            " · at limit"
        } else {
            ""
        }
    );
    let accessibility_text = if fully_known {
        format!(
            "{} voices held, {} releasing and {} stolen: {} active of a {} voice polyphony limit{}.",
            snapshot.held.unwrap_or(0),
            snapshot.releasing.unwrap_or(0),
            snapshot.stolen.unwrap_or(0),
            active.unwrap_or(0),
            polyphony_limit,
            if at_polyphony_limit {
                ", at the polyphony limit"
            } else {
                ""
            }
        )
    } else {
        let mut unknown = Vec::new();
        if snapshot.held.is_none() {
            unknown.push("held");
        }
        if snapshot.releasing.is_none() {
            unknown.push("releasing");
        }
        if snapshot.stolen.is_none() {
            unknown.push("stolen");
        }
        format!(
            "Voice counts: held {}, releasing {}, stolen {} of a {} voice polyphony limit. The {} count{} unknown and is not presented as zero.",
            count_text(snapshot.held),
            count_text(snapshot.releasing),
            count_text(snapshot.stolen),
            polyphony_limit,
            unknown.join(" and "),
            if unknown.len() == 1 { " is" } else { "s are" }
        )
    };
    Ok(VoiceCountView {
        held: snapshot.held,
        releasing: snapshot.releasing,
        stolen: snapshot.stolen,
        active,
        polyphony_limit,
        at_polyphony_limit,
        fully_known,
        text,
        accessibility_text,
        bounds,
    })
}
