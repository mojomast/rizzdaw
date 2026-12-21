//! Host-neutral destination inspection and focus-recovery contracts for the
//! modulation matrix.
//!
//! Inspection is read-only evidence over the live draft. Hosts own pixels,
//! scrolling, native focus objects and activation input; these contracts own
//! canonical grouping, original-row jump targets and deterministic focus
//! recovery after route deletion.

use super::Draft;
use super::control::LogicalRect;
use super::matrix::MATRIX_SECTION_MAX_ROWS;
use super::modulation::{
    RouteField, destinations, modulation_depth_accessibility_text, modulation_depth_display_text,
};
use serde::Serialize;
use std::collections::BTreeMap;

/// Stable semantic focus identity for the first control in a matrix row.
pub fn matrix_row_first_focus_id(slot: u64) -> String {
    matrix_row_field_focus_id(slot, RouteField::Source)
}

/// Stable semantic focus identity for a matrix row source/via/destination field.
pub fn matrix_row_field_focus_id(slot: u64, field: RouteField) -> String {
    let field = match field {
        RouteField::Source => "source",
        RouteField::Via => "via",
        RouteField::Destination => "destination",
    };
    format!("matrix.{slot}.{field}")
}

/// Stable semantic focus identity for a matrix row's remove action.
pub fn matrix_row_remove_focus_id(slot: u64) -> String {
    format!("matrix.{slot}.remove")
}

/// Stable semantic focus identity for the add-route action in a free slot.
pub fn matrix_add_focus_id(slot: u64) -> String {
    format!("matrix.{slot}.add")
}

/// Stable semantic focus identity for the inspection jump action returning to
/// an occupied matrix slot.
pub fn matrix_inspection_jump_focus_id(slot: u64) -> String {
    format!("matrix.inspect.{slot}.jump")
}

/// Canonical jump target for returning from destination inspection to the
/// original matrix row. `row_index` is zero-based canonical matrix-row order;
/// focus orders match the row-major matrix section contract.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MatrixRowJumpTarget {
    pub slot: u64,
    pub row_index: usize,
    pub row_number: usize,
    pub first_focus_id: String,
    pub remove_focus_id: String,
    pub first_focus_order: usize,
    pub remove_focus_order: usize,
}

fn sorted_route_positions(draft: &Draft) -> Result<BTreeMap<u64, usize>, String> {
    let mut slots = Vec::new();
    for route in draft.routes() {
        slots.push(
            route["slot"]
                .as_u64()
                .ok_or("Forge matrix route slot is unavailable")?,
        );
    }
    slots.sort_unstable();
    let mut positions = BTreeMap::new();
    for (row_index, slot) in slots.iter().copied().enumerate() {
        if positions.insert(slot, row_index).is_some() {
            return Err(format!("Duplicate matrix route slot {slot}"));
        }
    }
    Ok(positions)
}

fn jump_target_from_positions(
    positions: &BTreeMap<u64, usize>,
    slot: u64,
) -> Result<MatrixRowJumpTarget, String> {
    let row_index = positions
        .get(&slot)
        .copied()
        .ok_or_else(|| format!("Matrix slot {slot} is not occupied"))?;
    Ok(MatrixRowJumpTarget {
        slot,
        row_index,
        row_number: row_index + 1,
        first_focus_id: matrix_row_first_focus_id(slot),
        remove_focus_id: matrix_row_remove_focus_id(slot),
        first_focus_order: row_index * 5 + 1,
        remove_focus_order: row_index * 5 + 5,
    })
}

/// Resolve the original canonical matrix row for an occupied slot. This is a
/// pure lookup: it does not reorder routes, alter via assignments, touch depth
/// overrides or otherwise mutate the draft.
pub fn matrix_row_jump_target(draft: &Draft, slot: u64) -> Result<MatrixRowJumpTarget, String> {
    jump_target_from_positions(&sorted_route_positions(draft)?, slot)
}

/// One read-only route row inside a destination inspection group.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MatrixDestinationInspectionEntry {
    pub slot: u64,
    pub source: String,
    pub via: Option<String>,
    pub destination: String,
    pub base_depth: f64,
    pub effective_depth: f64,
    pub depth_overridden: bool,
    pub display_text: String,
    pub accessibility_text: String,
    pub jump_label: String,
    pub jump_accessibility_label: String,
    pub jump_focus_id: String,
    pub jump_focus_order: usize,
    pub jump_target: MatrixRowJumpTarget,
}

/// Routes grouped under one canonical destination. Groups are presented in
/// canonical destination-descriptor order; entries remain in matrix-slot order.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MatrixDestinationInspectionGroup {
    pub destination: String,
    pub route_count: usize,
    pub entries: Vec<MatrixDestinationInspectionEntry>,
}

