//! Deterministic destination-inspection and matrix deletion-focus witnesses.

use super::super::matrix::MATRIX_SECTION_MAX_ROWS;
use super::super::matrix_inspection::{
    MatrixDestinationInspectionView, MatrixRemovalFocusRecovery, MatrixRemovalFocusTarget,
    MatrixRowJumpTarget, matrix_destination_inspection_view, matrix_removal_focus_recovery,
    matrix_row_jump_target,
};
use super::super::{Draft, Target, json};
use serde::Serialize;
use std::collections::BTreeMap;

/// One exact deletion-focus recovery witness.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MatrixRemovalFocusVectorCase {
    pub id: &'static str,
    pub before_slots: Vec<u64>,
    pub removed_slot: u64,
    pub after_slots: Vec<u64>,
    pub add_slot: Option<u64>,
    pub recovery: Option<MatrixRemovalFocusRecovery>,
}

/// Machine-readable evidence for destination grouping, original-row jump
/// targets, nonmutation and deterministic focus recovery after deletion.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MatrixInspectionVectorReport {
    pub inspection: MatrixDestinationInspectionView,
    pub slot5_jump_target: MatrixRowJumpTarget,
    pub canonical_matrix_slot_order: Vec<u64>,
    pub override_wire_values: BTreeMap<String, f64>,
    pub inspection_patch_unchanged: bool,
    pub jump_patch_unchanged: bool,
    pub destination_group_order: Vec<String>,
    pub filter_group_slots: Vec<u64>,
    pub osc_group_slots: Vec<u64>,
    pub slot5_via_preserved: Option<String>,
    pub slot5_depth_overridden: bool,
    pub removal_cases: Vec<MatrixRemovalFocusVectorCase>,
    pub membership_mismatch_rejected: bool,
    pub removed_still_present_rejected: bool,
    pub duplicate_slots_rejected: bool,
    pub occupied_add_slot_rejected: bool,
    pub full_matrix_first_jump_focus_order: usize,
    pub full_matrix_last_jump_focus_order: usize,
    pub semantic_contract: &'static str,
}

fn removal_case(
    id: &'static str,
    before_slots: &[u64],
    removed_slot: u64,
    after_slots: &[u64],
    add_slot: Option<u64>,
) -> Result<MatrixRemovalFocusVectorCase, String> {
    Ok(MatrixRemovalFocusVectorCase {
        id,
        before_slots: before_slots.to_vec(),
        removed_slot,
        after_slots: after_slots.to_vec(),
        add_slot,
        recovery: matrix_removal_focus_recovery(before_slots, removed_slot, after_slots, add_slot)?,
    })
}

fn occupied_slots(draft: &Draft) -> Vec<u64> {
    let mut slots: Vec<_> = draft
        .routes()
        .iter()
        .filter_map(|route| route["slot"].as_u64())
        .collect();
    slots.sort_unstable();
    slots
}

