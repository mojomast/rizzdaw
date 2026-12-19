//! Tiny VM-only consumer exercise for the production osc1.pos logical control.
//! It uses no desktop, host, VST3 or platform-input dependency.

use rizz_core::{DeviceId, TrackId};
use rizz_vm::forge::control::{
    LogicalPoint, LogicalRect, OSC1_POSITION_KEY, OSC1_POSITION_PREFERRED_SIZE,
    ROTARY_HOST_BACKED_KEYS, ScalarGestureVisualState, ScalarSnapshot, osc1_position_begin,
    osc1_position_drag, osc1_position_hit, osc1_position_reset, osc1_position_type,
    osc1_position_view, rotary_control_begin, rotary_control_caption, rotary_control_flow_layout,
    rotary_control_layout, rotary_control_type, rotary_control_view, rotary_input_modifiers,
    rotary_playable_flow_layout, rotary_playable_flow_layout_auto,
};
use rizz_vm::forge::embedding::physical_to_logical_points;
use rizz_vm::forge::{Draft, Target};
use serde_json::{Value, json};

fn draft(value: f64) -> Result<Draft, String> {
    Draft::new(
        Target {
            track: TrackId::new(),
            slot: DeviceId::new(),
            revision: 1,
        },
        json!({"version":1,"set":{"osc1.pos":value},"route":[]}),
    )
}

fn view_json(view: &rizz_vm::forge::control::Osc1PositionView) -> Value {
    json!({
        "key": view.key,
        "normalized": view.normalized,
        "caption": view.text.caption,
        "value_text": view.text.value,
        "accessible_label": view.accessibility.label,
        "accessible_value": view.accessibility.value,
        "numeric_step": view.accessibility.numeric_step,
        "center": view.layout.center,
        "hit_region": view.layout.hit_region,
        "readout_rect": view.layout.readout_rect,
        "track_arc_points": view.paint.track_arc.points.len(),
        "value_arc_points": view.paint.value_arc.as_ref().map(|arc| arc.points.len()),
        "focus_ring": view.paint.focus_rect.is_some(),
    })
}