/// Complete read-only destination inspection model. This presentation may be
/// grouped differently from the matrix rows, but every entry carries its
/// original canonical row target so hosts can jump back without reordering the
/// matrix or reconstructing route state.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MatrixDestinationInspectionView {
    pub total_route_count: usize,
    pub occupied_destination_count: usize,
    pub groups: Vec<MatrixDestinationInspectionGroup>,
    pub status_text: String,
    pub accessibility_status: String,
}

/// Construct read-only destination inspection groups from live draft routes.
/// The result is evidence/order information only; calling it cannot mutate or
/// reorder the underlying patch.
pub fn matrix_destination_inspection_view(
    draft: &Draft,
) -> Result<MatrixDestinationInspectionView, String> {
    let positions = sorted_route_positions(draft)?;
    let total_route_count = positions.len();
    for route in draft.routes() {
        let destination = route["dest"]
            .as_str()
            .ok_or("Forge matrix route destination is unavailable")?;
        if !destinations()
            .iter()
            .any(|descriptor| descriptor.key == destination)
        {
            return Err(format!(
                "Forge matrix route destination {destination} is unavailable"
            ));
        }
    }

    let mut groups = Vec::new();
    let mut inspection_sequence = 0usize;
    let inspection_base_order =
        total_route_count * 5 + usize::from(draft.first_free_route_slot().is_some());
    for descriptor in destinations() {
        let rows = draft.routes_to(descriptor.key);
        if rows.is_empty() {
            continue;
        }
        let mut entries = Vec::with_capacity(rows.len());
        for row in rows {
            inspection_sequence += 1;
            let jump_target = jump_target_from_positions(&positions, row.slot)?;
            let depth_text =
                modulation_depth_display_text(row.base_depth, row.depth, row.depth_overridden);
            let source_text = row.via.map_or_else(
                || row.source.to_owned(),
                |via| format!("{} via {via}", row.source),
            );
            let display_text = format!(
                "row {} · {source_text} · {depth_text}",
                jump_target.row_number
            );
            let depth_accessibility = modulation_depth_accessibility_text(
                row.base_depth,
                row.depth,
                row.depth_overridden,
            );
            let accessibility_text = format!(
                "Matrix slot {}, canonical matrix row {}: {} modulates {} with {}. Jump returns to canonical matrix row {} without reordering routes.",
                row.slot,
                jump_target.row_number,
                source_text,
                row.destination,
                depth_accessibility,
                jump_target.row_number,
            );
            let jump_label = format!("Jump to row {}", jump_target.row_number);
            let jump_accessibility_label = format!(
                "Matrix inspection · slot {} · jump to canonical matrix row {} for {}",
                row.slot, jump_target.row_number, row.destination
            );
            entries.push(MatrixDestinationInspectionEntry {
                slot: row.slot,
                source: row.source.into(),
                via: row.via.map(str::to_owned),
                destination: row.destination.into(),
                base_depth: row.base_depth,
                effective_depth: row.depth,
                depth_overridden: row.depth_overridden,
                display_text,
                accessibility_text,
                jump_label,
                jump_accessibility_label,
                jump_focus_id: matrix_inspection_jump_focus_id(row.slot),
                jump_focus_order: inspection_base_order + inspection_sequence,
                jump_target,
            });
        }
        groups.push(MatrixDestinationInspectionGroup {
            destination: descriptor.key.into(),
            route_count: entries.len(),
            entries,
        });
    }
    let inspected: usize = groups.iter().map(|group| group.route_count).sum();
    if inspected != total_route_count {
        return Err(format!(
            "matrix destination inspection omitted routes: {inspected} of {total_route_count}"
        ));
    }
    let occupied_destination_count = groups.len();
    let plural = |count: usize, singular: &str, plural: &str| {
        format!("{} {}", count, if count == 1 { singular } else { plural })
    };
    let status_text = if total_route_count == 0 {
        "No modulation routes to inspect".into()
    } else {
        format!(
            "{} across {} · matrix order unchanged",
            plural(total_route_count, "route", "routes"),
            plural(occupied_destination_count, "destination", "destinations"),
        )
    };
    let accessibility_status = format!(
        "{status_text}. Destination inspection is read-only; route entries keep original matrix row jump targets."
    );
    Ok(MatrixDestinationInspectionView {
        total_route_count,
        occupied_destination_count,
        groups,
        status_text,
        accessibility_status,
    })
}

/// Kind of control receiving focus after a matrix route removal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum MatrixRemovalFocusTarget {
    /// First control in the surviving row. This is deliberately not the row's
    /// destructive remove action, so a repeated activation key cannot erase a
    /// chain of routes while focus recovery is settling.
    RowSource,
    /// Add-route action when no matrix rows survive.
    AddRoute,
}

