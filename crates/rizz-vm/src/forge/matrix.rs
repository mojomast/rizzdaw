//! Host-neutral modulation-matrix section contract.
//!
//! Layout values are y-down logical points before host scale. Hosts own
//! pixels, rasterization, input routing, focus chrome, undo publication and
//! parameter IDs; this contract owns canonical route choices, depth state,
//! labels, geometry and focus order for the shared matrix surface.

use super::Draft;
use super::control::{
    LogicalRect, ROTARY_CONTROL_COMPACT_SIZE, ROTARY_CONTROL_EXPANDED_SIZE, Role, ScalarControl,
    readout,
};
use super::modulation::{
    ModulationRangePolarity, RouteField, SOURCES, destinations,
    modulation_depth_accessibility_text, modulation_depth_display_text,
    modulation_depth_signed_text, modulation_depth_spoken_text,
};
use rizz_dsp::forge::params::V1;
use serde::Serialize;
use serde_json::{Value, json};

pub const MATRIX_SECTION_MINIMUM_WIDTH: f32 = 280.;
pub const MATRIX_SECTION_COMPACT_WIDTH: f32 = 620.;
pub const MATRIX_SECTION_TITLE_HEIGHT: f32 = 18.;
pub const MATRIX_SECTION_STATUS_HEIGHT: f32 = 18.;
pub const MATRIX_SECTION_CHOICE_HEIGHT: f32 = 28.;
pub const MATRIX_SECTION_BUTTON_HEIGHT: f32 = 24.;
pub const MATRIX_SECTION_SLOT_WIDTH: f32 = 28.;
pub const MATRIX_SECTION_SPACING: f32 = 6.;
pub const MATRIX_SECTION_CONTROL_SPACING: f32 = 8.;
pub const MATRIX_SECTION_MAX_ROWS: usize = 16;
pub const MATRIX_VIA_NONE_VALUE: &str = "none";

fn depth_size(compact: bool) -> super::embedding::LogicalSize {
    if compact {
        ROTARY_CONTROL_COMPACT_SIZE
    } else {
        ROTARY_CONTROL_EXPANDED_SIZE
    }
}

/// Logical height of one matrix row. Compact rows place choices on two lines
/// and the depth control below them; expanded rows use one horizontal row.
pub fn matrix_row_height(compact: bool) -> f32 {
    if compact {
        MATRIX_SECTION_CHOICE_HEIGHT * 2.
            + MATRIX_SECTION_CONTROL_SPACING * 2.
            + depth_size(true).height
    } else {
        depth_size(false).height
    }
}

/// Required logical height for the matrix section. Hosts may place this full
/// logical height inside their own scrolling viewport; hit targets are not
/// shrunk below the contracted size.
pub fn matrix_section_required_height(compact: bool, row_count: usize, can_add: bool) -> f32 {
    let rows = row_count as f32 * matrix_row_height(compact)
        + row_count.saturating_sub(1) as f32 * MATRIX_SECTION_SPACING;
    let add = if can_add {
        MATRIX_SECTION_SPACING + MATRIX_SECTION_BUTTON_HEIGHT
    } else {
        0.
    };
    MATRIX_SECTION_TITLE_HEIGHT
        + MATRIX_SECTION_SPACING
        + MATRIX_SECTION_STATUS_HEIGHT
        + MATRIX_SECTION_SPACING
        + rows
        + add
}

/// Deterministic logical geometry for one occupied matrix row.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct MatrixRouteFrame {
    pub bounds: LogicalRect,
    pub slot_bounds: LogicalRect,
    pub source_bounds: LogicalRect,
    pub via_bounds: LogicalRect,
    pub destination_bounds: LogicalRect,
    pub depth_bounds: LogicalRect,
    pub depth_detail_bounds: LogicalRect,
    pub remove_bounds: LogicalRect,
}

