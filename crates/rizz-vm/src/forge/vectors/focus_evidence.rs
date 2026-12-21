//! Deterministic logical focus traversal witnesses.

use super::super::Target;
use super::super::focus::{
    FocusDirection, FocusItem, FocusSection, focus_after_section_change, focusable_order,
    initial_modal_focus, modal_return_focus, traverse_focus, traverse_modal,
};
use super::super::lfo::{LfoRateContext, lfo_section_required_height, lfo1_section_view};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FocusTraversalVectorCase {
    pub id: &'static str,
    pub current_focus: Option<String>,
    pub direction: FocusDirection,
    pub next_focus: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FocusSectionMemoryVectorReport {
    pub first_entry_focus: Option<String>,
    pub restored_section_focus: Option<String>,
    pub memory_after_roundtrip: BTreeMap<String, String>,
    pub disabled_remembered_fallback: Option<String>,
    pub collapsed_remembered_fallback: Option<String>,
    pub collapsed_target_focus: Option<String>,
    pub unknown_target_rejected: bool,
    pub unknown_target_memory_unchanged: bool,
}

/// Machine-readable evidence for canonical logical focus traversal. Native
/// focus objects and key routing remain host-owned; these vectors pin the
/// shared ordering, skip and recovery semantics hosts must reproduce.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FocusTraversalVectorReport {
    pub main_sections: Vec<FocusSection>,
    pub main_focusable_order: Vec<String>,
    pub traversal_cases: Vec<FocusTraversalVectorCase>,
    pub no_focusable_returns_none: bool,
    pub modal_sections: Vec<FocusSection>,
    pub modal_initial_focus: Option<String>,
    pub modal_forward_cycle: Vec<Option<String>>,
    pub modal_backward_after_cancel: Option<String>,
    pub modal_exact_return: Option<String>,
    pub modal_collapsed_return_fallback: Option<String>,
    pub modal_unknown_return_fallback: Option<String>,
    pub section_memory: FocusSectionMemoryVectorReport,
    pub real_lfo_shape: String,
    pub real_lfo_sync: String,
    pub real_lfo_focusable_order: Vec<String>,
    pub real_lfo_width_disabled: bool,
    pub real_lfo_count_disabled: bool,
    pub real_lfo_forward_from_fade: Option<String>,
    pub real_lfo_backward_from_shape: Option<String>,
    pub duplicate_item_id_rejected: bool,
    pub duplicate_item_order_rejected: bool,
    pub zero_item_order_rejected: bool,
    pub semantic_contract: &'static str,
}

fn item(id: &str, order: usize) -> FocusItem {
    FocusItem::new(id, order)
}

fn main_focus_fixture() -> Vec<FocusSection> {
    vec![
        FocusSection::new(
            "oscillator-1",
            1,
            vec![
                item("osc1.table", 1),
                item("osc1.pos", 2),
                item("osc1.warp.mode", 3).collapsed(true),
                item("osc1.random", 4).enabled(false),
            ],
        ),
        FocusSection::new(
            "filter-1",
            2,
            vec![item("filter1.mode", 1), item("filter1.cutoff", 2)],
        )
        .collapsed(true),
        FocusSection::new(
            "envelope-1",
            3,
            vec![
                item("env1.attack", 1),
                item("env1.decay", 2).enabled(false),
                item("env1.release", 3),
            ],
        ),
    ]
}

fn modal_focus_fixture() -> Vec<FocusSection> {
    vec![FocusSection::new(
        "replacement-confirmation",
        1,
        vec![
            item("replacement.cancel", 1),
            item("replacement.confirm", 2),
        ],
    )]
}

fn traversal_case(
    sections: &[FocusSection],
    id: &'static str,
    current_focus: Option<&str>,
    direction: FocusDirection,
) -> Result<FocusTraversalVectorCase, String> {
    Ok(FocusTraversalVectorCase {
        id,
        current_focus: current_focus.map(str::to_owned),
        direction,
        next_focus: traverse_focus(sections, current_focus, direction)?,
    })
}

