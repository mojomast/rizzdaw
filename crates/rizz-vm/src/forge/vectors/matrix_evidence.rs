//! Deterministic modulation-matrix section witnesses.

use super::super::control::{Gesture, LogicalRect, ScalarTransaction, rotary_control_begin};
use super::super::matrix::{
    MATRIX_SECTION_MAX_ROWS, MATRIX_SECTION_MINIMUM_WIDTH, MatrixModulationRangeView,
    MatrixSectionView, matrix_section_required_height, matrix_section_view,
};
use super::super::modulation::{ModulationRangePolarity, RouteField};
use super::super::{Draft, Target, json};
use serde::Serialize;

/// Serialized witnesses for preset versus effective signed-depth presentation.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MatrixDepthPresentationVectorReport {
    pub neutral_preset_depth_text: String,
    pub neutral_effective_depth_text: String,
    pub neutral_display_text: String,
    pub neutral_effective_line_text: String,
    pub neutral_preset_line_text: String,
    pub neutral_accessibility_value: String,
    pub overridden_preset_depth_text: String,
    pub overridden_effective_depth_text: String,
    pub overridden_display_text: String,
    pub overridden_effective_line_text: String,
    pub overridden_preset_line_text: String,
    pub overridden_accessibility_value: String,
}

/// One exact modulation-range witness. The nested view is serialized in full
/// so consumers can compare endpoint text, normalized positions, clipping,
/// polarity, inversion and accessibility without reimplementing conversion.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MatrixRangeVectorCase {
    pub id: &'static str,
    pub range: MatrixModulationRangeView,
}

/// Machine-readable evidence for the cohesive modulation-matrix section.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MatrixSectionVectorReport {
    pub compact: MatrixSectionView,
    pub expanded: MatrixSectionView,
    pub narrow_width_rejected: bool,
    pub short_height_rejected: bool,
    pub default_add_slot: u64,
    pub source_choice_count: usize,
    pub via_choice_count: usize,
    pub destination_choice_count: usize,
    pub exact_edit_values: [String; 4],
    pub depth_presentation: MatrixDepthPresentationVectorReport,
    pub negative_depth_normalized: f64,
    pub range_cases: Vec<MatrixRangeVectorCase>,
    pub invalid_range_depth_edit_rejected: bool,
    pub invalid_range_depth_edit_preserved: bool,
    pub removal_cleared_route_and_override: bool,
    pub cancel_restored_opening_patch: bool,
    pub depth_cancel_restored_implicit_representation: bool,
    pub depth_cancel_restored_readout: String,
    pub full_matrix_rows: usize,
    pub full_matrix_full: bool,
    pub full_matrix_add_hidden: bool,
    pub full_matrix_status: String,
    pub full_matrix_last_remove_focus_order: usize,
    pub full_matrix_add_after_removal_slot: Option<u64>,
    pub invalid_source_rejected: bool,
    pub invalid_via_rejected: bool,
    pub invalid_destination_rejected: bool,
    pub invalid_depth_rejected: bool,
    pub invalid_slot_rejected: bool,
    pub duplicate_slots_rejected: bool,
    pub invalid_input_preserved_patch: bool,
    pub compact_hit_geometry_valid: bool,
    pub expanded_hit_geometry_valid: bool,
    pub compact_focus_orders: Vec<usize>,
    pub unordered_file_slot_order: Vec<u64>,
    pub unordered_file_focus_order_valid: bool,
    pub semantic_contract: &'static str,
}

fn overlaps(a: LogicalRect, b: LogicalRect) -> bool {
    a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
}

fn inside(outer: LogicalRect, inner: LogicalRect) -> bool {
    inner.x >= outer.x
        && inner.y >= outer.y
        && inner.right() <= outer.right() + 0.001
        && inner.bottom() <= outer.bottom() + 0.001
        && inner.width > 0.
        && inner.height > 0.
}

