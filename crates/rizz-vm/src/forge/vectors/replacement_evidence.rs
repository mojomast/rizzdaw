//! Deterministic preset-replacement confirmation witnesses.

use super::super::browser::PresetBrowser;
use super::super::replacement::{
    ReplacementAction, ReplacementConfirmation, ReplacementDraftSnapshot, ReplacementFocusTarget,
    ReplacementOriginKind, assess_preset_replacement, assess_snapshot_current_replacement,
};
use super::super::{Draft, Preset, Target, json};
use serde::Serialize;

/// Machine-readable evidence for replacement confirmation decisions and cancellation.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ReplacementConfirmationVectorReport {
    pub case_count: usize,
    pub clean_factory_action: ReplacementAction,
    pub clean_factory_origin_kind: ReplacementOriginKind,
    pub clean_factory_origin_missing: bool,
    pub custom_available_action: ReplacementAction,
    pub custom_available_origin_kind: ReplacementOriginKind,
    pub custom_available_origin_missing: bool,
    pub edited_custom_available_action: ReplacementAction,
    pub edited_custom_available_origin_kind: ReplacementOriginKind,
    pub pristine_custom_action: ReplacementAction,
    pub missing_origin_action: ReplacementAction,
    pub missing_origin_kind: ReplacementOriginKind,
    pub missing_origin_missing: bool,
    pub missing_cancel_candidate: String,
    pub missing_cancel_focus: ReplacementFocusTarget,
    pub missing_cancel_preserves_patch: bool,
    pub missing_cancel_consumed_once: bool,
    pub pending_rejects_second_request: bool,
    pub subject_reset_cancels_pending: bool,
    pub subject_reset_consumes_candidate: bool,
    pub subject_reset_accessibility_text: String,
    pub applied_factory_rate_action: ReplacementAction,
    pub applied_factory_rate_origin_kind: ReplacementOriginKind,
    pub dirty_action: ReplacementAction,
    pub dirty_origin_kind: ReplacementOriginKind,
    pub dirty_cancel_preserves_patch: bool,
    pub same_clean_action: ReplacementAction,
    pub same_dirty_action: ReplacementAction,
    pub same_dirty_candidate: String,
    pub audition_baseline_action: ReplacementAction,
    pub audition_dirty_baseline_action: ReplacementAction,
    pub audition_original_reactivation_action: ReplacementAction,
    pub audition_current_same_action: ReplacementAction,
    pub confirm_returns_candidate_once: bool,
    pub confirmed_selection_applies_canonical_browser_choice: bool,
    pub semantic_contract: &'static str,
}

fn factory(name: &str) -> Preset {
    Preset::from_factory(rizz_dsp::forge::presets::find(name).unwrap()).unwrap()
}

fn custom(name: &str) -> Preset {
    Preset {
        name: name.into(),
        patch: json!({"version":1,"preset":name,"set":{"osc1.pos":0.25},"route":[]}),
        mappings: Vec::new(),
    }
}