fn validate_section_memory(
    sections: &[FocusSection],
) -> Result<FocusSectionMemoryVectorReport, String> {
    let mut memory = BTreeMap::new();
    let first_entry_focus = focus_after_section_change(
        sections,
        &mut memory,
        "oscillator-1",
        Some("osc1.pos"),
        "envelope-1",
    )?;
    let restored_section_focus = focus_after_section_change(
        sections,
        &mut memory,
        "envelope-1",
        Some("env1.release"),
        "oscillator-1",
    )?;
    let memory_after_roundtrip = memory.clone();

    let mut disabled_sections = sections.to_vec();
    let oscillator = disabled_sections
        .iter_mut()
        .find(|section| section.id == "oscillator-1")
        .ok_or("missing oscillator focus fixture section")?;
    let pos = oscillator
        .items
        .iter_mut()
        .find(|item| item.id == "osc1.pos")
        .ok_or("missing oscillator focus fixture item")?;
    pos.enabled = false;
    let mut disabled_memory = memory_after_roundtrip.clone();
    let disabled_remembered_fallback = focus_after_section_change(
        &disabled_sections,
        &mut disabled_memory,
        "envelope-1",
        None,
        "oscillator-1",
    )?;

    let mut collapsed_item_sections = sections.to_vec();
    let oscillator = collapsed_item_sections
        .iter_mut()
        .find(|section| section.id == "oscillator-1")
        .ok_or("missing oscillator focus fixture section")?;
    let pos = oscillator
        .items
        .iter_mut()
        .find(|item| item.id == "osc1.pos")
        .ok_or("missing oscillator focus fixture item")?;
    pos.collapsed = true;
    let mut collapsed_item_memory = memory_after_roundtrip.clone();
    let collapsed_remembered_fallback = focus_after_section_change(
        &collapsed_item_sections,
        &mut collapsed_item_memory,
        "envelope-1",
        None,
        "oscillator-1",
    )?;

    let mut collapsed_memory = BTreeMap::new();
    let collapsed_target_focus = focus_after_section_change(
        sections,
        &mut collapsed_memory,
        "envelope-1",
        Some("env1.attack"),
        "filter-1",
    )?;
    let mut unknown_memory = BTreeMap::new();
    unknown_memory.insert("envelope-1".to_owned(), "env1.attack".to_owned());
    let unknown_memory_before = unknown_memory.clone();
    let unknown_result = focus_after_section_change(
        sections,
        &mut unknown_memory,
        "envelope-1",
        Some("env1.release"),
        "missing-section",
    );
    let unknown_target_rejected = unknown_result.is_err();
    let unknown_target_memory_unchanged = unknown_memory == unknown_memory_before;

    Ok(FocusSectionMemoryVectorReport {
        first_entry_focus,
        restored_section_focus,
        memory_after_roundtrip,
        disabled_remembered_fallback,
        collapsed_remembered_fallback,
        collapsed_target_focus,
        unknown_target_rejected,
        unknown_target_memory_unchanged,
    })
}

fn real_lfo_focus_section(target: Target) -> Result<(FocusSection, String, String), String> {
    let mut draft = super::fresh_vector_draft(target)?;
    super::commit_choice(&mut draft, "lfo1.shape", "sine")?;
    super::commit_choice(&mut draft, "lfo1.sync", "free")?;
    let height = lfo_section_required_height(false);
    let view = lfo1_section_view(&draft, 640., height, LfoRateContext::default())?;
    let shape_value = view.shape.value.clone();
    let sync_value = view.sync.value.clone();
    let mut items = vec![
        FocusItem::new(view.shape.key.clone(), view.shape.focus_order),
        FocusItem::new(view.sync.key.clone(), view.sync.focus_order),
        FocusItem::new(view.origin.key.clone(), view.origin.focus_order),
        FocusItem::new(view.global.key.clone(), view.global.focus_order),
        FocusItem::new(view.bipolar.key.clone(), view.bipolar.focus_order),
    ];
    items.extend(view.scalar_controls.iter().map(|control| {
        FocusItem::new(control.key.clone(), control.focus_order).enabled(control.enabled)
    }));
    Ok((
        FocusSection::new("lfo-1", 1, items),
        shape_value,
        sync_value,
    ))
}