/// Deterministic logical geometry for the matrix section. Coordinates are
/// relative to the section origin, y-down, before host scale.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MatrixSectionFrame {
    pub width: f32,
    pub height: f32,
    pub required_height: f32,
    pub compact: bool,
    pub title_bounds: LogicalRect,
    pub status_bounds: LogicalRect,
    pub rows: Vec<MatrixRouteFrame>,
    pub add_bounds: Option<LogicalRect>,
}

fn compact_route_frame(x: f32, y: f32, width: f32) -> MatrixRouteFrame {
    let depth = depth_size(true);
    let height = matrix_row_height(true);
    let choice_y = y + MATRIX_SECTION_CHOICE_HEIGHT + MATRIX_SECTION_CONTROL_SPACING;
    let choice_x = x + MATRIX_SECTION_SLOT_WIDTH + MATRIX_SECTION_CONTROL_SPACING;
    let choice_width =
        (width - MATRIX_SECTION_SLOT_WIDTH - MATRIX_SECTION_CONTROL_SPACING * 2.).max(0.) / 2.;
    let depth_y = choice_y + MATRIX_SECTION_CHOICE_HEIGHT + MATRIX_SECTION_CONTROL_SPACING;
    MatrixRouteFrame {
        bounds: LogicalRect::new(x, y, width, height),
        slot_bounds: LogicalRect::new(x, y + 4., MATRIX_SECTION_SLOT_WIDTH, 18.),
        source_bounds: LogicalRect::new(
            choice_x,
            y,
            width - MATRIX_SECTION_SLOT_WIDTH - MATRIX_SECTION_CONTROL_SPACING,
            MATRIX_SECTION_CHOICE_HEIGHT,
        ),
        via_bounds: LogicalRect::new(
            choice_x,
            choice_y,
            choice_width,
            MATRIX_SECTION_CHOICE_HEIGHT,
        ),
        destination_bounds: LogicalRect::new(
            choice_x + choice_width + MATRIX_SECTION_CONTROL_SPACING,
            choice_y,
            choice_width,
            MATRIX_SECTION_CHOICE_HEIGHT,
        ),
        depth_bounds: LogicalRect::new(x, depth_y, depth.width, depth.height),
        depth_detail_bounds: LogicalRect::new(
            x + depth.width + MATRIX_SECTION_CONTROL_SPACING,
            depth_y,
            (width - depth.width - 96. - MATRIX_SECTION_CONTROL_SPACING * 2.).max(0.),
            depth.height,
        ),
        remove_bounds: LogicalRect::new(
            x + width - 96.,
            depth_y + (depth.height - MATRIX_SECTION_BUTTON_HEIGHT) * 0.5,
            96.,
            MATRIX_SECTION_BUTTON_HEIGHT,
        ),
    }
}

fn expanded_route_frame(x: f32, y: f32, width: f32) -> MatrixRouteFrame {
    let depth = depth_size(false);
    let height = matrix_row_height(false);
    let remove_width = 96.;
    let remove_x = x + width - remove_width;
    let detail_width = 104.;
    let detail_x = remove_x - MATRIX_SECTION_CONTROL_SPACING - detail_width;
    let depth_x = detail_x - MATRIX_SECTION_CONTROL_SPACING - depth.width;
    let choice_x = x + MATRIX_SECTION_SLOT_WIDTH + MATRIX_SECTION_CONTROL_SPACING;
    let choice_end = depth_x - MATRIX_SECTION_CONTROL_SPACING;
    let available = (choice_end - choice_x - MATRIX_SECTION_CONTROL_SPACING * 2.).max(0.);
    let source_width = (available * 0.30).floor();
    let via_width = (available * 0.26).floor();
    let destination_width = (available - source_width - via_width).max(0.);
    let choice_y = y + MATRIX_SECTION_CONTROL_SPACING;
    MatrixRouteFrame {
        bounds: LogicalRect::new(x, y, width, height),
        slot_bounds: LogicalRect::new(x, choice_y, MATRIX_SECTION_SLOT_WIDTH, 18.),
        source_bounds: LogicalRect::new(
            choice_x,
            choice_y,
            source_width,
            MATRIX_SECTION_CHOICE_HEIGHT,
        ),
        via_bounds: LogicalRect::new(
            choice_x + source_width + MATRIX_SECTION_CONTROL_SPACING,
            choice_y,
            via_width,
            MATRIX_SECTION_CHOICE_HEIGHT,
        ),
        destination_bounds: LogicalRect::new(
            choice_x + source_width + via_width + MATRIX_SECTION_CONTROL_SPACING * 2.,
            choice_y,
            destination_width,
            MATRIX_SECTION_CHOICE_HEIGHT,
        ),
        depth_bounds: LogicalRect::new(depth_x, y, depth.width, depth.height),
        depth_detail_bounds: LogicalRect::new(detail_x, y, detail_width, depth.height),
        remove_bounds: LogicalRect::new(
            remove_x,
            y + (height - MATRIX_SECTION_BUTTON_HEIGHT) * 0.5,
            remove_width,
            MATRIX_SECTION_BUTTON_HEIGHT,
        ),
    }
}