/// Validate read-only destination grouping, exact original-row jump targets,
/// via/depth preservation and deletion focus recovery without duplicating
/// synthesis or host-native focus ownership.
pub fn validate_matrix_inspection_vectors(
    target: Target,
) -> Result<MatrixInspectionVectorReport, String> {
    let patch = json!({
        "version":1,
        "set":{
            "matrix.1.depth":0.75,
            "matrix.5.depth":0.375,
        },
        "route":[
            {"slot":8,"source":"key","dest":"osc1.pos","depth":-0.2},
            {"slot":5,"source":"macro2","via":"macro1","dest":"filter1.cutoff","depth":-0.1},
            {"slot":1,"source":"lfo1","via":"env1","dest":"filter1.cutoff","depth":0.32},
        ]
    });
    let draft = Draft::new(target, patch)?;
    let before_inspection = serde_json::to_string(draft.patch())
        .map_err(|error| format!("matrix inspection patch serialization failed: {error}"))?;
    let inspection = matrix_destination_inspection_view(&draft)?;
    let inspection_patch_unchanged = serde_json::to_string(draft.patch())
        .map_err(|error| format!("matrix inspection patch serialization failed: {error}"))?
        == before_inspection;
    let slot5_jump_target = matrix_row_jump_target(&draft, 5)?;
    let jump_patch_unchanged = serde_json::to_string(draft.patch())
        .map_err(|error| format!("matrix jump patch serialization failed: {error}"))?
        == before_inspection;
    let canonical_matrix_slot_order = occupied_slots(&draft);
    let override_wire_values = BTreeMap::from([
        (
            "matrix.1.depth".to_owned(),
            draft.patch()["set"]["matrix.1.depth"]
                .as_f64()
                .ok_or("matrix slot 1 depth override is missing")?,
        ),
        (
            "matrix.5.depth".to_owned(),
            draft.patch()["set"]["matrix.5.depth"]
                .as_f64()
                .ok_or("matrix slot 5 depth override is missing")?,
        ),
    ]);
    let filter_group = inspection
        .groups
        .iter()
        .find(|group| group.destination == "filter1.cutoff")
        .ok_or("matrix inspection filter group is missing")?;
    let osc_group = inspection
        .groups
        .iter()
        .find(|group| group.destination == "osc1.pos")
        .ok_or("matrix inspection oscillator group is missing")?;
    let destination_group_order = inspection
        .groups
        .iter()
        .map(|group| group.destination.clone())
        .collect::<Vec<_>>();
    let filter_group_slots = filter_group
        .entries
        .iter()
        .map(|entry| entry.slot)
        .collect::<Vec<_>>();
    let osc_group_slots = osc_group
        .entries
        .iter()
        .map(|entry| entry.slot)
        .collect::<Vec<_>>();
    let slot5 = filter_group
        .entries
        .iter()
        .find(|entry| entry.slot == 5)
        .ok_or("matrix inspection slot 5 entry is missing")?;
    let slot5_via_preserved = slot5.via.clone();
    let slot5_depth_overridden = slot5.depth_overridden;

    let removal_cases = vec![
        removal_case(
            "delete-middle-recovers-next-row-source",
            &[1, 5, 8],
            5,
            &[1, 8],
            Some(2),
        )?,
        removal_case(
            "delete-last-recovers-previous-row-source",
            &[1, 5, 8],
            8,
            &[1, 5],
            Some(2),
        )?,
        removal_case("delete-only-recovers-add", &[3], 3, &[], Some(1))?,
    ];

    let membership_mismatch_rejected =
        matrix_removal_focus_recovery(&[1, 5, 8], 5, &[1, 8, 9], Some(2)).is_err();
    let removed_still_present_rejected =
        matrix_removal_focus_recovery(&[1, 5, 8], 5, &[1, 5, 8], Some(2)).is_err();
    let duplicate_slots_rejected =
        matrix_removal_focus_recovery(&[1, 1, 8], 1, &[1, 8], Some(2)).is_err();
    let occupied_add_slot_rejected =
        matrix_removal_focus_recovery(&[1, 5], 5, &[1], Some(1)).is_err();

    let mut full_draft = Draft::new(target, json!({"version":1,"set":{}}))?;
    for slot in 1..=MATRIX_SECTION_MAX_ROWS {
        full_draft.set_route_present(slot as u64, true)?;
    }
    let full_inspection = matrix_destination_inspection_view(&full_draft)?;
    let mut full_jump_focus_orders: Vec<_> = full_inspection
        .groups
        .iter()
        .flat_map(|group| group.entries.iter().map(|entry| entry.jump_focus_order))
        .collect();
    full_jump_focus_orders.sort_unstable();
    let full_matrix_first_jump_focus_order = full_jump_focus_orders
        .first()
        .copied()
        .ok_or("full matrix inspection has no jump focus order")?;
    let full_matrix_last_jump_focus_order = full_jump_focus_orders
        .last()
        .copied()
        .ok_or("full matrix inspection has no jump focus order")?;

    let report = MatrixInspectionVectorReport {
        inspection,
        slot5_jump_target,
        canonical_matrix_slot_order,
        override_wire_values,
        inspection_patch_unchanged,
        jump_patch_unchanged,
        destination_group_order,
        filter_group_slots,
        osc_group_slots,
        slot5_via_preserved,
        slot5_depth_overridden,
        removal_cases,
        membership_mismatch_rejected,
        removed_still_present_rejected,
        duplicate_slots_rejected,
        occupied_add_slot_rejected,
        full_matrix_first_jump_focus_order,
        full_matrix_last_jump_focus_order,
        semantic_contract: "destination inspection is read-only, groups occupied destinations in canonical descriptor order and keeps entries in matrix-slot order; every entry carries its original canonical row target so jumping does not reorder routes or lose via/depth override state; deleting a focused remove action recovers to the next surviving row source control, or previous row source at the end, or Add route when no rows remain, so repeated activation cannot erase a chain of routes; hosts own pixels, scrolling, activation input, native focus objects and platform accessibility",
    };

    let slot5_effective = report
        .inspection
        .groups
        .iter()
        .find(|group| group.destination == "filter1.cutoff")
        .and_then(|group| group.entries.iter().find(|entry| entry.slot == 5))
        .map(|entry| entry.effective_depth)
        .ok_or("matrix inspection slot 5 effective depth is missing")?;
    if !report.inspection_patch_unchanged
        || !report.jump_patch_unchanged
        || report.canonical_matrix_slot_order != [1, 5, 8]
        || report.inspection.total_route_count != 3
        || report.inspection.occupied_destination_count != 2
        || report.inspection.status_text
            != "3 routes across 2 destinations · matrix order unchanged"
        || report.destination_group_order != ["filter1.cutoff", "osc1.pos"]
        || report.filter_group_slots != [1, 5]
        || report.osc_group_slots != [8]
        || report.slot5_jump_target.row_index != 1
        || report.slot5_jump_target.row_number != 2
        || report.slot5_jump_target.first_focus_id != "matrix.5.source"
        || report.slot5_jump_target.remove_focus_id != "matrix.5.remove"
        || report.slot5_jump_target.first_focus_order != 6
        || report.slot5_jump_target.remove_focus_order != 10
        || report.inspection.groups[0].entries[0].jump_focus_order != 17
        || report.inspection.groups[0].entries[1].jump_focus_order != 18
        || report.slot5_via_preserved.as_deref() != Some("macro1")
        || !report.slot5_depth_overridden
        || (slot5_effective + 0.25).abs() > 1e-12
        || report.override_wire_values.get("matrix.1.depth").copied() != Some(0.75)
        || report.override_wire_values.get("matrix.5.depth").copied() != Some(0.375)
        || report.removal_cases.len() != 3
        || report.removal_cases[0]
            .recovery
            .as_ref()
            .map(|r| r.focus_id.as_str())
            != Some("matrix.8.source")
        || report.removal_cases[0]
            .recovery
            .as_ref()
            .map(|r| r.focus_order)
            != Some(6)
        || report.removal_cases[0].recovery.as_ref().map(|r| r.target)
            != Some(MatrixRemovalFocusTarget::RowSource)
        || report.removal_cases[1]
            .recovery
            .as_ref()
            .map(|r| r.focus_id.as_str())
            != Some("matrix.5.source")
        || report.removal_cases[2]
            .recovery
            .as_ref()
            .map(|r| r.focus_id.as_str())
            != Some("matrix.1.add")
        || report.removal_cases[2].recovery.as_ref().map(|r| r.target)
            != Some(MatrixRemovalFocusTarget::AddRoute)
        || !report.membership_mismatch_rejected
        || !report.removed_still_present_rejected
        || !report.duplicate_slots_rejected
        || !report.occupied_add_slot_rejected
        || report.full_matrix_first_jump_focus_order != 81
        || report.full_matrix_last_jump_focus_order != 96
    {
        return Err(format!(
            "matrix inspection vector semantic mismatch: {}",
            serde_json::to_string(&report).unwrap_or_else(|_| "<serialize>".into())
        ));
    }
    Ok(report)
}