fn hit_geometry_valid(view: &MatrixSectionView) -> bool {
    let mut interactive = Vec::new();
    for row in &view.rows {
        let row_rects = [
            row.source.bounds,
            row.via.bounds,
            row.destination.bounds,
            row.depth.bounds,
            row.depth_detail_bounds,
            row.remove.bounds,
        ];
        if !inside(row.bounds, row.bounds)
            || row_rects.iter().any(|rect| !inside(row.bounds, *rect))
            || row_rects.iter().enumerate().any(|(index, rect)| {
                row_rects
                    .iter()
                    .skip(index + 1)
                    .any(|other| overlaps(*rect, *other))
            })
        {
            return false;
        }
        interactive.extend(row_rects);
    }
    if interactive.iter().enumerate().any(|(index, rect)| {
        interactive
            .iter()
            .skip(index + 1)
            .any(|other| overlaps(*rect, *other))
    }) {
        return false;
    }
    if let Some(add) = &view.add_route
        && (add.bounds.bottom() > view.frame.required_height + 0.001
            || interactive.iter().any(|rect| overlaps(*rect, add.bounds)))
    {
        return false;
    }
    true
}

fn route(slot: u64, source: &str, dest: &str, depth: f64) -> serde_json::Value {
    json!({"slot":slot,"source":source,"dest":dest,"depth":depth})
}

fn matrix_range_case(
    target: Target,
    id: &'static str,
    patch: serde_json::Value,
) -> Result<MatrixRangeVectorCase, String> {
    let draft = Draft::new(target, patch)?;
    let height = matrix_section_required_height(true, 1, true);
    let view = matrix_section_view(&draft, 300., height)?;
    let range = view
        .rows
        .first()
        .map(|row| row.depth.range.clone())
        .ok_or_else(|| format!("matrix range case {id} has no route"))?;
    Ok(MatrixRangeVectorCase { id, range })
}

fn invalid_direct_routes_preserve_patch(draft: &mut Draft) -> (bool, bool, bool, bool, bool) {
    let before = draft.patch().clone();
    let invalid_source = draft
        .route(1, Some(route(1, "not-a-source", "filter1.cutoff", 0.)))
        .is_err();
    let invalid_destination = draft
        .route(1, Some(route(1, "lfo1", "not.a.destination", 0.)))
        .is_err();
    let invalid_depth = draft
        .route(1, Some(route(1, "lfo1", "filter1.cutoff", 1.5)))
        .is_err();
    let invalid_slot = draft
        .route(0, Some(route(0, "lfo1", "filter1.cutoff", 0.)))
        .is_err();
    let preserved = draft.patch() == &before;
    (
        invalid_source,
        invalid_destination,
        invalid_depth,
        invalid_slot,
        preserved,
    )
}