/// Validate compact or expanded matrix geometry. Widths under 280 logical
/// points and heights below the required height are rejected so hosts scroll
/// or allocate room rather than shrinking hit targets silently.
pub fn matrix_section_frame(
    width: f32,
    height: f32,
    row_count: usize,
    can_add: bool,
) -> Result<MatrixSectionFrame, String> {
    if !width.is_finite() || !height.is_finite() {
        return Err("Forge matrix geometry must be finite".into());
    }
    if row_count > MATRIX_SECTION_MAX_ROWS {
        return Err("Forge matrix has at most 16 routes".into());
    }
    if row_count == MATRIX_SECTION_MAX_ROWS && can_add {
        return Err("Forge matrix add geometry is unavailable when full".into());
    }
    if width < MATRIX_SECTION_MINIMUM_WIDTH {
        return Err(format!(
            "Forge matrix width must be at least {MATRIX_SECTION_MINIMUM_WIDTH} logical points"
        ));
    }
    let compact = width < MATRIX_SECTION_COMPACT_WIDTH;
    let required_height = matrix_section_required_height(compact, row_count, can_add);
    if height < required_height {
        return Err(format!(
            "Forge matrix height must be at least {required_height} logical points"
        ));
    }
    let title_bounds = LogicalRect::new(0., 0., width, MATRIX_SECTION_TITLE_HEIGHT);
    let status_y = title_bounds.bottom() + MATRIX_SECTION_SPACING;
    let status_bounds = LogicalRect::new(0., status_y, width, MATRIX_SECTION_STATUS_HEIGHT);
    let row_height = matrix_row_height(compact);
    let first_row_y = status_bounds.bottom() + MATRIX_SECTION_SPACING;
    let rows = (0..row_count)
        .map(|index| {
            let y = first_row_y + index as f32 * (row_height + MATRIX_SECTION_SPACING);
            if compact {
                compact_route_frame(0., y, width)
            } else {
                expanded_route_frame(0., y, width)
            }
        })
        .collect();
    let after_rows = first_row_y
        + row_count as f32 * row_height
        + row_count.saturating_sub(1) as f32 * MATRIX_SECTION_SPACING;
    let add_bounds = can_add.then(|| {
        LogicalRect::new(
            0.,
            after_rows + MATRIX_SECTION_SPACING,
            96.,
            MATRIX_SECTION_BUTTON_HEIGHT,
        )
    });
    Ok(MatrixSectionFrame {
        width,
        height,
        required_height,
        compact,
        title_bounds,
        status_bounds,
        rows,
        add_bounds,
    })
}

/// One canonical option in a matrix route choice. `wire` is the exact patch
/// field representation; for the optional via field, null means omit `via`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MatrixChoiceOptionView {
    pub value: String,
    pub label: String,
    pub wire: Value,
    pub selected: bool,
    pub enabled: bool,
}

