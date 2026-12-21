//! Host-neutral performance-macro strip contract.
//!
//! The strip exposes the eight patch-owned `macro1..macro8` matrix sources,
//! not the host/preset performance shortcuts in [`super::Mapping`]. Route
//! summaries are static patch topology feedback: direct endpoints describe
//! the macro's isolated contribution before other routes, live `via` signals
//! and the final destination clamp. Coordinates are logical points in the
//! host-independent y-down UI coordinate system, before host scale. Hosts own
//! pixels, rasterization, platform input routing, focus chrome, scrolling,
//! undo and edit publication.

use super::Draft;
use super::control::{LogicalRect, Role, ScalarControl, control_section, rotary_control_caption};
use rizz_dsp::forge::params::V1;
use serde::Serialize;

pub const MACRO_KEYS: [&str; 8] = [
    "macro1", "macro2", "macro3", "macro4", "macro5", "macro6", "macro7", "macro8",
];

/// Minimum logical width before hosts should scroll rather than shrink hit
/// targets further.
pub const MACRO_STRIP_MINIMUM_WIDTH: f32 = 280.;
/// Width below which the strip uses compact item sizing.
pub const MACRO_STRIP_COMPACT_WIDTH: f32 = 560.;
pub const MACRO_STRIP_ITEM_WIDTH_COMPACT: f32 = 136.;
pub const MACRO_STRIP_ITEM_WIDTH_EXPANDED: f32 = 144.;
pub const MACRO_STRIP_ITEM_HEIGHT: f32 = 140.;
pub const MACRO_STRIP_SPACING: f32 = 6.;
pub const MACRO_STRIP_ITEM_SPACING: f32 = 8.;
pub const MACRO_STRIP_CONTROL_WIDTH: f32 = 64.;
pub const MACRO_STRIP_CONTROL_HEIGHT: f32 = 98.;
pub const MACRO_STRIP_DETAIL_Y: f32 = 102.;
pub const MACRO_STRIP_DETAIL_HEIGHT: f32 = 38.;

/// Deterministic responsive item geometry for the eight macro lanes.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MacroStripFrame {
    pub width: f32,
    pub height: f32,
    pub required_height: f32,
    pub compact: bool,
    pub items: Vec<MacroStripItemFrame>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct MacroStripItemFrame {
    pub index: usize,
    pub bounds: LogicalRect,
    pub control_bounds: LogicalRect,
    pub detail_bounds: LogicalRect,
    pub row: usize,
    pub column: usize,
    pub focus_order: usize,
}

pub fn macro_strip_layout(width: f32, height: f32) -> Result<MacroStripFrame, String> {
    if !width.is_finite() || width < MACRO_STRIP_MINIMUM_WIDTH {
        return Err(format!(
            "Forge performance macro strip requires at least {MACRO_STRIP_MINIMUM_WIDTH} logical px width"
        ));
    }
    let compact = width < MACRO_STRIP_COMPACT_WIDTH;
    let item_width = if compact {
        MACRO_STRIP_ITEM_WIDTH_COMPACT
    } else {
        MACRO_STRIP_ITEM_WIDTH_EXPANDED
    };
    let columns = ((width + MACRO_STRIP_ITEM_SPACING) / (item_width + MACRO_STRIP_ITEM_SPACING))
        .floor()
        .max(1.) as usize;
    let rows = MACRO_KEYS.len().div_ceil(columns);
    let required_height =
        rows as f32 * MACRO_STRIP_ITEM_HEIGHT + rows.saturating_sub(1) as f32 * MACRO_STRIP_SPACING;
    if !height.is_finite() || height + f32::EPSILON < required_height {
        return Err(format!(
            "Forge performance macro strip requires at least {required_height} logical px height at this width"
        ));
    }
    let items = MACRO_KEYS
        .iter()
        .enumerate()
        .map(|(index, _)| {
            let row = index / columns;
            let column = index % columns;
            let x = column as f32 * (item_width + MACRO_STRIP_ITEM_SPACING);
            let y = row as f32 * (MACRO_STRIP_ITEM_HEIGHT + MACRO_STRIP_SPACING);
            let bounds = LogicalRect::new(x, y, item_width, MACRO_STRIP_ITEM_HEIGHT);
            let control_bounds = LogicalRect::new(
                x + (item_width - MACRO_STRIP_CONTROL_WIDTH) * 0.5,
                y,
                MACRO_STRIP_CONTROL_WIDTH,
                MACRO_STRIP_CONTROL_HEIGHT,
            );
            let detail_bounds = LogicalRect::new(
                x,
                y + MACRO_STRIP_DETAIL_Y,
                item_width,
                MACRO_STRIP_DETAIL_HEIGHT,
            );
            MacroStripItemFrame {
                index,
                bounds,
                control_bounds,
                detail_bounds,
                row,
                column,
                focus_order: index + 1,
            }
        })
        .collect();
    Ok(MacroStripFrame {
        width,
        height,
        required_height,
        compact,
        items,
    })
}