/// Deterministic focus target after removing a route whose remove action had
/// focus. The next surviving row's first control is preferred; at the end the
/// previous surviving row is used, and deleting the only row lands on Add
/// route. This avoids focus loss, an arbitrary jump to the top and accidental
/// repeated-key deletion of further routes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MatrixRemovalFocusRecovery {
    pub focus_id: String,
    pub target: MatrixRemovalFocusTarget,
    pub slot: u64,
    pub row_index: Option<usize>,
    pub focus_order: usize,
}

fn canonical_slots(slots: &[u64], label: &str) -> Result<Vec<u64>, String> {
    let mut sorted = slots.to_vec();
    sorted.sort_unstable();
    for (index, slot) in sorted.iter().copied().enumerate() {
        if slot == 0 || slot as usize > MATRIX_SECTION_MAX_ROWS {
            return Err(format!("{label} contains invalid matrix slot {slot}"));
        }
        if index > 0 && sorted[index - 1] == slot {
            return Err(format!("{label} contains duplicate matrix slot {slot}"));
        }
    }
    Ok(sorted)
}

/// Compute removal focus recovery from canonical before/after slot sets. The
/// helper rejects any result that is not exactly `before - removed = after`,
/// so hosts cannot silently reorder or substitute rows while recovering focus.
pub fn matrix_removal_focus_recovery(
    before_slots: &[u64],
    removed_slot: u64,
    after_slots: &[u64],
    add_slot: Option<u64>,
) -> Result<Option<MatrixRemovalFocusRecovery>, String> {
    let before = canonical_slots(before_slots, "before matrix slots")?;
    let after = canonical_slots(after_slots, "after matrix slots")?;
    if removed_slot == 0 || removed_slot as usize > MATRIX_SECTION_MAX_ROWS {
        return Err(format!("invalid removed matrix slot {removed_slot}"));
    }
    if !before.contains(&removed_slot) {
        return Err(format!(
            "removed matrix slot {removed_slot} was not occupied"
        ));
    }
    if after.contains(&removed_slot) {
        return Err(format!(
            "removed matrix slot {removed_slot} remains occupied"
        ));
    }
    let expected_after: Vec<_> = before
        .iter()
        .copied()
        .filter(|slot| *slot != removed_slot)
        .collect();
    if after != expected_after {
        return Err(
            "matrix removal changed route membership instead of removing exactly one row".into(),
        );
    }
    if let Some(add_slot) = add_slot {
        if add_slot == 0 || add_slot as usize > MATRIX_SECTION_MAX_ROWS {
            return Err(format!("invalid matrix add slot {add_slot}"));
        }
        if after.contains(&add_slot) {
            return Err(format!("matrix add slot {add_slot} is occupied"));
        }
    }

    let target_slot = after
        .iter()
        .copied()
        .find(|slot| *slot > removed_slot)
        .or_else(|| {
            after
                .iter()
                .rev()
                .copied()
                .find(|slot| *slot < removed_slot)
        });
    if let Some(slot) = target_slot {
        let row_index = after
            .iter()
            .position(|candidate| *candidate == slot)
            .ok_or("matrix removal focus target row is unavailable")?;
        return Ok(Some(MatrixRemovalFocusRecovery {
            focus_id: matrix_row_first_focus_id(slot),
            target: MatrixRemovalFocusTarget::RowSource,
            slot,
            row_index: Some(row_index),
            focus_order: row_index * 5 + 1,
        }));
    }
    Ok(add_slot.map(|slot| MatrixRemovalFocusRecovery {
        focus_id: matrix_add_focus_id(slot),
        target: MatrixRemovalFocusTarget::AddRoute,
        slot,
        row_index: None,
        focus_order: after.len() * 5 + 1,
    }))
}

/// One matrix row in the search result. `enabled` is the canonical
/// effective-depth-nonzero state; rows whose effective depth is zero remain
/// searchable and selectable exactly like enabled rows. `selection_identity`
/// is the stable semantic focus identity of the row's first control — it
/// never changes with filtering, so a host selection can return to the same
/// row whenever the row is present again.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MatrixSearchRowView {
    pub slot: u64,
    pub source: String,
    pub via: Option<String>,
    pub destination: String,
    pub depth: f64,
    pub effective_depth: f64,
    pub enabled: bool,
    pub selection_identity: String,
    pub text: String,
    pub accessibility_text: String,
}

/// Read-only matrix search view. Rows are the populated routing slots in
/// ascending slot order; filtering narrows the visible rows but never
/// renumbers or reorders them.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MatrixSearchView {
    pub query: String,
    pub total_rows: usize,
    pub matched_rows: usize,
    pub rows: Vec<MatrixSearchRowView>,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: LogicalRect,
}