/// Canonical matrix source, via or destination choice lane. Values are patch
/// identifiers or canonical destination keys, never host parameter IDs.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MatrixChoiceView {
    pub field: RouteField,
    pub caption: String,
    pub value: String,
    pub choices: Vec<MatrixChoiceOptionView>,
    pub role: Role,
    pub keyboard_step: f64,
    pub accessibility_label: String,
    pub accessibility_value: String,
    pub accessibility_help: String,
    pub bounds: LogicalRect,
    pub focus_order: usize,
}

/// Static per-route modulation range presentation. Values are derived from
/// the accepted effective route depth, canonical source/via ranges and the
/// destination descriptor's normalized taper domain. They are worst-case
/// bounds before the destination clamp, not live playback or automation output.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MatrixModulationRangeView {
    pub source: String,
    pub via: Option<String>,
    pub destination_key: String,
    pub effective_depth: f64,
    pub base_normalized: f64,
    pub low_normalized: f64,
    pub high_normalized: f64,
    pub amount_low: f64,
    pub amount_high: f64,
    pub down: f64,
    pub up: f64,
    pub base_text: String,
    pub low_text: String,
    pub high_text: String,
    pub low_clipped: bool,
    pub high_clipped: bool,
    pub polarity: ModulationRangePolarity,
    pub inverted: bool,
    pub display_text: String,
    pub direction_display_text: String,
    pub clipping_display_text: String,
    pub accessibility_text: String,
}

fn compact_range_endpoint(text: &str) -> String {
    text.replace(" kHz", "kHz")
        .replace(" Hz", "Hz")
        .replace(" ms", "ms")
        .replace(" s", "s")
}

fn matrix_modulation_range(
    draft: &Draft,
    source: &str,
    via: Option<&str>,
    destination: &str,
    effective_depth: f64,
) -> Result<MatrixModulationRangeView, String> {
    let travel = draft
        .route_modulation_travel(source, via, destination, effective_depth)
        .ok_or_else(|| format!("Forge modulation range is unavailable for {destination}"))?;
    let descriptor = V1::get(destination)
        .ok_or_else(|| format!("Forge modulation destination {destination} is unavailable"))?;
    let base_text = readout(descriptor, &json!(travel.base));
    let low_text = readout(descriptor, &json!(travel.low));
    let high_text = readout(descriptor, &json!(travel.high));
    let low_clipped = travel.base + travel.down < 0.;
    let high_clipped = travel.base + travel.up > 1.;
    let display_text = format!(
        "{}–{}",
        compact_range_endpoint(&low_text),
        compact_range_endpoint(&high_text)
    );
    let mut direction_display_text = travel.polarity.text().to_owned();
    if travel.inverted {
        direction_display_text.push_str(" inverted");
    }
    if effective_depth == 0. {
        direction_display_text.push_str(" zero depth");
    }
    let clipping_display_text = match (low_clipped, high_clipped) {
        (true, true) => "lower+upper clipped",
        (true, false) => "lower clipped",
        (false, true) => "upper clipped",
        (false, false) => "extents unclipped",
    }
    .to_owned();
    let lower = if low_clipped {
        "lower extent is clipped at the destination minimum"
    } else {
        "lower extent is not clipped"
    };
    let upper = if high_clipped {
        "upper extent is clipped at the destination maximum"
    } else {
        "upper extent is not clipped"
    };
    let direction = if travel.inverted {
        "The negative depth inverts modulation direction."
    } else if effective_depth == 0. {
        "Zero depth produces no modulation travel."
    } else {
        "The positive depth is not inverted."
    };
    let accessibility_text = format!(
        "Static {} modulation range for {}: {} to {} around patch base {}, using accepted effective depth {}. The {}. The {}. {} This is a per-route worst-case bound from canonical source and via ranges before the destination clamp, not live playback; host automation and current source or via values can narrow or shift actual modulation.",
        travel.polarity.text(),
        destination,
        low_text,
        high_text,
        base_text,
        modulation_depth_spoken_text(effective_depth),
        lower,
        upper,
        direction,
    );
    Ok(MatrixModulationRangeView {
        source: source.into(),
        via: via.map(str::to_owned),
        destination_key: destination.into(),
        effective_depth,
        base_normalized: travel.base,
        low_normalized: travel.low,
        high_normalized: travel.high,
        amount_low: travel.amount_low,
        amount_high: travel.amount_high,
        down: travel.down,
        up: travel.up,
        base_text,
        low_text,
        high_text,
        low_clipped,
        high_clipped,
        polarity: travel.polarity,
        inverted: travel.inverted,
        display_text,
        direction_display_text,
        clipping_display_text,
        accessibility_text,
    })
}