/// Validate clean factory, applied custom, missing-origin, dirty-draft,
/// same-preset, confirmation consumption and cancellation/focus-return semantics.
pub fn validate_replacement_confirmation_vectors(
    target: Target,
) -> Result<ReplacementConfirmationVectorReport, String> {
    let wobble = factory("Wobble 1/8T");
    let deep = factory("Deep Diction");

    let clean_draft = Draft::new(target, wobble.patch.clone())?;
    let clean = assess_preset_replacement(&clean_draft, &deep, std::slice::from_ref(&wobble))?;

    let my_bass = custom("My Bass");
    let custom_draft = Draft::new(target, my_bass.patch.clone())?;
    let custom_available =
        assess_preset_replacement(&custom_draft, &wobble, std::slice::from_ref(&my_bass))?;

    let mut edited_custom_patch = my_bass.patch.clone();
    edited_custom_patch["set"]["osc1.pos"] = json!(0.5);
    let edited_custom_draft = Draft::new(target, edited_custom_patch)?;
    let edited_custom_available = assess_preset_replacement(
        &edited_custom_draft,
        &wobble,
        std::slice::from_ref(&my_bass),
    )?;

    let pristine = Draft::new(target, json!({"version":1,"set":{}}))?;
    let pristine_assessment = assess_preset_replacement(&pristine, &wobble, &[])?;

    let mut missing_state = ReplacementConfirmation::new();
    let missing_patch_before = custom_draft.patch().clone();
    let focus = ReplacementFocusTarget::PresetRow {
        match_index: Some(0),
        preset_name: wobble.name.clone(),
    };
    let missing = missing_state.request(&custom_draft, &wobble, &[], focus.clone())?;
    let missing_cancel_draft = Draft::new(target, my_bass.patch.clone())?;
    let missing_cancel = missing_state
        .cancel()
        .ok_or("missing-origin replacement cancellation missing")?;
    let missing_cancel_preserves_patch = missing_cancel_draft.patch() == &missing_patch_before;
    let missing_cancel_consumed_once = missing_state.cancel().is_none();

    let mut pending_guard_state = ReplacementConfirmation::new();
    let _ = pending_guard_state.request(&custom_draft, &wobble, &[], focus.clone())?;
    let pending_rejects_second_request = pending_guard_state
        .request(&custom_draft, &deep, &[], focus.clone())
        .is_err();

    let rate_factory_patch = rizz_dsp::forge::presets::ALL
        .iter()
        .filter_map(|factory| {
            let patch: serde_json::Value = serde_json::from_str(&factory.patch_json()).ok()?;
            let has_step = patch["set"]["lfo1.pattern"]["steps"]
                .as_array()
                .is_some_and(|steps| !steps.is_empty());
            has_step.then_some(patch)
        })
        .next()
        .ok_or("factory bank lacks a rate-pattern fixture")?;
    let mut applied_rate_patch = rate_factory_patch.clone();
    let first_step = &mut applied_rate_patch["set"]["lfo1.pattern"]["steps"][0];
    first_step["rate"] = if first_step["rate"] == json!("hold") {
        json!("1/8")
    } else {
        json!("hold")
    };
    let applied_rate_draft = Draft::new(target, applied_rate_patch)?;
    let applied_factory_rate =
        assess_preset_replacement(&applied_rate_draft, &deep, std::slice::from_ref(&wobble))?;

    let mut resettable_draft = Draft::new(target, wobble.patch.clone())?;
    resettable_draft.set_plain("filter1.cutoff", 7200.)?;
    let mut reset_state = ReplacementConfirmation::new();
    let reset_focus = ReplacementFocusTarget::PresetPicker;
    let reset_assessment = reset_state.request(
        &resettable_draft,
        &deep,
        std::slice::from_ref(&wobble),
        reset_focus.clone(),
    )?;
    resettable_draft.cancel();
    let subject_reset = reset_state
        .cancel_if_subject_changed(&resettable_draft)
        .ok_or("draft reset did not invalidate replacement confirmation")?;
    let subject_reset_cancels_pending = reset_assessment.action == ReplacementAction::Confirm
        && subject_reset.return_focus == reset_focus
        && reset_state.pending_view().is_none();
    let subject_reset_consumes_candidate = reset_state.confirm().is_none();

    let mut dirty_draft = Draft::new(target, wobble.patch.clone())?;
    dirty_draft.set_plain("filter1.cutoff", 8800.)?;
    let dirty_before = dirty_draft.patch().clone();
    let mut dirty_state = ReplacementConfirmation::new();
    let dirty = dirty_state.request(
        &dirty_draft,
        &deep,
        std::slice::from_ref(&wobble),
        ReplacementFocusTarget::PresetRow {
            match_index: Some(1),
            preset_name: deep.name.clone(),
        },
    )?;
    let dirty_cancel = dirty_state
        .cancel()
        .ok_or("dirty replacement cancellation missing")?;
    let dirty_cancel_preserves_patch = dirty_draft.patch() == &dirty_before
        && dirty_cancel.return_focus
            == ReplacementFocusTarget::PresetRow {
                match_index: Some(1),
                preset_name: deep.name.clone(),
            };

    let same_clean =
        assess_preset_replacement(&clean_draft, &wobble, std::slice::from_ref(&wobble))?;

    let mut same_dirty_state = ReplacementConfirmation::new();
    let same_dirty = same_dirty_state.request(
        &dirty_draft,
        &wobble,
        std::slice::from_ref(&wobble),
        ReplacementFocusTarget::PresetSearch,
    )?;

    let confirm_candidate = same_dirty_state
        .confirm()
        .ok_or("same-preset dirty confirmation missing")?;
    let confirm_returns_candidate_once =
        confirm_candidate.name == wobble.name && same_dirty_state.confirm().is_none();
    let mut confirm_draft = Draft::new(target, dirty_draft.patch().clone())?;
    confirm_draft.set_plain("osc1.pos", 0.75)?;
    let mut browser = PresetBrowser::new();
    browser.set_query("wobble");
    browser.choose(&mut confirm_draft, &confirm_candidate)?;
    let confirmed_selection_applies_canonical_browser_choice = confirm_draft.name() == wobble.name
        && confirm_draft.patch() == &wobble.patch
        && browser.query().is_empty();

    let mut audition_draft = Draft::new(target, wobble.patch.clone())?;
    let audition_baseline = ReplacementDraftSnapshot::capture(&audition_draft);
    audition_draft.select(&deep)?;
    let mut audition_state = ReplacementConfirmation::new();
    let audition_baseline = audition_state.request_snapshot(
        &audition_baseline,
        &deep,
        std::slice::from_ref(&wobble),
        ReplacementFocusTarget::PresetPicker,
    )?;

    let mut edited_before_audition = Draft::new(target, wobble.patch.clone())?;
    edited_before_audition.set_plain("osc1.pos", 0.62)?;
    let edited_audition_baseline = ReplacementDraftSnapshot::capture(&edited_before_audition);
    edited_before_audition.select(&deep)?;
    let mut edited_audition_state = ReplacementConfirmation::new();
    let audition_dirty_baseline = edited_audition_state.request_snapshot(
        &edited_audition_baseline,
        &deep,
        std::slice::from_ref(&wobble),
        ReplacementFocusTarget::PresetPicker,
    )?;

    let mut audition_current_draft = Draft::new(target, wobble.patch.clone())?;
    let audition_current_baseline = ReplacementDraftSnapshot::capture(&audition_current_draft);
    audition_current_draft.select(&deep)?;
    let audition_original_reactivation = assess_snapshot_current_replacement(
        &audition_current_baseline,
        &audition_current_draft,
        &wobble,
        std::slice::from_ref(&wobble),
    )?;
    let audition_current_same = assess_snapshot_current_replacement(
        &audition_current_baseline,
        &audition_current_draft,
        &deep,
        std::slice::from_ref(&wobble),
    )?;

    let report = ReplacementConfirmationVectorReport {
        case_count: 15,
        clean_factory_action: clean.action,
        clean_factory_origin_kind: clean.origin_kind,
        clean_factory_origin_missing: clean.origin_missing,
        custom_available_action: custom_available.action,
        custom_available_origin_kind: custom_available.origin_kind,
        custom_available_origin_missing: custom_available.origin_missing,
        edited_custom_available_action: edited_custom_available.action,
        edited_custom_available_origin_kind: edited_custom_available.origin_kind,
        pristine_custom_action: pristine_assessment.action,
        missing_origin_action: missing.action,
        missing_origin_kind: missing.origin_kind,
        missing_origin_missing: missing.origin_missing,
        missing_cancel_candidate: missing_cancel.candidate_name,
        missing_cancel_focus: missing_cancel.return_focus,
        missing_cancel_preserves_patch,
        missing_cancel_consumed_once,
        pending_rejects_second_request,
        subject_reset_cancels_pending,
        subject_reset_consumes_candidate,
        subject_reset_accessibility_text: subject_reset.accessibility_text,
        applied_factory_rate_action: applied_factory_rate.action,
        applied_factory_rate_origin_kind: applied_factory_rate.origin_kind,
        dirty_action: dirty.action,
        dirty_origin_kind: dirty.origin_kind,
        dirty_cancel_preserves_patch,
        same_clean_action: same_clean.action,
        same_dirty_action: same_dirty.action,
        same_dirty_candidate: same_dirty.candidate_name,
        audition_baseline_action: audition_baseline.action,
        audition_dirty_baseline_action: audition_dirty_baseline.action,
        audition_original_reactivation_action: audition_original_reactivation.action,
        audition_current_same_action: audition_current_same.action,
        confirm_returns_candidate_once,
        confirmed_selection_applies_canonical_browser_choice,
        semantic_contract: "explicit preset activation is a no-op only for the same live working sound; the pre-interaction snapshot determines origin and dirtiness, so clean factory and library-backed custom origins select immediately even after clean audition preview, while dirty drafts and non-default custom patches with missing origin require confirmation; cancellation is nonmutating and returns the activating focus identity",
    };

    if report.clean_factory_action != ReplacementAction::SelectNow
        || report.clean_factory_origin_kind != ReplacementOriginKind::CleanFactoryLoad
        || report.clean_factory_origin_missing
        || report.custom_available_action != ReplacementAction::SelectNow
        || report.custom_available_origin_kind != ReplacementOriginKind::AppliedCustomPatch
        || report.custom_available_origin_missing
        || report.edited_custom_available_action != ReplacementAction::Confirm
        || report.edited_custom_available_origin_kind != ReplacementOriginKind::DirtyDraft
        || report.pristine_custom_action != ReplacementAction::SelectNow
        || report.missing_origin_action != ReplacementAction::Confirm
        || report.missing_origin_kind != ReplacementOriginKind::AppliedCustomPatch
        || !report.missing_origin_missing
        || report.missing_cancel_candidate != wobble.name
        || report.missing_cancel_focus != focus
        || !report.missing_cancel_preserves_patch
        || !report.missing_cancel_consumed_once
        || !report.pending_rejects_second_request
        || !report.subject_reset_cancels_pending
        || !report.subject_reset_consumes_candidate
        || report.subject_reset_accessibility_text
            != "Replacement confirmation discarded because the draft changed; no replacement was applied."
        || report.applied_factory_rate_action != ReplacementAction::Confirm
        || report.applied_factory_rate_origin_kind != ReplacementOriginKind::DirtyDraft
        || report.dirty_action != ReplacementAction::Confirm
        || report.dirty_origin_kind != ReplacementOriginKind::DirtyDraft
        || !report.dirty_cancel_preserves_patch
        || report.same_clean_action != ReplacementAction::NoopSamePreset
        || report.same_dirty_action != ReplacementAction::Confirm
        || report.same_dirty_candidate != wobble.name
        || !report.confirm_returns_candidate_once
        || !report.confirmed_selection_applies_canonical_browser_choice
        || report.audition_baseline_action != ReplacementAction::SelectNow
        || report.audition_dirty_baseline_action != ReplacementAction::Confirm
        || report.audition_original_reactivation_action != ReplacementAction::SelectNow
        || report.audition_current_same_action != ReplacementAction::NoopSamePreset
    {
        return Err(format!(
            "replacement confirmation vector semantic mismatch: {}",
            serde_json::to_string(&report).unwrap_or_else(|_| "<serialize>".into())
        ));
    }
    Ok(report)
}