const MATRIX_SEARCH_QUERY_LIMIT: usize = 256;

/// Read-only matrix search across source, via and destination identities.
/// Matching is case-insensitive substring over the slot, source, via and
/// destination. Disabled rows (effective-depth-zero routes, including rows
/// disabled through a `matrix.N.depth` override) are included exactly like
/// enabled rows.
pub fn matrix_search_view(
    draft: &Draft,
    query: &str,
    bounds: LogicalRect,
) -> Result<MatrixSearchView, String> {
    let query = query.trim();
    if query.len() > MATRIX_SEARCH_QUERY_LIMIT {
        return Err(format!(
            "Forge matrix search query must be at most {MATRIX_SEARCH_QUERY_LIMIT} characters"
        ));
    }
    let needle = query.to_lowercase();
    let mut rows = Vec::new();
    for row in draft.routes() {
        let Some(slot) = row["slot"].as_u64() else {
            continue;
        };
        let source = row["source"].as_str().unwrap_or("").to_owned();
        let destination = row["dest"].as_str().unwrap_or("").to_owned();
        let via = row
            .get("via")
            .and_then(|value| value.as_str())
            .map(str::to_owned);
        let depth = row["depth"].as_f64().unwrap_or(0.);
        let override_key = format!("matrix.{slot}.depth");
        let effective_depth = match draft.patch()["set"]
            .get(&override_key)
            .and_then(|wire| wire.as_f64())
        {
            Some(wire) => wire * 2. - 1.,
            None => depth,
        };
        let enabled = effective_depth != 0.;
        let haystack = format!(
            "slot {slot} {source} {destination} {}",
            via.clone().unwrap_or_default()
        )
        .to_lowercase();
        if !needle.is_empty() && !haystack.contains(&needle) {
            continue;
        }
        let selection_identity = matrix_row_first_focus_id(slot);
        let state = if enabled { "enabled" } else { "disabled" };
        let text = format!(
            "slot {slot} · {source}→{destination}{} · {state}",
            via.as_ref()
                .map(|via| format!(" via {via}"))
                .unwrap_or_default()
        );
        let accessibility_text = format!(
            "Matrix slot {slot}: {source} to {destination}{}, {state} with effective depth {effective_depth:+.2}. Selection identity {selection_identity} is stable while filtering.",
            via.as_ref()
                .map(|via| format!(" scaled by {via}"))
                .unwrap_or_default()
        );
        rows.push(MatrixSearchRowView {
            slot,
            source,
            via,
            destination,
            depth,
            effective_depth,
            enabled,
            selection_identity,
            text,
            accessibility_text,
        });
    }
    let total_rows = draft.routes().len();
    let matched_rows = rows.len();
    let text = if needle.is_empty() {
        format!("{total_rows} matrix rows")
    } else {
        format!("{matched_rows} of {total_rows} matrix rows match `{query}`")
    };
    let accessibility_text = if needle.is_empty() {
        format!(
            "{total_rows} populated matrix rows in ascending slot order, including any disabled rows."
        )
    } else if matched_rows == 0 {
        format!(
            "No matrix rows match the search `{query}`; {total_rows} populated rows exist unfiltered, including disabled rows."
        )
    } else {
        format!(
            "{matched_rows} of {total_rows} matrix rows match the search `{query}`, including disabled rows. Row selection identities are stable while filtering."
        )
    };
    Ok(MatrixSearchView {
        query: query.to_owned(),
        total_rows,
        matched_rows,
        rows,
        text,
        accessibility_text,
        bounds,
    })
}

/// Selection-return resolution: the stable selection identity for `slot`
/// when that row is present in the current search result, or `None` when the
/// filter hides it. A host restoring selection after the filter changes can
/// distinguish "row present, selection returns" from "row filtered out" with
/// no positional guessing.
pub fn matrix_search_selection_return(view: &MatrixSearchView, slot: u64) -> Option<String> {
    view.rows
        .iter()
        .find(|row| row.slot == slot)
        .map(|row| row.selection_identity.clone())
}

/// Enablement classification of one occupied matrix slot, distinct by cause.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MatrixSlotEnablement {
    /// Effective depth is nonzero: the route modulates.
    Enabled,
    /// The preset route depth itself is zero and no override exists.
    DepthZero,
    /// A `matrix.N.depth` override drives the effective depth to zero even
    /// though the preset depth is nonzero.
    OverrideDisabled,
}