/// Validate matrix geometry, exact choices, bipolar depth, removal, full and
/// invalid matrices, cancellation and exact canonical patch restoration.
pub fn validate_matrix_section_vectors(
    target: Target,
) -> Result<MatrixSectionVectorReport, String> {
    let mut draft = Draft::new(target, json!({"version":1,"set":{}}))?;
    let opening_patch = draft.patch().clone();
    let default_add_slot = draft
        .first_free_route_slot()
        .ok_or("empty matrix has no add slot")?;
    draft.set_route_present(default_add_slot, true)?;

    let compact_height = matrix_section_required_height(true, 1, true);
    let compact = matrix_section_view(&draft, 300., compact_height)?;
    let expanded_height = matrix_section_required_height(false, 1, true);
    let expanded = matrix_section_view(&draft, 800., expanded_height)?;
    let narrow_width_rejected =
        matrix_section_view(&draft, MATRIX_SECTION_MINIMUM_WIDTH - 1., compact_height).is_err();
    let short_height_rejected = matrix_section_view(&draft, 300., compact_height - 1.).is_err();
    if !narrow_width_rejected || !short_height_rejected {
        return Err("matrix geometry rejection mismatch".into());
    }
    let first = compact
        .rows
        .first()
        .ok_or("matrix default route row is missing")?;
    if first.source.value != "lfo1"
        || first.via.value != "none"
        || first.destination.value != "filter1.cutoff"
        || first.depth.value_text != "0.000"
        || first.depth.preset_depth_text != "+0.000"
        || first.depth.effective_depth_text != "+0.000"
        || first.depth.display_text != "+0.000 · same as preset"
        || first.depth.effective_line_text != "effective +0.000"
        || first.depth.preset_line_text != "same as preset"
        || first.depth.accessibility_label != "Matrix slot 1 · Depth"
        || first.depth.accessibility_value != "depth plus 0.000, same as preset depth"
    {
        return Err(format!("matrix neutral route mismatch: {first:?}"));
    }

    draft.set_route_field(1, RouteField::Source, Some("lfo2"))?;
    draft.set_route_field(1, RouteField::Via, Some("macro1"))?;
    draft.set_route_field(1, RouteField::Destination, Some("osc1.pos"))?;
    let depth_key = "matrix.1.depth";
    let mut depth_edit =
        ScalarTransaction::begin(&draft, depth_key).ok_or("missing matrix depth transaction")?;
    depth_edit.change(&mut draft, Gesture::Type("-0.25".into()))?;
    depth_edit.commit(&mut draft)?;
    let edited_height = matrix_section_required_height(true, 1, true);
    let edited = matrix_section_view(&draft, 300., edited_height)?;
    let edited_row = edited
        .rows
        .first()
        .ok_or("edited matrix route row is missing")?;
    let exact_edit_values = [
        edited_row.source.value.clone(),
        edited_row.via.value.clone(),
        edited_row.destination.value.clone(),
        edited_row.depth.value_text.clone(),
    ];
    if exact_edit_values != ["lfo2", "macro1", "osc1.pos", "-0.250"] {
        return Err(format!(
            "matrix exact edit values mismatch: {exact_edit_values:?}"
        ));
    }
    if edited_row.depth.preset_depth_text != "+0.000"
        || edited_row.depth.effective_depth_text != "-0.250"
        || edited_row.depth.display_text != "effective -0.250 · preset +0.000"
        || edited_row.depth.effective_line_text != "effective -0.250"
        || edited_row.depth.preset_line_text != "preset +0.000"
        || edited_row.depth.accessibility_value
            != "effective depth minus 0.250, preset depth plus 0.000"
    {
        return Err(format!(
            "matrix depth presentation mismatch: {:?}",
            edited_row.depth
        ));
    }
    let negative_depth_normalized = edited_row.depth.normalized;
    if (negative_depth_normalized - 0.375).abs() > 1e-9 {
        return Err("matrix bipolar depth normalized mismatch".into());
    }

    let upper_clip_patch = json!({
        "version":1,
        "set":{"filter1.cutoff":0.8,"matrix.1.depth":0.75},
        "route":[{"slot":1,"source":"lfo1","dest":"filter1.cutoff","depth":0.2}]
    });
    let mut invalid_range_draft = Draft::new(target, upper_clip_patch.clone())?;
    let invalid_range_before = invalid_range_draft.patch().clone();
    let mut invalid_range_transaction = ScalarTransaction::begin(&invalid_range_draft, depth_key)
        .ok_or("missing matrix range depth transaction")?;
    let invalid_range_depth_edit_rejected = invalid_range_transaction
        .change(&mut invalid_range_draft, Gesture::Type("2".into()))
        .is_err();
    let invalid_range_depth_edit_preserved = invalid_range_draft.patch() == &invalid_range_before;
    drop(invalid_range_transaction);

    let upper_clip = matrix_range_case(target, "accepted-depth-upper-clip", upper_clip_patch)?;
    let lower_clip = matrix_range_case(
        target,
        "accepted-depth-lower-clip",
        json!({
            "version":1,
            "set":{"filter1.cutoff":0.2,"matrix.1.depth":0.75},
            "route":[{"slot":1,"source":"lfo1","dest":"filter1.cutoff","depth":0.2}]
        }),
    )?;
    let inverted = matrix_range_case(
        target,
        "inverted-bipolar-route",
        json!({
            "version":1,
            "set":{"osc1.pos":0.5},
            "route":[{"slot":1,"source":"lfo1","dest":"osc1.pos","depth":-0.25}]
        }),
    )?;
    let zero_depth = matrix_range_case(
        target,
        "zero-depth",
        json!({
            "version":1,
            "set":{},
            "route":[{"slot":1,"source":"lfo1","dest":"filter1.cutoff","depth":0.0}]
        }),
    )?;
    let self_routed = matrix_range_case(
        target,
        "self-routed-bipolar-lfo",
        json!({
            "version":1,
            "set":{"osc1.pos":0.5},
            "route":[{"slot":1,"source":"lfo1","via":"lfo1","dest":"osc1.pos","depth":1.0}]
        }),
    )?;
    let key_floor = matrix_range_case(
        target,
        "key-lowest-note-floor",
        json!({
            "version":1,
            "set":{"osc1.pos":0.4},
            "route":[{"slot":1,"source":"key","dest":"osc1.pos","depth":0.5}]
        }),
    )?;
    let range_cases = vec![
        upper_clip,
        lower_clip,
        inverted,
        zero_depth,
        self_routed,
        key_floor,
    ];
    let [
        upper_clip,
        lower_clip,
        inverted,
        zero_depth,
        self_routed,
        key_floor,
    ] = &range_cases[..]
    else {
        return Err("matrix range case count mismatch".into());
    };
    if upper_clip.range.low_text != "158.87 Hz"
        || upper_clip.range.high_text != "20.000 kHz"
        || upper_clip.range.display_text != "158.87Hz–20.000kHz"
        || upper_clip.range.direction_display_text != "bipolar"
        || upper_clip.range.clipping_display_text != "upper clipped"
        || (upper_clip.range.low_normalized - 0.3).abs() > 1e-12
        || upper_clip.range.high_normalized != 1.
        || upper_clip.range.low_clipped
        || !upper_clip.range.high_clipped
        || (upper_clip.range.effective_depth - 0.5).abs() > 1e-12
        || upper_clip.range.inverted
        || upper_clip.range.polarity != ModulationRangePolarity::Bipolar
        || !upper_clip
            .range
            .accessibility_text
            .contains("accepted effective depth plus 0.500")
        || !upper_clip
            .range
            .accessibility_text
            .contains("upper extent is clipped at the destination maximum")
    {
        return Err(format!(
            "matrix upper-clipped range mismatch: {:?}",
            upper_clip.range
        ));
    }
    if lower_clip.range.low_text != "20.00 Hz"
        || lower_clip.range.high_text != "2.518 kHz"
        || lower_clip.range.display_text != "20.00Hz–2.518kHz"
        || lower_clip.range.low_normalized != 0.
        || (lower_clip.range.high_normalized - 0.7).abs() > 1e-12
        || (lower_clip.range.effective_depth - 0.5).abs() > 1e-12
        || lower_clip.range.clipping_display_text != "lower clipped"
        || !lower_clip.range.low_clipped
        || lower_clip.range.high_clipped
        || !lower_clip
            .range
            .accessibility_text
            .contains("lower extent is clipped at the destination minimum")
    {
        return Err(format!(
            "matrix lower-clipped range mismatch: {:?}",
            lower_clip.range
        ));
    }
    if inverted.range.low_text != "0.250"
        || inverted.range.high_text != "0.750"
        || inverted.range.display_text != "0.250–0.750"
        || inverted.range.direction_display_text != "bipolar inverted"
        || inverted.range.clipping_display_text != "extents unclipped"
        || (inverted.range.effective_depth + 0.25).abs() > 1e-12
        || !inverted.range.inverted
        || inverted.range.low_clipped
        || inverted.range.high_clipped
        || !inverted
            .range
            .accessibility_text
            .contains("The negative depth inverts modulation direction.")
    {
        return Err(format!(
            "matrix inverted range mismatch: {:?}",
            inverted.range
        ));
    }
    if zero_depth.range.base_text != "1.000 kHz"
        || zero_depth.range.low_text != "1.000 kHz"
        || zero_depth.range.high_text != "1.000 kHz"
        || zero_depth.range.display_text != "1.000kHz–1.000kHz"
        || zero_depth.range.direction_display_text != "bipolar zero depth"
        || zero_depth.range.clipping_display_text != "extents unclipped"
        || zero_depth.range.effective_depth != 0.
        || zero_depth.range.low_normalized != zero_depth.range.high_normalized
        || zero_depth.range.low_clipped
        || zero_depth.range.high_clipped
        || !zero_depth
            .range
            .accessibility_text
            .contains("Zero depth produces no modulation travel.")
    {
        return Err(format!(
            "matrix zero-depth range mismatch: {:?}",
            zero_depth.range
        ));
    }
    if self_routed.range.low_text != "0.500"
        || self_routed.range.high_text != "1.000"
        || self_routed.range.display_text != "0.500–1.000"
        || self_routed.range.direction_display_text != "positive-going"
        || self_routed.range.clipping_display_text != "upper clipped"
        || (self_routed.range.amount_low - 0.).abs() > 1e-12
        || (self_routed.range.amount_high - 1.).abs() > 1e-12
        || self_routed.range.polarity != ModulationRangePolarity::Positive
        || self_routed.range.low_clipped
        || !self_routed.range.high_clipped
    {
        return Err(format!(
            "matrix self-routed range mismatch: {:?}",
            self_routed.range
        ));
    }
    if key_floor.range.low_text != "0.096"
        || key_floor.range.high_text != "0.900"
        || key_floor.range.display_text != "0.096–0.900"
        || key_floor.range.direction_display_text != "bipolar"
        || key_floor.range.clipping_display_text != "extents unclipped"
        || (key_floor.range.amount_low + 48. / 79.).abs() > 1e-12
        || (key_floor.range.amount_high - 1.).abs() > 1e-12
        || key_floor.range.low_clipped
        || key_floor.range.high_clipped
    {
        return Err(format!(
            "matrix key-floor range mismatch: {:?}",
            key_floor.range
        ));
    }
    if !invalid_range_depth_edit_rejected || !invalid_range_depth_edit_preserved {
        return Err("matrix range invalid depth edit mismatch".into());
    }

    let invalid_source_field = draft
        .set_route_field(1, RouteField::Source, Some("not-a-source"))
        .is_err();
    let invalid_via_field = draft
        .set_route_field(1, RouteField::Via, Some("not-a-via"))
        .is_err();
    let invalid_destination_field = draft
        .set_route_field(1, RouteField::Destination, Some("not.a.destination"))
        .is_err();
    if !invalid_source_field || !invalid_via_field || !invalid_destination_field {
        return Err("matrix invalid exact choice was accepted".into());
    }
    let (
        invalid_source_rejected,
        invalid_destination_rejected,
        invalid_depth_rejected,
        invalid_slot_rejected,
        invalid_input_preserved_patch,
    ) = invalid_direct_routes_preserve_patch(&mut draft);
    if !invalid_source_rejected
        || !invalid_destination_rejected
        || !invalid_depth_rejected
        || !invalid_slot_rejected
        || !invalid_input_preserved_patch
    {
        return Err("matrix invalid route validation mismatch".into());
    }
    let duplicate_patch = json!({
        "version":1,
        "set":{},
        "route":[
            route(1,"lfo1","filter1.cutoff",0.),
            route(1,"lfo2","filter1.cutoff",0.),
        ]
    });
    let duplicate_slots_rejected = Draft::new(target, duplicate_patch).is_err();
    if !duplicate_slots_rejected {
        return Err("duplicate matrix slots were accepted".into());
    }

    draft.set_route_present(1, false)?;
    let removal_cleared_route_and_override =
        draft.routes().is_empty() && draft.patch()["set"].get(depth_key).is_none();
    if !removal_cleared_route_and_override {
        return Err("matrix removal did not clear route and depth override".into());
    }
    draft.cancel();
    let cancel_restored_opening_patch = draft.patch() == &opening_patch;
    if !cancel_restored_opening_patch {
        return Err("matrix cancellation did not restore the opening patch".into());
    }

    let mut depth_cancel_draft = Draft::new(target, json!({"version":1,"set":{}}))?;
    depth_cancel_draft.route(1, Some(route(1, "lfo1", "filter1.cutoff", 0.32)))?;
    let depth_cancel_before = depth_cancel_draft.patch().clone();
    let mut depth_cancel = rotary_control_begin(&depth_cancel_draft, depth_key)
        .ok_or("missing matrix depth rotary transaction")?;
    depth_cancel.change(&mut depth_cancel_draft, Gesture::Type("0.60".into()))?;
    depth_cancel.cancel(&mut depth_cancel_draft)?;
    let depth_cancel_restored_readout = depth_cancel_draft
        .plain(depth_key)
        .map(|value| format!("{value:.3}"))
        .ok_or("missing restored matrix depth")?;
    let depth_cancel_restored_implicit_representation = depth_cancel_draft.patch()
        == &depth_cancel_before
        && depth_cancel_draft.patch()["set"].get(depth_key).is_none()
        && depth_cancel_restored_readout == "0.320";
    if !depth_cancel_restored_implicit_representation {
        return Err("matrix depth cancellation representation mismatch".into());
    }

    let mut full_draft = Draft::new(target, json!({"version":1,"set":{}}))?;
    for slot in 1..=MATRIX_SECTION_MAX_ROWS {
        full_draft.set_route_present(slot as u64, true)?;
    }
    let full_height = matrix_section_required_height(false, MATRIX_SECTION_MAX_ROWS, false);
    let full_view = matrix_section_view(&full_draft, 800., full_height)?;
    let full_matrix_last_remove_focus_order = full_view
        .rows
        .last()
        .map(|row| row.remove.focus_order)
        .unwrap_or_default();
    if !full_view.full
        || full_view.rows.len() != MATRIX_SECTION_MAX_ROWS
        || full_view.add_route.is_some()
        || full_matrix_last_remove_focus_order != 80
    {
        return Err("full matrix view mismatch".into());
    }
    full_draft.set_route_present(16, false)?;
    let full_matrix_add_after_removal_slot = full_draft.first_free_route_slot();
    if full_matrix_add_after_removal_slot != Some(16) {
        return Err("matrix slot reuse after removal mismatch".into());
    }

    let compact_focus_orders = compact
        .rows
        .first()
        .map(|row| {
            vec![
                row.source.focus_order,
                row.via.focus_order,
                row.destination.focus_order,
                row.depth.focus_order,
                row.remove.focus_order,
            ]
        })
        .unwrap_or_default();
    if compact_focus_orders != [1, 2, 3, 4, 5]
        || compact.add_route.as_ref().map(|button| button.focus_order) != Some(6)
    {
        return Err("matrix focus order mismatch".into());
    }
    let compact_hit_geometry_valid = hit_geometry_valid(&compact);
    let expanded_hit_geometry_valid = hit_geometry_valid(&expanded);
    if !compact_hit_geometry_valid || !expanded_hit_geometry_valid {
        return Err("matrix logical hit geometry mismatch".into());
    }

    let unordered_patch = json!({
        "version":1,
        "set":{},
        "route":[
            route(2,"lfo2","filter1.cutoff",0.),
            route(1,"lfo1","filter1.cutoff",0.),
        ]
    });
    let unordered_draft = Draft::new(target, unordered_patch)?;
    let unordered_height = matrix_section_required_height(false, 2, true);
    let unordered = matrix_section_view(&unordered_draft, 800., unordered_height)?;
    let unordered_file_slot_order = unordered
        .rows
        .iter()
        .map(|row| row.slot)
        .collect::<Vec<_>>();
    let unordered_file_focus_order_valid = unordered_file_slot_order == [1, 2]
        && unordered.rows.len() == 2
        && unordered.rows[0].source.focus_order == 1
        && unordered.rows[0].remove.focus_order == 5
        && unordered.rows[1].source.focus_order == 6
        && unordered.rows[1].remove.focus_order == 10
        && unordered
            .add_route
            .as_ref()
            .map(|button| button.focus_order)
            == Some(11);
    if !unordered_file_focus_order_valid {
        return Err("matrix unordered file slot/focus ordering mismatch".into());
    }

    let depth_presentation = MatrixDepthPresentationVectorReport {
        neutral_preset_depth_text: first.depth.preset_depth_text.clone(),
        neutral_effective_depth_text: first.depth.effective_depth_text.clone(),
        neutral_display_text: first.depth.display_text.clone(),
        neutral_effective_line_text: first.depth.effective_line_text.clone(),
        neutral_preset_line_text: first.depth.preset_line_text.clone(),
        neutral_accessibility_value: first.depth.accessibility_value.clone(),
        overridden_preset_depth_text: edited_row.depth.preset_depth_text.clone(),
        overridden_effective_depth_text: edited_row.depth.effective_depth_text.clone(),
        overridden_display_text: edited_row.depth.display_text.clone(),
        overridden_effective_line_text: edited_row.depth.effective_line_text.clone(),
        overridden_preset_line_text: edited_row.depth.preset_line_text.clone(),
        overridden_accessibility_value: edited_row.depth.accessibility_value.clone(),
    };
    Ok(MatrixSectionVectorReport {
        source_choice_count: first.source.choices.len(),
        via_choice_count: first.via.choices.len(),
        destination_choice_count: first.destination.choices.len(),
        compact,
        expanded,
        narrow_width_rejected,
        short_height_rejected,
        default_add_slot,
        exact_edit_values,
        depth_presentation,
        negative_depth_normalized,
        range_cases,
        invalid_range_depth_edit_rejected,
        invalid_range_depth_edit_preserved,
        removal_cleared_route_and_override,
        cancel_restored_opening_patch,
        depth_cancel_restored_implicit_representation,
        depth_cancel_restored_readout,
        full_matrix_rows: full_view.rows.len(),
        full_matrix_full: full_view.full,
        full_matrix_add_hidden: full_view.add_route.is_none(),
        full_matrix_status: full_view.status_text.clone(),
        full_matrix_last_remove_focus_order,
        full_matrix_add_after_removal_slot,
        invalid_source_rejected: invalid_source_rejected && invalid_source_field,
        invalid_via_rejected: invalid_via_field,
        invalid_destination_rejected: invalid_destination_rejected && invalid_destination_field,
        invalid_depth_rejected,
        invalid_slot_rejected,
        duplicate_slots_rejected,
        invalid_input_preserved_patch,
        compact_hit_geometry_valid,
        expanded_hit_geometry_valid,
        compact_focus_orders,
        unordered_file_slot_order,
        unordered_file_focus_order_valid,
        semantic_contract: "existing routes expose exact canonical source/via/destination choices, signed bipolar depth through ScalarTransaction, removal through set_route_present, and whole-draft cancellation; hosts own focus, pixels, undo and publication",
    })
}