/// Editable bipolar route-depth scalar. Exact entry remains canonical
/// physical-unit `ScalarTransaction` input; hosts must not duplicate parsing.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MatrixDepthView {
    pub key: String,
    pub caption: String,
    pub value_text: String,
    pub preset_depth_text: String,
    pub effective_depth_text: String,
    pub display_text: String,
    pub effective_line_text: String,
    pub preset_line_text: String,
    pub physical_value: f64,
    pub base_depth: f64,
    pub depth_overridden: bool,
    pub unit: String,
    pub normalized: f64,
    pub keyboard_step: f64,
    pub keyboard_fine_step: f64,
    pub role: Role,
    pub accessibility_label: String,
    pub accessibility_value: String,
    pub accessibility_help: String,
    pub range: MatrixModulationRangeView,
    pub bounds: LogicalRect,
    pub focus_order: usize,
}

/// Canonical matrix button action. Hosts route add/remove through
/// `Draft::set_route_present`; removal also clears that slot's depth override.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum MatrixButtonAction {
    AddRoute,
    RemoveRoute,
}

/// Matrix add/remove button view.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MatrixButtonView {
    pub action: MatrixButtonAction,
    pub slot: u64,
    pub label: String,
    pub enabled: bool,
    pub accessibility_label: String,
    pub accessibility_help: String,
    pub bounds: LogicalRect,
    pub focus_order: usize,
}

/// One occupied matrix route row in canonical slot order.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MatrixRouteRowView {
    pub slot: u64,
    pub source_value: String,
    pub via_value: Option<String>,
    pub destination_value: String,
    pub base_depth: f64,
    pub depth_overridden: bool,
    pub bounds: LogicalRect,
    pub source: MatrixChoiceView,
    pub via: MatrixChoiceView,
    pub destination: MatrixChoiceView,
    pub depth: MatrixDepthView,
    pub depth_detail_bounds: LogicalRect,
    pub remove: MatrixButtonView,
}

/// Complete host-neutral cohesive modulation-matrix section. Focus order is
/// row-major in matrix-slot order: source, via, destination, depth and remove
/// for each row, then Add route. Read-only status text is not a keyboard stop.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MatrixSectionView {
    pub title: String,
    pub frame: MatrixSectionFrame,
    pub status_text: String,
    pub accessibility_status: String,
    pub row_count: usize,
    pub full: bool,
    pub rows: Vec<MatrixRouteRowView>,
    pub add_route: Option<MatrixButtonView>,
}