/// Occupancy of one matrix slot in stable slot order. Free slots are
/// explicit; occupied slots carry source/via/destination identity and exact
/// enablement. Slots are never renumbered: slot identity is the patch slot.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MatrixSlotOccupancy {
    pub slot: u64,
    pub occupied: bool,
    pub source: Option<String>,
    pub via: Option<String>,
    pub destination: Option<String>,
    pub preset_depth: Option<f64>,
    pub effective_depth: Option<f64>,
    pub enablement: Option<MatrixSlotEnablement>,
    pub accessibility_text: String,
}

/// Slot-order occupancy summary across all 16 canonical matrix slots.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MatrixSlotOccupancyView {
    pub slots: Vec<MatrixSlotOccupancy>,
    pub occupied_count: usize,
    pub free_count: usize,
    pub enabled_count: usize,
    pub depth_zero_count: usize,
    pub override_disabled_count: usize,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Build the occupancy summary. Read-only; never mutates the patch.
pub fn matrix_slot_occupancy_view(
    draft: &Draft,
    bounds: super::control::LogicalRect,
) -> MatrixSlotOccupancyView {
    let mut slots = Vec::with_capacity(16);
    for slot in 1..=16_u64 {
        let row = draft
            .routes()
            .iter()
            .find(|row| row["slot"].as_u64() == Some(slot));
        if let Some(row) = row {
            let preset_depth = row["depth"].as_f64().unwrap_or(0.);
            let effective = super::compare::effective_route_depth(draft.patch(), row);
            let enablement = if effective != 0. {
                MatrixSlotEnablement::Enabled
            } else if preset_depth != 0. {
                MatrixSlotEnablement::OverrideDisabled
            } else {
                MatrixSlotEnablement::DepthZero
            };
            let source = row["source"].as_str().map(str::to_owned);
            let via = row
                .get("via")
                .and_then(|value| value.as_str())
                .map(str::to_owned);
            let destination = row["dest"].as_str().map(str::to_owned);
            let state_text = match enablement {
                MatrixSlotEnablement::Enabled => "enabled",
                MatrixSlotEnablement::DepthZero => "depth zero",
                MatrixSlotEnablement::OverrideDisabled => "override-disabled",
            };
            let accessibility_text = format!(
                "Slot {slot}: occupied, {} to {}, {state_text}, effective depth {effective}.",
                source.clone().unwrap_or_default(),
                destination.clone().unwrap_or_default()
            );
            slots.push(MatrixSlotOccupancy {
                slot,
                occupied: true,
                source,
                via,
                destination,
                preset_depth: Some(preset_depth),
                effective_depth: Some(effective),
                enablement: Some(enablement),
                accessibility_text,
            });
        } else {
            slots.push(MatrixSlotOccupancy {
                slot,
                occupied: false,
                source: None,
                via: None,
                destination: None,
                preset_depth: None,
                effective_depth: None,
                enablement: None,
                accessibility_text: format!("Slot {slot}: free."),
            });
        }
    }
    let occupied_count = slots.iter().filter(|slot| slot.occupied).count();
    let enabled_count = slots
        .iter()
        .filter(|slot| slot.enablement == Some(MatrixSlotEnablement::Enabled))
        .count();
    let depth_zero_count = slots
        .iter()
        .filter(|slot| slot.enablement == Some(MatrixSlotEnablement::DepthZero))
        .count();
    let override_disabled_count = slots
        .iter()
        .filter(|slot| slot.enablement == Some(MatrixSlotEnablement::OverrideDisabled))
        .count();
    let text = format!(
        "{occupied_count} occupied · {enabled_count} enabled · {depth_zero_count} depth-zero · {override_disabled_count} override-disabled · {} free",
        16 - occupied_count
    );
    MatrixSlotOccupancyView {
        slots,
        occupied_count,
        free_count: 16 - occupied_count,
        enabled_count,
        depth_zero_count,
        override_disabled_count,
        accessibility_text: format!(
            "Matrix occupancy: {occupied_count} of 16 slots occupied, {enabled_count} enabled, {depth_zero_count} at zero depth, {override_disabled_count} disabled by override."
        ),
        text,
        bounds,
    }
}

/// One velocity-sourced route in the visibility list.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct VelocityRouteEntry {
    pub slot: u64,
    pub destination: String,
    pub via: Option<String>,
    /// Exact effective depth after override resolution, sign preserved.
    pub effective_depth: f64,
    pub depth_overridden: bool,
    /// True when the route can actually modulate: depth nonzero and not
    /// disabled. Zero-depth routes are disclosed, never hidden.
    pub audible: bool,
    pub zero_depth: bool,
    pub text: String,
}