fn main() -> Result<(), String> {
    let mut draft = draft(0.5)?;
    let bounds = LogicalRect::new(
        0.,
        0.,
        OSC1_POSITION_PREFERRED_SIZE.width,
        OSC1_POSITION_PREFERRED_SIZE.height,
    );
    let layout = rotary_control_layout(bounds)?;
    assert!(osc1_position_hit(&layout, LogicalPoint::new(30., 44.)));

    let snapshot =
        ScalarSnapshot::bind(&draft, OSC1_POSITION_KEY).ok_or("missing osc1.pos snapshot")?;
    let initial = osc1_position_view(bounds, &snapshot, true, ScalarGestureVisualState::Idle)?;

    // Typed production input edits exactly to normalized/plain 0.62 and commits.
    let mut transaction = osc1_position_begin(&draft).ok_or("missing osc1.pos transaction")?;
    assert!(osc1_position_type(&mut transaction, &mut draft, "0.62")?);
    let commit = transaction.commit(&mut draft)?;
    let typed_plain = draft
        .value(OSC1_POSITION_KEY)
        .and_then(|value| value.as_f64())
        .unwrap();
    let committed = ScalarSnapshot::bind(&draft, OSC1_POSITION_KEY)
        .and_then(|snapshot| {
            osc1_position_view(bounds, &snapshot, true, ScalarGestureVisualState::Idle).ok()
        })
        .ok_or("missing committed osc1.pos view")?;

    // A host-originated refresh replaces the visible snapshot while no gesture
    // is active. The view is read-only here, so it cannot echo the old value back.
    draft.set_plain(OSC1_POSITION_KEY, 0.4)?;
    let refreshed = ScalarSnapshot::bind(&draft, OSC1_POSITION_KEY)
        .and_then(|snapshot| {
            osc1_position_view(bounds, &snapshot, false, ScalarGestureVisualState::Idle).ok()
        })
        .ok_or("missing refreshed osc1.pos view")?;

    // Coarse/fine drag and reset mutate through one transaction; cancellation
    // restores the exact host-visible representation before that gesture.
    let mut transaction = osc1_position_begin(&draft).ok_or("missing drag transaction")?;
    assert!(osc1_position_drag(
        &mut transaction,
        &mut draft,
        18.,
        0.,
        false
    )?);
    let coarse = draft
        .value(OSC1_POSITION_KEY)
        .and_then(|value| value.as_f64())
        .unwrap();
    assert!(osc1_position_drag(
        &mut transaction,
        &mut draft,
        -180.,
        0.,
        true
    )?);
    let fine = draft
        .value(OSC1_POSITION_KEY)
        .and_then(|value| value.as_f64())
        .unwrap();
    assert!(osc1_position_reset(&mut transaction, &mut draft)?);
    let reset = draft
        .value(OSC1_POSITION_KEY)
        .and_then(|value| value.as_f64())
        .unwrap();
    let cancel = transaction.cancel(&mut draft)?;
    let after_cancel = draft
        .value(OSC1_POSITION_KEY)
        .and_then(|value| value.as_f64())
        .unwrap();

    // A host refresh during an open gesture invalidates that transaction; the
    // consumer must drop focus/gesture state instead of writing stale state back.
    let transaction = osc1_position_begin(&draft).ok_or("missing invalidation transaction")?;
    draft.set_plain(OSC1_POSITION_KEY, 0.7)?;
    let stale_error = transaction.validate(&draft).unwrap_err();

    // Geometry is logical-point geometry before host scale. At 1.25x, 75
    // physical pixels are the same 60 logical points and produce identical layout.
    let logical_width =
        physical_to_logical_points(75., Some(1.25)).ok_or("invalid physical width")?;
    let scaled_bounds =
        LogicalRect::new(0., 0., logical_width, OSC1_POSITION_PREFERRED_SIZE.height);
    assert_eq!(rotary_control_layout(scaled_bounds)?, layout);
    let minimum_layout = rotary_control_layout(LogicalRect::new(
        0.,
        0.,
        rizz_vm::forge::control::OSC1_POSITION_MINIMUM_SIZE.width,
        rizz_vm::forge::control::OSC1_POSITION_MINIMUM_SIZE.height,
    ))?;

    // The additive generic rotary contract covers the oscillator/filter/voice
    // continuous scalars without changing the stable osc1.pos entry points.
    draft.set_plain("filter1.cutoff", 1000.)?;
    let filter_snapshot =
        ScalarSnapshot::bind(&draft, "filter1.cutoff").ok_or("missing cutoff snapshot")?;
    let filter_view = rotary_control_view(
        bounds,
        &filter_snapshot,
        false,
        ScalarGestureVisualState::Idle,
    )?;
    let mut transaction =
        rotary_control_begin(&draft, "filter1.cutoff").ok_or("missing cutoff transaction")?;
    assert!(rotary_control_type(
        &mut transaction,
        &mut draft,
        "1.25 kHz"
    )?);
    transaction.commit(&mut draft)?;
    let filter_plain = draft.plain("filter1.cutoff").unwrap();
    let mut transaction =
        rotary_control_begin(&draft, "glide.time").ok_or("missing glide transaction")?;
    assert!(rotary_control_type(&mut transaction, &mut draft, "0.25")?);
    transaction.commit(&mut draft)?;
    let glide_plain = draft.plain("glide.time").unwrap();
    let discrete_rejected = rotary_control_begin(&draft, "filter1.mode").is_none();
    let mut host_backed_surface = Vec::new();
    for key in ROTARY_HOST_BACKED_KEYS {
        let caption = rotary_control_caption(key).ok_or("missing host-backed caption")?;
        let control = rizz_vm::forge::control::ScalarControl::bind(&draft, key)
            .ok_or("missing host-backed control")?;
        host_backed_surface.push(json!({
            "key": key,
            "caption": caption,
            "default_or_current_readout": control.readout(),
            "numeric_step": control.normalized_step(),
        }));
    }
    let compact_flow = rotary_control_flow_layout(1280., 7, true)?;
    let narrow_flow = rotary_control_flow_layout(300., 7, true)?;
    let expanded_flow = rotary_control_flow_layout(1280., 7, false)?;
    let playable_narrow_flow = rotary_playable_flow_layout(300., true)?;
    let playable_auto_wide = rotary_playable_flow_layout_auto(600., 448.)?;
    let reserved_modifier = rotary_input_modifiers(false, true, false, false);
    let fine_modifier = rotary_input_modifiers(true, false, false, false);

    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "component": "osc1_position_view",
            "coordinates": "logical points before host scale",
            "initial": view_json(&initial),
            "typed_commit": {
                "result": commit,
                "plain": typed_plain,
                "view": view_json(&committed),
            },
            "host_refresh_without_feedback": view_json(&refreshed),
            "transaction_inputs": {
                "coarse_drag_to": coarse,
                "fine_cumulative_drag_to": fine,
                "reset_to": reset,
                "cancel": cancel,
                "after_cancel": after_cancel,
            },
            "stale_focus_invalidation": stale_error,
            "generic_rotary_scalars": {
                "filter_cutoff_label": filter_view.accessibility.label,
                "filter_cutoff_after_typed_1_25_khz": filter_plain,
                "glide_time_after_typed_0_25_seconds": glide_plain,
                "discrete_choice_rejected": discrete_rejected,
            },
            "a12_host_backed_surface": {
                "keys": host_backed_surface,
                "compact_flow_1280": compact_flow,
                "narrow_flow_300": narrow_flow,
                "expanded_flow_1280": expanded_flow,
                "playable_narrow_flow_300": playable_narrow_flow,
                "playable_auto_600x448": playable_auto_wide,
                "control_modifier_classification": reserved_modifier,
                "shift_modifier_classification": fine_modifier,
            },
            "responsive_geometry": {
                "preferred_size": [OSC1_POSITION_PREFERRED_SIZE.width, OSC1_POSITION_PREFERRED_SIZE.height],
                "minimum_size": [rizz_vm::forge::control::OSC1_POSITION_MINIMUM_SIZE.width, rizz_vm::forge::control::OSC1_POSITION_MINIMUM_SIZE.height],
                "minimum_diameter": minimum_layout.diameter,
                "unit_and_nonunit_scale_layout_identical": true,
            },
        }))
        .map_err(|error| error.to_string())?
    );
    Ok(())
}