pub fn macro_strip_required_height(width: f32) -> Result<f32, String> {
    macro_strip_layout(width, 1_000_000.).map(|frame| frame.required_height)
}

/// One direct matrix route whose source is this macro. Endpoint positions are
/// normalized destination positions for the macro's isolated contribution.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MacroRouteView {
    pub slot: u64,
    pub destination: String,
    pub destination_caption: String,
    pub via: Option<String>,
    pub base_depth: f64,
    pub depth: f64,
    pub depth_overridden: bool,
    pub start_normalized: f64,
    pub end_min_normalized: f64,
    pub end_max_normalized: f64,
    pub reversed: bool,
    pub via_scaled: bool,
    pub end_min_unclamped: f64,
    pub end_max_unclamped: f64,
    pub overflows_low: bool,
    pub overflows_high: bool,
    pub overflow_text: Option<String>,
    pub direction_text: String,
    pub summary: String,
    pub compact_summary: String,
    pub help: String,
}

/// One matrix route in which this macro is the `via` scaler. These mappings
/// are intentionally not flattened to scalar endpoints because the result
/// depends on the live primary source.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MacroViaUseView {
    pub slot: u64,
    pub source: String,
    pub destination: String,
    pub depth: f64,
    pub summary: String,
}

/// Host-independent interactive state for one macro lane.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MacroStripItemView {
    pub index: usize,
    pub key: String,
    pub caption: String,
    pub frame_bounds: LogicalRect,
    /// Interactive rotary hit target inside `frame_bounds`.
    pub bounds: LogicalRect,
    /// Read-only destination/range text region. It is not part of the scalar
    /// hit target.
    pub detail_bounds: LogicalRect,
    pub focus_order: usize,
    pub role: Role,
    pub enabled: bool,
    pub normalized: f64,
    pub value_text: String,
    pub keyboard_step: f64,
    pub fine_keyboard_step: f64,
    pub mapped: bool,
    pub unmapped: bool,
    pub state_text: String,
    pub routes: Vec<MacroRouteView>,
    pub via_uses: Vec<MacroViaUseView>,
    /// Direct destinations in deterministic matrix-slot order. A macro routed
    /// to several destinations always summarizes them in this order
    /// regardless of the order the slots were authored or edited.
    pub destination_order: Vec<String>,
    /// Present when the macro directly routes to two or more distinct
    /// destinations: one aggregate line with deterministic order, per-route
    /// direction and any clamp overflow detail.
    pub multi_destination_summary: Option<String>,
    pub summary_lines: Vec<String>,
    pub accessibility_label: String,
    pub accessibility_value: String,
    pub accessibility_help: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MacroStripView {
    pub frame: MacroStripFrame,
    pub items: Vec<MacroStripItemView>,
}

fn destination_caption(key: &str) -> String {
    rotary_control_caption(key)
        .unwrap_or_else(|| key.rsplit('.').next().unwrap_or(key))
        .to_owned()
}

fn normalized_text(x: f64) -> String {
    format!("{x:.2}")
}

fn compact_destination_label(key: &str) -> &'static str {
    match key {
        "filter1.cutoff" => "F1 Cut",
        "filter2.cutoff" => "F2 Cut",
        "osc1.pos" => "O1 Pos",
        "osc2.pos" => "O2 Pos",
        "osc1.level" => "O1 Lev",
        "osc2.level" => "O2 Lev",
        "glide.time" => "Glide",
        _ => "Destination",
    }
}