/// Validate logical focus traversal across collapsed sections/items, disabled
/// controls, modal containment/return and section-change memory. This uses no
/// native toolkit focus objects and mutates no patch state.
pub fn validate_focus_traversal_vectors(
    target: Target,
) -> Result<FocusTraversalVectorReport, String> {
    let main_sections = main_focus_fixture();
    let main_focusable_order = focusable_order(&main_sections)?;
    let traversal_cases = vec![
        traversal_case(
            &main_sections,
            "forward-skips-collapsed-and-disabled",
            Some("osc1.pos"),
            FocusDirection::Forward,
        )?,
        traversal_case(
            &main_sections,
            "backward-skips-disabled",
            Some("env1.release"),
            FocusDirection::Backward,
        )?,
        traversal_case(
            &main_sections,
            "forward-wraps-end-to-start",
            Some("env1.release"),
            FocusDirection::Forward,
        )?,
        traversal_case(
            &main_sections,
            "backward-wraps-start-to-end",
            Some("osc1.table"),
            FocusDirection::Backward,
        )?,
        traversal_case(
            &main_sections,
            "collapsed-current-recovers-forward",
            Some("osc1.warp.mode"),
            FocusDirection::Forward,
        )?,
        traversal_case(
            &main_sections,
            "disabled-current-recovers-backward",
            Some("env1.decay"),
            FocusDirection::Backward,
        )?,
        traversal_case(
            &main_sections,
            "unknown-current-starts-first",
            Some("host.unknown"),
            FocusDirection::Forward,
        )?,
        traversal_case(
            &main_sections,
            "absent-current-backward-starts-last",
            None,
            FocusDirection::Backward,
        )?,
    ];

    let no_focusable_sections = vec![FocusSection::new(
        "empty",
        1,
        vec![
            item("empty.disabled", 1).enabled(false),
            item("empty.collapsed", 2).collapsed(true),
        ],
    )];
    let no_focusable_returns_none = traverse_focus(
        &no_focusable_sections,
        Some("empty.disabled"),
        FocusDirection::Forward,
    )?
    .is_none();

    let modal_sections = modal_focus_fixture();
    let modal_initial_focus = initial_modal_focus(&modal_sections)?;
    let modal_after_cancel = traverse_modal(
        &modal_sections,
        modal_initial_focus.as_deref(),
        FocusDirection::Forward,
    )?;
    let modal_after_confirm = traverse_modal(
        &modal_sections,
        modal_after_cancel.as_deref(),
        FocusDirection::Forward,
    )?;
    let modal_forward_cycle = vec![
        modal_initial_focus.clone(),
        modal_after_cancel,
        modal_after_confirm,
    ];
    let modal_backward_after_cancel = traverse_modal(
        &modal_sections,
        modal_initial_focus.as_deref(),
        FocusDirection::Backward,
    )?;
    let modal_exact_return =
        modal_return_focus(&main_sections, Some("osc1.pos"), FocusDirection::Forward)?;
    let modal_collapsed_return_fallback = modal_return_focus(
        &main_sections,
        Some("osc1.warp.mode"),
        FocusDirection::Forward,
    )?;
    let modal_unknown_return_fallback = modal_return_focus(
        &main_sections,
        Some("host.unknown"),
        FocusDirection::Forward,
    )?;

    let section_memory = validate_section_memory(&main_sections)?;

    let (lfo_section, real_lfo_shape, real_lfo_sync) = real_lfo_focus_section(target)?;
    let lfo_sections = vec![lfo_section];
    let real_lfo_focusable_order = focusable_order(&lfo_sections)?;
    let real_lfo_width_disabled = !lfo_sections[0]
        .items
        .iter()
        .find(|item| item.id == "lfo1.width")
        .ok_or("missing lfo width focus item")?
        .enabled;
    let real_lfo_count_disabled = !lfo_sections[0]
        .items
        .iter()
        .find(|item| item.id == "lfo1.count")
        .ok_or("missing lfo count focus item")?
        .enabled;
    let real_lfo_forward_from_fade =
        traverse_focus(&lfo_sections, Some("lfo1.fade"), FocusDirection::Forward)?;
    let real_lfo_backward_from_shape =
        traverse_focus(&lfo_sections, Some("lfo1.shape"), FocusDirection::Backward)?;

    let mut duplicate_id_sections = main_focus_fixture();
    duplicate_id_sections[0].items.push(item("osc1.table", 9));
    let duplicate_item_id_rejected =
        traverse_focus(&duplicate_id_sections, None, FocusDirection::Forward).is_err();
    let mut duplicate_order_sections = main_focus_fixture();
    duplicate_order_sections[0]
        .items
        .push(item("osc1.duplicate-order", 1));
    let duplicate_item_order_rejected =
        traverse_focus(&duplicate_order_sections, None, FocusDirection::Forward).is_err();
    let zero_order_sections = vec![FocusSection::new(
        "invalid",
        1,
        vec![item("invalid.zero", 0)],
    )];
    let zero_item_order_rejected =
        traverse_focus(&zero_order_sections, None, FocusDirection::Forward).is_err();

    let report = FocusTraversalVectorReport {
        main_sections,
        main_focusable_order,
        traversal_cases,
        no_focusable_returns_none,
        modal_sections,
        modal_initial_focus,
        modal_forward_cycle,
        modal_backward_after_cancel,
        modal_exact_return,
        modal_collapsed_return_fallback,
        modal_unknown_return_fallback,
        section_memory,
        real_lfo_shape,
        real_lfo_sync,
        real_lfo_focusable_order,
        real_lfo_width_disabled,
        real_lfo_count_disabled,
        real_lfo_forward_from_fade,
        real_lfo_backward_from_shape,
        duplicate_item_id_rejected,
        duplicate_item_order_rejected,
        zero_item_order_rejected,
        semantic_contract: "canonical logical focus order skips collapsed sections/items and disabled controls while retaining their positions for recovery; traversal wraps within the supplied surface, modal traversal is confined to the modal and close restores the activation target or a forward fallback from its original position; section changes restore remembered focus when available and yield no content focus for collapsed or empty sections; native focus objects, key routing, visual chrome and platform accessibility bridges remain host-owned",
    };

    let expected_order = vec![
        "osc1.table".to_owned(),
        "osc1.pos".to_owned(),
        "env1.attack".to_owned(),
        "env1.release".to_owned(),
    ];
    let expected_cases = [
        ("forward-skips-collapsed-and-disabled", Some("env1.attack")),
        ("backward-skips-disabled", Some("env1.attack")),
        ("forward-wraps-end-to-start", Some("osc1.table")),
        ("backward-wraps-start-to-end", Some("env1.release")),
        ("collapsed-current-recovers-forward", Some("env1.attack")),
        ("disabled-current-recovers-backward", Some("env1.attack")),
        ("unknown-current-starts-first", Some("osc1.table")),
        ("absent-current-backward-starts-last", Some("env1.release")),
    ];
    let cases_exact = report.traversal_cases.len() == expected_cases.len()
        && report
            .traversal_cases
            .iter()
            .zip(expected_cases)
            .all(|(case, (id, next))| case.id == id && case.next_focus.as_deref() == next);
    let modal_cycle_exact = report.modal_initial_focus.as_deref() == Some("replacement.cancel")
        && report.modal_forward_cycle.len() == 3
        && report.modal_forward_cycle[0].as_deref() == Some("replacement.cancel")
        && report.modal_forward_cycle[1].as_deref() == Some("replacement.confirm")
        && report.modal_forward_cycle[2].as_deref() == Some("replacement.cancel")
        && report.modal_backward_after_cancel.as_deref() == Some("replacement.confirm");
    let section_memory_exact = report.section_memory.first_entry_focus.as_deref()
        == Some("env1.attack")
        && report.section_memory.restored_section_focus.as_deref() == Some("osc1.pos")
        && report
            .section_memory
            .memory_after_roundtrip
            .get("oscillator-1")
            .map(String::as_str)
            == Some("osc1.pos")
        && report
            .section_memory
            .memory_after_roundtrip
            .get("envelope-1")
            .map(String::as_str)
            == Some("env1.release")
        && report
            .section_memory
            .disabled_remembered_fallback
            .as_deref()
            == Some("osc1.table")
        && report
            .section_memory
            .collapsed_remembered_fallback
            .as_deref()
            == Some("osc1.table")
        && report.section_memory.collapsed_target_focus.is_none()
        && report.section_memory.unknown_target_rejected
        && report.section_memory.unknown_target_memory_unchanged;
    let expected_lfo_order = [
        "lfo1.shape",
        "lfo1.sync",
        "lfo1.origin",
        "lfo1.global",
        "lfo1.bipolar",
        "lfo1.rate",
        "lfo1.fine",
        "lfo1.phase",
        "lfo1.delay",
        "lfo1.fade",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect::<Vec<_>>();

    if report.main_focusable_order != expected_order
        || !cases_exact
        || !report.no_focusable_returns_none
        || !modal_cycle_exact
        || report.modal_exact_return.as_deref() != Some("osc1.pos")
        || report.modal_collapsed_return_fallback.as_deref() != Some("env1.attack")
        || report.modal_unknown_return_fallback.as_deref() != Some("osc1.table")
        || !section_memory_exact
        || report.real_lfo_shape != "sine"
        || report.real_lfo_sync != "free"
        || report.real_lfo_focusable_order != expected_lfo_order
        || !report.real_lfo_width_disabled
        || !report.real_lfo_count_disabled
        || report.real_lfo_forward_from_fade.as_deref() != Some("lfo1.shape")
        || report.real_lfo_backward_from_shape.as_deref() != Some("lfo1.fade")
        || !report.duplicate_item_id_rejected
        || !report.duplicate_item_order_rejected
        || !report.zero_item_order_rejected
    {
        return Err(format!(
            "focus traversal vector semantic mismatch: {}",
            serde_json::to_string(&report).unwrap_or_else(|_| "<serialize>".into())
        ));
    }
    Ok(report)
}