fn matrix_choice(
    slot: u64,
    field: RouteField,
    current: Option<&str>,
    bounds: LogicalRect,
    focus_order: usize,
) -> Result<MatrixChoiceView, String> {
    let (caption, values, none_first): (&str, Vec<&'static str>, bool) = match field {
        RouteField::Source => ("Source", SOURCES.to_vec(), false),
        RouteField::Via => ("Via", SOURCES.to_vec(), true),
        RouteField::Destination => (
            "Destination",
            destinations()
                .iter()
                .map(|descriptor| descriptor.key)
                .collect(),
            false,
        ),
    };
    let current_value = if none_first && current.is_none() {
        MATRIX_VIA_NONE_VALUE.to_owned()
    } else {
        current
            .ok_or_else(|| format!("Matrix slot {slot} is missing {}", field_key(field)))?
            .to_owned()
    };
    let mut choices = Vec::new();
    if none_first {
        choices.push(MatrixChoiceOptionView {
            value: MATRIX_VIA_NONE_VALUE.into(),
            label: "None".into(),
            wire: Value::Null,
            selected: current.is_none(),
            enabled: true,
        });
    }
    choices.extend(values.iter().map(|value| MatrixChoiceOptionView {
        value: (*value).into(),
        label: (*value).into(),
        wire: Value::String((*value).into()),
        selected: current == Some(*value),
        enabled: true,
    }));
    let count = choices.len();
    let keyboard_step = if count <= 1 {
        1.
    } else {
        1. / (count - 1) as f64
    };
    let depth_help =
        V1::get(&format!("matrix.{slot}.depth")).map_or("", |descriptor| descriptor.help);
    let help = match field {
        RouteField::Source => format!("{depth_help} Source selects the modulation signal."),
        RouteField::Via => {
            format!("{depth_help} Via optionally scales modulation by a second signal.")
        }
        RouteField::Destination => current
            .and_then(V1::get)
            .map_or("Destination selects the control to modulate.", |d| d.help)
            .to_owned(),
    };
    Ok(MatrixChoiceView {
        field,
        caption: caption.into(),
        value: current_value.clone(),
        choices,
        role: Role::Choice,
        keyboard_step,
        accessibility_label: format!("Matrix slot {slot} · {caption}"),
        accessibility_value: current_value,
        accessibility_help: help,
        bounds,
        focus_order,
    })
}

fn field_key(field: RouteField) -> &'static str {
    match field {
        RouteField::Source => "source",
        RouteField::Via => "via",
        RouteField::Destination => "dest",
    }
}

struct MatrixDepthInput<'a> {
    slot: u64,
    source: &'a str,
    via: Option<&'a str>,
    destination: &'a str,
    base_depth: f64,
}

fn matrix_depth(
    draft: &Draft,
    input: MatrixDepthInput<'_>,
    bounds: LogicalRect,
    focus_order: usize,
) -> Result<MatrixDepthView, String> {
    let MatrixDepthInput {
        slot,
        source,
        via,
        destination,
        base_depth,
    } = input;
    let key = format!("matrix.{slot}.depth");
    let control = ScalarControl::bind(draft, &key)
        .ok_or_else(|| format!("Missing Forge matrix depth control {key}"))?;
    let depth_overridden = draft.patch()["set"].get(&key).is_some();
    let keyboard_step = control.normalized_step();
    let physical_value = control
        .plain()
        .ok_or("Forge matrix depth scalar is unavailable")?;
    let range = matrix_modulation_range(draft, source, via, destination, physical_value)?;
    let preset_depth_text = modulation_depth_signed_text(base_depth);
    let effective_depth_text = modulation_depth_signed_text(physical_value);
    let display_text = modulation_depth_display_text(base_depth, physical_value, depth_overridden);
    let effective_line_text = format!("effective {effective_depth_text}");
    let preset_line_text = if depth_overridden {
        format!("preset {preset_depth_text}")
    } else {
        "same as preset".into()
    };
    let accessibility_value =
        modulation_depth_accessibility_text(base_depth, physical_value, depth_overridden);
    let mut accessibility_help = control.accessibility_help().to_owned();
    accessibility_help.push_str(if depth_overridden {
        " This override replaces the preset depth when evaluating the route."
    } else {
        " The effective depth currently matches the preset depth until edited."
    });
    Ok(MatrixDepthView {
        key,
        caption: "Depth".into(),
        value_text: control.readout(),
        preset_depth_text,
        effective_depth_text,
        display_text,
        effective_line_text,
        preset_line_text,
        physical_value,
        base_depth,
        depth_overridden,
        unit: control.descriptor().unit.into(),
        normalized: control.normalized(),
        keyboard_step,
        keyboard_fine_step: keyboard_step * super::control::FINE_STEP_RATIO,
        role: control.role(),
        accessibility_label: format!("Matrix slot {slot} · Depth"),
        accessibility_value,
        accessibility_help,
        range,
        bounds,
        focus_order,
    })
}