fn route_view(
    draft: &Draft,
    route: super::modulation::RouteFeedback<'_>,
) -> Option<MacroRouteView> {
    let descriptor = V1::get(route.destination)?;
    let base = super::control::position(descriptor, &draft.value(route.destination)?)?;
    let start = base;
    let (raw_min, raw_max, via_scaled) = match route.via {
        Some(via) => {
            let (via_lo, via_hi) = draft.modulation_source_range(via)?;
            let a = base + route.depth * via_lo;
            let b = base + route.depth * via_hi;
            (a.min(b), a.max(b), true)
        }
        None => {
            let end = base + route.depth;
            (end, end, false)
        }
    };
    // Displayed endpoints are the final canonical clamp positions; the
    // unclamped isolated contribution and the overflow direction/amount are
    // disclosed separately instead of hiding the clamp inside the endpoints.
    let end_min = raw_min.clamp(0., 1.);
    let end_max = raw_max.clamp(0., 1.);
    let overflows_low = raw_min < 0.;
    let overflows_high = raw_max > 1.;
    let overflow_text = match (overflows_low, overflows_high) {
        (true, true) => Some(format!(
            "overflows both directions · {} below 0.00 · {} above 1.00",
            normalized_text(-raw_min),
            normalized_text(raw_max - 1.)
        )),
        (true, false) => Some(format!(
            "overflows low · {} below 0.00",
            normalized_text(-raw_min)
        )),
        (false, true) => Some(format!(
            "overflows high · {} above 1.00",
            normalized_text(raw_max - 1.)
        )),
        (false, false) => None,
    };
    let direction_text = if route.depth < 0. {
        "reversed".to_owned()
    } else if route.depth > 0. {
        "forward".to_owned()
    } else {
        "inert".to_owned()
    };
    let caption = destination_caption(route.destination);
    let endpoint = if (end_max - end_min).abs() < 1e-9 {
        format!("{}→{}", normalized_text(start), normalized_text(end_min))
    } else {
        format!(
            "{}→{}–{}",
            normalized_text(start),
            normalized_text(end_min),
            normalized_text(end_max)
        )
    };
    let via_text = route
        .via
        .map(|via| format!(" via {via}"))
        .unwrap_or_default();
    let destination_label = format!("{caption} · {}", route.destination);
    let summary = format!(
        "{destination_label} {:+.2} · {endpoint}{via_text}",
        route.depth
    );
    let compact_summary = format!(
        "{} {:+.2} · {endpoint}",
        compact_destination_label(route.destination),
        route.depth
    );
    let overflow_clause = overflow_text
        .as_ref()
        .map(|text| format!(" The isolated contribution {text} before the final clamp."))
        .unwrap_or_default();
    let help = format!(
        "Matrix slot {} routes this macro to {}. Signed normalized depth is {:+.2} ({direction_text} direction); isolated macro endpoints are {}. Other routes, live via signals and final destination clamping can move the resulting value.{overflow_clause}",
        route.slot, route.destination, route.depth, endpoint
    );
    Some(MacroRouteView {
        slot: route.slot,
        destination: route.destination.to_owned(),
        destination_caption: caption,
        via: route.via.map(str::to_owned),
        base_depth: route.base_depth,
        depth: route.depth,
        depth_overridden: route.depth_overridden,
        start_normalized: start,
        end_min_normalized: end_min,
        end_max_normalized: end_max,
        reversed: route.depth < 0.,
        via_scaled,
        end_min_unclamped: raw_min,
        end_max_unclamped: raw_max,
        overflows_low,
        overflows_high,
        overflow_text,
        direction_text,
        summary,
        compact_summary,
        help,
    })
}

fn via_use_view(route: super::modulation::RouteFeedback<'_>) -> MacroViaUseView {
    let caption = destination_caption(route.destination);
    MacroViaUseView {
        slot: route.slot,
        source: route.source.to_owned(),
        destination: route.destination.to_owned(),
        depth: route.depth,
        summary: format!(
            "scales {} → {caption} · {} ({:+.2})",
            route.source, route.destination, route.depth
        ),
    }
}