/// Host-neutral velocity-sourced routing visibility: every matrix route whose
/// source is velocity, in stable slot order, plus per-canonical-destination
/// coverage. Exact effective depth signs are preserved; zero-depth routes are
/// disclosed as inaudible rather than hidden, because a hidden route would
/// misrepresent the patch.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct VelocityRoutingView {
    pub routes: Vec<VelocityRouteEntry>,
    /// Canonical destination keys that have at least one velocity route.
    pub covered_destinations: Vec<String>,
    /// Canonical destination keys with no velocity routing.
    pub uncovered_destinations: Vec<String>,
    pub empty: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: LogicalRect,
}

/// Read-only velocity routing visibility over the live draft.
pub fn velocity_routing_view(
    draft: &Draft,
    bounds: LogicalRect,
) -> Result<VelocityRoutingView, String> {
    source_routing_view(draft, "velocity", bounds)
}

/// Read-only per-source routing visibility over the live draft, exact for
/// any canonical matrix source. Same disclosure contract as the velocity
/// view: stable slot order, exact signed effective depth after override
/// resolution, zero-depth routes visible and disclosed inaudible.
pub fn source_routing_view(
    draft: &Draft,
    source: &str,
    bounds: LogicalRect,
) -> Result<VelocityRoutingView, String> {
    let mut rows: Vec<(u64, serde_json::Value)> = draft
        .routes()
        .iter()
        .filter(|row| row["source"].as_str() == Some(source))
        .filter_map(|row| row["slot"].as_u64().map(|slot| (slot, row.clone())))
        .collect();
    rows.sort_by_key(|(slot, _)| *slot);

    let mut entries = Vec::new();
    let mut covered = Vec::new();
    for (slot, row) in &rows {
        let depth = super::compare::effective_route_depth(draft.patch(), row);
        let destination = row["dest"].as_str().unwrap_or("").to_owned();
        let via = row
            .get("via")
            .and_then(|value| value.as_str())
            .map(str::to_owned);
        let zero_depth = depth == 0.;
        let audible = !zero_depth;
        if !covered.contains(&destination) {
            covered.push(destination.clone());
        }
        let sign_text = format!("{depth:+.6}");
        let state = if zero_depth {
            " · inaudible at zero depth"
        } else {
            ""
        };
        let via_text = via
            .as_deref()
            .map(|via| format!(" via {via}"))
            .unwrap_or_default();
        entries.push(VelocityRouteEntry {
            slot: *slot,
            destination: destination.clone(),
            via,
            effective_depth: depth,
            depth_overridden: draft.patch()["set"]
                .get(format!("matrix.{slot}.depth"))
                .is_some_and(|wire| wire.is_f64()),
            audible,
            zero_depth,
            text: format!(
                "slot {slot} · {source}{via_text} → {destination} · depth {sign_text}{state}"
            ),
        });
    }

    let canonical: Vec<String> = destinations().iter().map(|d| d.key.to_owned()).collect();
    let uncovered: Vec<String> = canonical
        .iter()
        .filter(|key| !covered.contains(*key))
        .cloned()
        .collect();
    let empty = entries.is_empty();
    let text = if empty {
        format!("{source} · no {source}-sourced routing")
    } else {
        format!(
            "{source} · {} route{} · {} of {} destinations covered",
            entries.len(),
            if entries.len() == 1 { "" } else { "s" },
            covered.len(),
            canonical.len()
        )
    };
    let accessibility_text = if empty {
        format!("No {source}-sourced modulation routing: {source} does not affect any destination.")
    } else {
        let detail = entries
            .iter()
            .map(|entry| {
                let inactive = if entry.zero_depth {
                    ", inaudible at zero depth"
                } else {
                    ""
                };
                format!(
                    "slot {} routes {source} to {} at depth {:+.6}{}",
                    entry.slot, entry.destination, entry.effective_depth, inactive
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        format!(
            "{source} routing{}: {} of {} canonical destinations covered. {detail}.",
            if source == "random" {
                " (reseeded per note)"
            } else {
                ""
            },
            covered.len(),
            canonical.len()
        )
    };
    Ok(VelocityRoutingView {
        routes: entries,
        covered_destinations: covered,
        uncovered_destinations: uncovered,
        empty,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral paired preset-versus-override depth presentation for one
/// matrix slot. Canonical semantics: the patch matrix row carries the
/// preset depth directly; an explicit `matrix.N.depth` wire is normalized
/// over −1..=1 and overrides it physically as wire × 2 − 1. The
/// presentation reports both depths exactly and states which one is
/// effective, never blending or renumbering.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MatrixDepthPairView {
    pub slot: usize,
    /// Preset depth carried by the matrix row; `None` when the slot is empty.
    pub preset_depth: Option<f64>,
    /// Physical override depth wire × 2 − 1 when an explicit override exists.
    pub override_depth: Option<f64>,
    /// Exact effective depth the engine applies.
    pub effective_depth: f64,
    /// True when the effective depth comes from the override wire.
    pub override_active: bool,
    /// True when the slot carries no matrix row at all.
    pub empty: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read-only paired depth presentation exact per slot.
pub fn matrix_depth_pair_view(
    draft: &Draft,
    slot: usize,
    bounds: super::control::LogicalRect,
) -> Result<MatrixDepthPairView, String> {
    if !(1..=16).contains(&slot) {
        return Err("Forge depth pair missing slot".into());
    }
    let rows = draft.routes().to_vec();
    let row = rows
        .iter()
        .find(|row| row["slot"].as_u64() == Some(slot as u64))
        .cloned();
    let empty = row.is_none();
    let preset_depth = row.as_ref().and_then(|row| row["depth"].as_f64());
    let override_key = format!("matrix.{slot}.depth");
    let override_wire = draft.patch()["set"]
        .get(&override_key)
        .and_then(|wire| wire.as_f64());
    let override_depth = override_wire.map(|wire| wire * 2. - 1.);
    let effective_depth = if let Some(row) = row.as_ref() {
        super::compare::effective_route_depth(draft.patch(), row)
    } else {
        0.
    };
    let override_active = override_depth.is_some();
    let text = if empty {
        format!("matrix slot {slot} · empty")
    } else if override_active {
        format!(
            "matrix slot {slot} · preset depth {} · override depth {} effective",
            preset_depth.unwrap_or(0.),
            override_depth.unwrap_or(0.)
        )
    } else {
        format!(
            "matrix slot {slot} · preset depth {} effective · no override",
            preset_depth.unwrap_or(0.)
        )
    };
    let accessibility_text = if empty {
        format!("Matrix slot {slot} is empty: no modulation route occupies it.")
    } else if override_active {
        format!(
            "Matrix slot {slot} carries a preset depth of exactly {}, but an explicit override of exactly {} is active, so the engine applies the override.",
            preset_depth.unwrap_or(0.),
            override_depth.unwrap_or(0.)
        )
    } else {
        format!(
            "Matrix slot {slot} applies its preset depth of exactly {} with no override.",
            preset_depth.unwrap_or(0.)
        )
    };
    Ok(MatrixDepthPairView {
        slot,
        preset_depth,
        override_depth,
        effective_depth,
        override_active,
        empty,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral via-modulated depth presentation. Canonical engine
/// semantics: a route's contribution is source value times depth, and when
/// a via source is present the depth is additionally scaled by the via
/// controller's current value. The static effective depth is exact patch
/// state; the via-scaled runtime depth depends on live controller values
/// that are not patch state, so presentation must report the static depth
/// exactly and state the scaling relationship — never inventing a runtime
/// depth number the patch cannot determine.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MatrixViaDepthView {
    pub slot: usize,
    pub source: String,
    pub via: Option<String>,
    /// Exact static effective depth (override-aware), before via scaling.
    pub static_depth: f64,
    /// True when a via source scales the depth at runtime.
    pub via_scaled: bool,
    pub empty: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read-only via-depth presentation exact per slot.
pub fn matrix_via_depth_view(
    draft: &Draft,
    slot: usize,
    bounds: super::control::LogicalRect,
) -> Result<MatrixViaDepthView, String> {
    if !(1..=16).contains(&slot) {
        return Err("Forge via depth missing slot".into());
    }
    let row = draft
        .routes()
        .iter()
        .find(|row| row["slot"].as_u64() == Some(slot as u64))
        .cloned();
    let empty = row.is_none();
    let source = row
        .as_ref()
        .and_then(|row| row["source"].as_str().map(str::to_owned))
        .unwrap_or_default();
    let via = row
        .as_ref()
        .and_then(|row| row.get("via"))
        .and_then(|via| via.as_str().map(str::to_owned));
    let static_depth = row
        .as_ref()
        .map(|row| super::compare::effective_route_depth(draft.patch(), row))
        .unwrap_or(0.);
    let via_scaled = via.is_some();
    let text = if empty {
        format!("matrix slot {slot} · empty")
    } else if let Some(via) = &via {
        format!("matrix slot {slot} · {source} depth {static_depth} scaled by {via}")
    } else {
        format!("matrix slot {slot} · {source} depth {static_depth} unscaled")
    };
    let accessibility_text = if empty {
        format!("Matrix slot {slot} is empty: no modulation route occupies it.")
    } else if let Some(via) = &via {
        format!(
            "Matrix slot {slot} routes {source} with a static depth of exactly {static_depth}, but the audible depth at any moment is this depth scaled by the current position of the {via} controller, which is live performance state the patch does not contain."
        )
    } else {
        format!(
            "Matrix slot {slot} routes {source} with a static depth of exactly {static_depth} and no via scaling, so the depth is constant."
        )
    };
    Ok(MatrixViaDepthView {
        slot,
        source,
        via,
        static_depth,
        via_scaled,
        empty,
        text,
        accessibility_text,
        bounds,
    })
}

/// Canonical modulation sources in stable order: lfo1-4, env1-3, velocity,
/// key, random, wheel, bend, pressure, macro1-8, constant — matching the
/// DSP `Source` enum families and canonical wire names.
pub const MATRIX_SOURCES: &[&str] = &[
    "lfo1", "lfo2", "lfo3", "lfo4", "env1", "env2", "env3", "velocity", "key", "random", "wheel",
    "bend", "pressure", "macro1", "macro2", "macro3", "macro4", "macro5", "macro6", "macro7",
    "macro8", "constant",
];

/// Per-source modulation visibility state.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SourceVisibility {
    pub source: String,
    /// Number of matrix rows routing this source to any destination.
    pub route_count: usize,
    /// True when routed but every row has zero effective depth.
    pub depth_zero_only: bool,
    pub state_text: String,
}

/// Host-neutral per-source modulation visibility across all canonical
/// sources in stable order: routed sources count their rows, routed but
/// zero-depth sources are distinguished from active ones, absent sources
/// are stated rather than hidden.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MatrixSourceVisibilityView {
    pub sources: Vec<SourceVisibility>,
    pub total_sources: usize,
    pub routed_sources: usize,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read-only per-source visibility exact from patch matrix rows.
pub fn matrix_source_visibility_view(
    draft: &Draft,
    bounds: super::control::LogicalRect,
) -> Result<MatrixSourceVisibilityView, String> {
    let rows = draft
        .patch()
        .get("route")
        .and_then(|value| value.as_array())
        .cloned()
        .unwrap_or_default();
    let mut sources = Vec::new();
    let mut routed_sources = 0usize;
    for source in MATRIX_SOURCES {
        let mut route_count = 0usize;
        let mut any_nonzero = false;
        for row in &rows {
            let row_source = row
                .get("source")
                .and_then(|value| value.as_str())
                .unwrap_or("");
            if row_source == *source {
                route_count += 1;
                let effective = super::compare::effective_route_depth(draft.patch(), row);
                if effective != 0. {
                    any_nonzero = true;
                }
            }
        }
        if route_count > 0 {
            routed_sources += 1;
        }
        let depth_zero_only = route_count > 0 && !any_nonzero;
        let state_text = if route_count == 0 {
            "absent".to_owned()
        } else if depth_zero_only {
            format!("routed {route_count} rows, all zero depth")
        } else {
            format!("routed {route_count} rows")
        };
        sources.push(SourceVisibility {
            source: (*source).to_owned(),
            route_count,
            depth_zero_only,
            state_text,
        });
    }
    let total_sources = MATRIX_SOURCES.len();
    let text = format!("modulation sources · {routed_sources} of {total_sources} routed");
    let accessibility_text = format!(
        "{routed_sources} of {total_sources} canonical modulation sources route to destinations. Routed rows with zero depth are distinguished from active routes; absent sources are stated, not hidden."
    );
    Ok(MatrixSourceVisibilityView {
        sources,
        total_sources,
        routed_sources,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral key-track readout. Canonical DSP normalizes the key
/// source as `(key - 48) / 79`: exactly zero at key 48, exactly 1.0 at
/// key 127, negative below 48. The per-octave slope is exactly 12/79 of
/// the normalized range; depth multiplies this before reaching the
/// destination in its own units. Presentation states the normalization
/// exactly rather than claiming a semitone-per-semitone response the
/// normalization does not provide.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct KeyTrackView {
    /// MIDI key number.
    pub key: u8,
    /// Exact normalized key source value `(key - 48) / 79`.
    pub normalized: f64,
    /// Exact per-octave slope in normalized units: 12/79.
    pub per_octave_slope: f64,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read-only key-track normalization exact per canonical DSP.
pub fn key_track_view(key: u8, bounds: super::control::LogicalRect) -> KeyTrackView {
    let normalized = (f64::from(key) - 48.) / 79.;
    let per_octave_slope = 12. / 79.;
    let normalized_text = super::control::precision_label(normalized, 4);
    let text = format!("key {key} track · {normalized_text}");
    let accessibility_text = format!(
        "Key {key} normalizes to exactly {normalized_text}: zero at key 48, unity at key 127, a slope of exactly 12/79 per octave. Matrix depth scales this before the destination, so the audible response depends on the destination's own units."
    );
    KeyTrackView {
        key,
        normalized,
        per_octave_slope,
        text,
        accessibility_text,
        bounds,
    }
}