fn button(
    action: MatrixButtonAction,
    slot: u64,
    bounds: LogicalRect,
    focus_order: usize,
) -> MatrixButtonView {
    let (label, detail) = match action {
        MatrixButtonAction::AddRoute => (
            "Add route",
            "Start a modulation route at zero depth in this matrix slot.",
        ),
        MatrixButtonAction::RemoveRoute => (
            "Remove route",
            "Clear this modulation route and its depth override.",
        ),
    };
    let depth_help =
        V1::get(&format!("matrix.{slot}.depth")).map_or("", |descriptor| descriptor.help);
    MatrixButtonView {
        action,
        slot,
        label: label.into(),
        enabled: true,
        accessibility_label: format!("Matrix slot {slot} · {label}"),
        accessibility_help: format!("{depth_help} {detail}"),
        bounds,
        focus_order,
    }
}

/// Construct the cohesive modulation-matrix section from live canonical
/// draft state. Routes are presented in matrix-slot order.
pub fn matrix_section_view(
    draft: &Draft,
    width: f32,
    height: f32,
) -> Result<MatrixSectionView, String> {
    let mut routes = draft.routes().to_vec();
    routes.sort_by_key(|route| route["slot"].as_u64().unwrap_or(u64::MAX));
    let row_count = routes.len();
    let add_slot = draft.first_free_route_slot();
    let frame = matrix_section_frame(width, height, row_count, add_slot.is_some())?;
    let mut rows = Vec::with_capacity(row_count);
    for (index, route) in routes.iter().enumerate() {
        let slot = route["slot"]
            .as_u64()
            .ok_or("Forge matrix route slot is unavailable")?;
        let row_frame = frame
            .rows
            .get(index)
            .copied()
            .ok_or("Forge matrix row geometry is unavailable")?;
        let base = index * 5 + 1;
        let source = route["source"].as_str();
        let via = route["via"].as_str();
        let destination = route["dest"].as_str();
        let base_depth = route["depth"].as_f64().unwrap_or_default();
        rows.push(MatrixRouteRowView {
            slot,
            source_value: source.unwrap_or_default().into(),
            via_value: via.map(str::to_owned),
            destination_value: destination.unwrap_or_default().into(),
            base_depth,
            depth_overridden: draft.patch()["set"]
                .get(format!("matrix.{slot}.depth"))
                .is_some(),
            bounds: row_frame.bounds,
            source: matrix_choice(
                slot,
                RouteField::Source,
                source,
                row_frame.source_bounds,
                base,
            )?,
            via: matrix_choice(slot, RouteField::Via, via, row_frame.via_bounds, base + 1)?,
            destination: matrix_choice(
                slot,
                RouteField::Destination,
                destination,
                row_frame.destination_bounds,
                base + 2,
            )?,
            depth: matrix_depth(
                draft,
                MatrixDepthInput {
                    slot,
                    source: source.ok_or("Forge matrix route source is unavailable")?,
                    via,
                    destination: destination
                        .ok_or("Forge matrix route destination is unavailable")?,
                    base_depth,
                },
                row_frame.depth_bounds,
                base + 3,
            )?,
            depth_detail_bounds: row_frame.depth_detail_bounds,
            remove: button(
                MatrixButtonAction::RemoveRoute,
                slot,
                row_frame.remove_bounds,
                base + 4,
            ),
        });
    }
    let full = row_count == MATRIX_SECTION_MAX_ROWS;
    let add_bounds = frame.add_bounds;
    let status_text = if row_count == 0 {
        "No modulation routes · 16 slots available".into()
    } else if full {
        "16 of 16 modulation routes · matrix full".into()
    } else {
        format!(
            "{} of 16 modulation routes · {} slots available",
            row_count,
            MATRIX_SECTION_MAX_ROWS - row_count
        )
    };
    Ok(MatrixSectionView {
        title: "Modulation matrix".into(),
        frame,
        accessibility_status: status_text.clone(),
        status_text,
        row_count,
        full,
        rows,
        add_route: add_slot.zip(add_bounds).map(|(slot, bounds)| {
            button(
                MatrixButtonAction::AddRoute,
                slot,
                bounds,
                row_count * 5 + 1,
            )
        }),
    })
}