fn macro_item_view(
    draft: &Draft,
    index: usize,
    key: &str,
    frame: MacroStripItemFrame,
) -> Option<MacroStripItemView> {
    let control = ScalarControl::bind(draft, key)?;
    let routes = draft
        .routes_from(key)
        .into_iter()
        .filter_map(|route| route_view(draft, route))
        .collect::<Vec<_>>();
    let via_uses = draft
        .routes_via(key)
        .into_iter()
        .map(via_use_view)
        .collect::<Vec<_>>();
    let mapped = !routes.is_empty() || !via_uses.is_empty();
    let state_text = if !mapped {
        "Unmapped".to_owned()
    } else {
        let mut parts = Vec::new();
        if !routes.is_empty() {
            parts.push(format!(
                "{} direct route{}",
                routes.len(),
                if routes.len() == 1 { "" } else { "s" }
            ));
        }
        if !via_uses.is_empty() {
            parts.push(format!(
                "{} via use{}",
                via_uses.len(),
                if via_uses.len() == 1 { "" } else { "s" }
            ));
        }
        parts.join(" · ")
    };
    let mut summary_lines = routes
        .iter()
        .map(|route| route.summary.clone())
        .collect::<Vec<_>>();
    summary_lines.extend(via_uses.iter().map(|route| route.summary.clone()));
    // `draft.routes_from` yields routes in ascending matrix-slot order, so
    // both the destination order and the aggregate line are deterministic
    // independent of authoring order.
    let destination_order = routes
        .iter()
        .map(|route| route.destination.clone())
        .collect::<Vec<_>>();
    let distinct_destinations = destination_order
        .iter()
        .collect::<std::collections::BTreeSet<_>>()
        .len();
    let multi_destination_summary = (distinct_destinations >= 2).then(|| {
        let parts = routes
            .iter()
            .map(|route| {
                let mut part = format!(
                    "{} {} (slot {})",
                    route.destination, route.direction_text, route.slot
                );
                if let Some(overflow) = &route.overflow_text {
                    part.push_str(&format!(" · {overflow}"));
                }
                part
            })
            .collect::<Vec<_>>();
        format!(
            "{} routes to {} destinations in slot order: {}",
            routes.len(),
            distinct_destinations,
            parts.join(" · ")
        )
    });
    let caption = format!("Macro {}", index + 1);
    let accessibility_label = control.accessibility_label(&caption);
    let mapping_help = if mapped {
        let details = summary_lines.join("; ");
        let multi = multi_destination_summary
            .as_ref()
            .map(|line| format!(" Multi-destination summary: {line}."))
            .unwrap_or_default();
        format!(
            "{}. Endpoints are normalized positions for this macro's isolated contribution; other routes, live via signals and final destination clamping can move the resulting value.{multi}",
            details
        )
    } else {
        "Unmapped: no matrix route currently uses this macro as a source or via scaler. Editing it prepares patch state but has no audible destination until the host or user adds a route.".to_owned()
    };
    let accessibility_help = format!("{} {mapping_help}", control.accessibility_help());
    Some(MacroStripItemView {
        index,
        key: key.to_owned(),
        caption,
        frame_bounds: frame.bounds,
        bounds: frame.control_bounds,
        detail_bounds: frame.detail_bounds,
        focus_order: frame.focus_order,
        role: control.role(),
        enabled: true,
        normalized: control.normalized(),
        value_text: control.readout(),
        keyboard_step: control.normalized_step(),
        fine_keyboard_step: control.normalized_step() * super::control::FINE_STEP_RATIO,
        mapped,
        unmapped: !mapped,
        state_text,
        routes,
        via_uses,
        destination_order,
        multi_destination_summary,
        summary_lines,
        accessibility_label,
        accessibility_value: control.readout(),
        accessibility_help,
    })
}

pub fn macro_strip_view(draft: &Draft, width: f32, height: f32) -> Result<MacroStripView, String> {
    let frame = macro_strip_layout(width, height)?;
    let items = frame
        .items
        .iter()
        .zip(MACRO_KEYS)
        .filter_map(|(item_frame, key)| macro_item_view(draft, item_frame.index, key, *item_frame))
        .collect::<Vec<_>>();
    if items.len() != MACRO_KEYS.len() {
        return Err(
            "Forge performance macro strip requires valid macro1..macro8 patch state".into(),
        );
    }
    Ok(MacroStripView { frame, items })
}

/// Reject layouts whose rotary hit targets or detail rows overlap. This is a
/// geometric predicate only; hosts still own clipping and rasterization.
pub fn macro_strip_hit_geometry_valid(view: &MacroStripView) -> bool {
    view.items.iter().all(|item| {
        let frame = item.frame_bounds;
        let control = item.bounds;
        let detail = item.detail_bounds;
        control.x >= frame.x
            && control.y >= frame.y
            && control.right() <= frame.right() + f32::EPSILON
            && control.bottom() <= frame.bottom() + f32::EPSILON
            && detail.x >= frame.x
            && detail.y >= frame.y
            && detail.right() <= frame.right() + f32::EPSILON
            && detail.bottom() <= frame.bottom() + f32::EPSILON
            && control.bottom() <= detail.y + f32::EPSILON
    }) && view.items.iter().enumerate().all(|(index, item)| {
        view.items.iter().skip(index + 1).all(|other| {
            item.frame_bounds.right() <= other.frame_bounds.x + f32::EPSILON
                || other.frame_bounds.right() <= item.frame_bounds.x + f32::EPSILON
                || item.frame_bounds.bottom() <= other.frame_bounds.y + f32::EPSILON
                || other.frame_bounds.bottom() <= item.frame_bounds.y + f32::EPSILON
        })
    })
}

/// Semantic keyboard order is macro1 through macro8, independent of the
/// responsive row/column layout.
pub fn macro_strip_focus_order_valid(view: &MacroStripView) -> bool {
    view.items
        .iter()
        .enumerate()
        .all(|(index, item)| item.focus_order == index + 1 && item.key == MACRO_KEYS[index])
        && control_section("macro1") == Some(super::control::ControlSection::Macros)
}
