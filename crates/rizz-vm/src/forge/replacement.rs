//! Host-neutral preset replacement confirmation state.
//!
//! The shared model decides whether activating a preset is a no-op, a safe
//! replacement, or a destructive replacement requiring confirmation. Hosts own
//! dialogs, focus chrome, input routing, undo and publication; confirmation
//! state stores only control-thread preset data.

use super::{Draft, FactoryModification, Preset, validate};
use rizz_dsp::forge::params::{DESCRIPTORS, RATE_PATTERNS};
use serde::Serialize;

/// Canonical origin classification shown before replacing the current sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum ReplacementOriginKind {
    /// The loaded patch semantically matches its factory preset.
    CleanFactoryLoad,
    /// The loaded patch is custom rather than a factory preset.
    AppliedCustomPatch,
    /// The loaded patch or local draft contains edits that replacement would discard.
    DirtyDraft,
}

/// Canonical replacement action for one explicit preset activation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum ReplacementAction {
    /// The activation is already represented by the current sound.
    NoopSamePreset,
    /// No confirmation is required; the host may select immediately.
    SelectNow,
    /// The host must ask before replacing the current sound.
    Confirm,
}

/// Owned assessment for one candidate preset activation.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ReplacementAssessment {
    pub action: ReplacementAction,
    pub origin_kind: ReplacementOriginKind,
    pub origin_name: String,
    pub candidate_name: String,
    pub origin_missing: bool,
    pub local_dirty: bool,
    pub title: String,
    pub body: String,
    pub accessibility_text: String,
    pub confirm_label: String,
    pub cancel_label: String,
    /// Cancellation is the safe default in host focus order.
    pub cancel_focus_order: u32,
    pub confirm_focus_order: u32,
}

/// Snapshot of the draft state relevant to replacement safety. Hosts capture
/// this before an audition/browse interaction because canonical preview may
/// deliberately mutate the working draft; the confirmation decision must still
/// use the pre-interaction dirty/origin state.
#[derive(Clone, Debug, PartialEq)]
pub struct ReplacementDraftSnapshot {
    target: super::Target,
    original: serde_json::Value,
    current: serde_json::Value,
    name: String,
    dirty: bool,
    edit_revision: u64,
}

impl ReplacementDraftSnapshot {
    pub fn capture(draft: &Draft) -> Self {
        Self {
            target: draft.target(),
            original: draft.original().clone(),
            current: draft.patch().clone(),
            name: draft.name().to_owned(),
            dirty: draft.dirty(),
            edit_revision: draft.edit_revision(),
        }
    }
}

/// Host-independent identity of the control that started replacement.
/// Hosts translate this identity to their own focus/row objects.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum ReplacementFocusTarget {
    /// A visible filtered preset row. `match_index` is host/browser-local.
    PresetRow {
        match_index: Option<usize>,
        preset_name: String,
    },
    /// The picker/button that opened preset selection.
    PresetPicker,
    /// The preset search field.
    PresetSearch,
}

/// Result of cancelling a pending replacement. The patch must be unchanged.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ReplacementCancellation {
    pub candidate_name: String,
    pub return_focus: ReplacementFocusTarget,
    pub accessibility_text: String,
}

#[derive(Clone, Debug)]
struct PendingReplacement {
    candidate: Preset,
    assessment: ReplacementAssessment,
    return_focus: ReplacementFocusTarget,
    subject_target: super::Target,
    subject_edit_revision: u64,
}

/// Session-local pending confirmation. A cancelled or confirmed prompt is
/// consumed exactly once; hosts own presentation and actual focus restoration.
#[derive(Clone, Debug, Default)]
pub struct ReplacementConfirmation {
    pending: Option<PendingReplacement>,
}

fn drafts_semantically_equal(
    target: super::Target,
    left: &serde_json::Value,
    right: &serde_json::Value,
) -> bool {
    let (Ok(left), Ok(right)) = (
        Draft::new(target, left.clone()),
        Draft::new(target, right.clone()),
    ) else {
        return false;
    };
    DESCRIPTORS
        .iter()
        .all(|descriptor| left.value(descriptor.key) == right.value(descriptor.key))
        && left.routes() == right.routes()
        && RATE_PATTERNS.iter().all(|key| {
            super::modulation::rate_pattern_values_equal(
                left.patch()["set"].get(key),
                right.patch()["set"].get(key),
            )
        })
}

fn patch_is_semantically_default(target: super::Target, patch: &serde_json::Value) -> bool {
    drafts_semantically_equal(target, patch, &serde_json::json!({"version":1,"set":{}}))
}

fn origin_text(kind: ReplacementOriginKind) -> &'static str {
    match kind {
        ReplacementOriginKind::CleanFactoryLoad => "clean factory load",
        ReplacementOriginKind::AppliedCustomPatch => "applied custom patch",
        ReplacementOriginKind::DirtyDraft => "dirty draft",
    }
}

/// Assess one explicit preset activation without mutating the draft.
fn assess_replacement_state(
    snapshot: &ReplacementDraftSnapshot,
    current_name: &str,
    current_patch: &serde_json::Value,
    candidate: &Preset,
    library: &[Preset],
) -> Result<ReplacementAssessment, String> {
    validate(&candidate.patch)?;
    let original = Draft::new(snapshot.target, snapshot.original.clone())?;
    let original_factory_state = original.factory_modification();
    let local_dirty = snapshot.dirty;
    let origin_name = original.name().to_owned();
    let origin_has_factory = rizz_dsp::forge::presets::find(&origin_name).is_some();
    let origin_library_patch = library
        .iter()
        .find(|preset| preset.name.eq_ignore_ascii_case(&origin_name))
        .map(|preset| &preset.patch);
    let origin_has_library_entry = origin_library_patch.is_some();
    let custom_library_differs = original_factory_state == FactoryModification::Custom
        && origin_library_patch.is_some_and(|patch| {
            !drafts_semantically_equal(snapshot.target, &snapshot.original, patch)
        });
    let origin_missing = !origin_has_factory && !origin_has_library_entry;
    let origin_kind = if local_dirty
        || original_factory_state == FactoryModification::Modified
        || custom_library_differs
    {
        ReplacementOriginKind::DirtyDraft
    } else if original_factory_state == FactoryModification::Unmodified {
        ReplacementOriginKind::CleanFactoryLoad
    } else {
        ReplacementOriginKind::AppliedCustomPatch
    };
    let same_sound = candidate.name == current_name
        && drafts_semantically_equal(snapshot.target, current_patch, &candidate.patch);

    let action = if same_sound {
        ReplacementAction::NoopSamePreset
    } else {
        match origin_kind {
            ReplacementOriginKind::DirtyDraft => ReplacementAction::Confirm,
            ReplacementOriginKind::CleanFactoryLoad => ReplacementAction::SelectNow,
            ReplacementOriginKind::AppliedCustomPatch => {
                if origin_missing
                    && !patch_is_semantically_default(snapshot.target, &snapshot.original)
                {
                    ReplacementAction::Confirm
                } else {
                    ReplacementAction::SelectNow
                }
            }
        }
    };

    let origin_label = origin_text(origin_kind);
    let (title, body) = match action {
        ReplacementAction::NoopSamePreset => (
            format!("{} is already current", candidate.name),
            format!(
                "{} is already the current sound; activating it again does not replace the draft.",
                candidate.name
            ),
        ),
        ReplacementAction::SelectNow => (
            format!("Replace with {}", candidate.name),
            match origin_kind {
                ReplacementOriginKind::CleanFactoryLoad => format!(
                    "{} is a clean factory load, so replacing it with {} does not discard local edits.",
                    origin_name, candidate.name
                ),
                ReplacementOriginKind::AppliedCustomPatch if origin_missing => format!(
                    "{} is a pristine custom patch without library origin; replacing it with {} does not discard edits.",
                    origin_name, candidate.name
                ),
                ReplacementOriginKind::AppliedCustomPatch => format!(
                    "{} is an applied custom patch available in the supplied library, so replacing it with {} does not discard local edits.",
                    origin_name, candidate.name
                ),
                ReplacementOriginKind::DirtyDraft => unreachable!(),
            },
        ),
        ReplacementAction::Confirm => {
            if origin_kind == ReplacementOriginKind::DirtyDraft {
                (
                    format!("Replace dirty draft with {}?", candidate.name),
                    if candidate.name == snapshot.name {
                        if local_dirty {
                            format!(
                                "{} has unapplied local changes. Reloading the same preset discards those changes.",
                                snapshot.name
                            )
                        } else if custom_library_differs {
                            format!(
                                "{} differs from the saved custom preset in the supplied library. Reloading that preset discards the edited sound.",
                                snapshot.name
                            )
                        } else {
                            format!(
                                "{} is already modified from the factory preset. Reloading the same preset discards that edited sound.",
                                snapshot.name
                            )
                        }
                    } else if local_dirty {
                        format!(
                            "{} is a dirty draft with unapplied changes. Replacing it with {} discards those changes.",
                            snapshot.name, candidate.name
                        )
                    } else if custom_library_differs {
                        format!(
                            "{} differs from the saved custom preset in the supplied library. Replacing it with {} discards the edited sound.",
                            snapshot.name, candidate.name
                        )
                    } else {
                        format!(
                            "{} is already modified from the factory preset. Replacing it with {} discards that edited sound.",
                            snapshot.name, candidate.name
                        )
                    },
                )
            } else {
                (
                    format!("Replace custom patch with {}?", candidate.name),
                    format!(
                        "{} is an applied custom patch whose origin is missing from the supplied preset library. Replacing it with {} can make the current sound impossible to reload.",
                        origin_name, candidate.name
                    ),
                )
            }
        }
    };
    let accessibility_text = match action {
        ReplacementAction::NoopSamePreset => body.clone(),
        ReplacementAction::SelectNow => {
            format!("{}. Origin classification: {}.", body, origin_label)
        }
        ReplacementAction::Confirm => format!(
            "{}. Origin classification: {}. Choose Keep current sound to cancel without changing the draft and return focus to the activating preset control, or Replace current sound to confirm.",
            body, origin_label
        ),
    };
    Ok(ReplacementAssessment {
        action,
        origin_kind,
        origin_name,
        candidate_name: candidate.name.clone(),
        origin_missing,
        local_dirty,
        title,
        body,
        accessibility_text,
        confirm_label: "Replace current sound".into(),
        cancel_label: "Keep current sound".into(),
        cancel_focus_order: 1,
        confirm_focus_order: 2,
    })
}

/// Assess an explicit activation against the pre-interaction origin while
/// using the live working draft for same-sound/no-op detection. This prevents
/// clean audition preview from becoming a false dirty draft, without trapping
/// reactivation of the pre-audition sound as a no-op.
pub fn assess_snapshot_current_replacement(
    snapshot: &ReplacementDraftSnapshot,
    current: &Draft,
    candidate: &Preset,
    library: &[Preset],
) -> Result<ReplacementAssessment, String> {
    assess_replacement_state(
        snapshot,
        current.name(),
        current.patch(),
        candidate,
        library,
    )
}

/// Assess an explicit activation when no separate audition snapshot exists.
pub fn assess_snapshot_replacement(
    snapshot: &ReplacementDraftSnapshot,
    candidate: &Preset,
    library: &[Preset],
) -> Result<ReplacementAssessment, String> {
    assess_replacement_state(
        snapshot,
        &snapshot.name,
        &snapshot.current,
        candidate,
        library,
    )
}

/// Assess the current draft directly. Hosts that support non-destructive
/// browsing/audition should prefer an explicitly captured
/// [`ReplacementDraftSnapshot`] from before the interaction.
pub fn assess_preset_replacement(
    draft: &Draft,
    candidate: &Preset,
    library: &[Preset],
) -> Result<ReplacementAssessment, String> {
    assess_snapshot_replacement(
        &ReplacementDraftSnapshot::capture(draft),
        candidate,
        library,
    )
}

impl ReplacementConfirmation {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn pending_view(&self) -> Option<&ReplacementAssessment> {
        self.pending.as_ref().map(|pending| &pending.assessment)
    }

    fn cancel_pending(
        pending: Option<PendingReplacement>,
        accessibility_text: &'static str,
    ) -> Option<ReplacementCancellation> {
        pending.map(|pending| ReplacementCancellation {
            candidate_name: pending.candidate.name,
            return_focus: pending.return_focus,
            accessibility_text: accessibility_text.into(),
        })
    }

    /// Cancel a pending prompt when the live draft identity or mutation
    /// revision no longer matches the activation-time subject. Hosts should
    /// call this once per control-frame before presenting the prompt; Apply,
    /// Cancel, undo/redo and session rebinding must never confirm a decision
    /// made for discarded state.
    pub fn cancel_if_subject_changed(
        &mut self,
        current: &Draft,
    ) -> Option<ReplacementCancellation> {
        let stale = self.pending.as_ref().is_some_and(|pending| {
            pending.subject_target != current.target()
                || pending.subject_edit_revision != current.edit_revision()
        });
        if stale {
            Self::cancel_pending(
                self.pending.take(),
                "Replacement confirmation discarded because the draft changed; no replacement was applied.",
            )
        } else {
            None
        }
    }

    /// Assess an explicit activation. Safe activations are returned for the
    /// caller's canonical browser selection path; destructive activations are
    /// stored pending without mutating the draft.
    pub fn request(
        &mut self,
        draft: &Draft,
        candidate: &Preset,
        library: &[Preset],
        return_focus: ReplacementFocusTarget,
    ) -> Result<ReplacementAssessment, String> {
        let snapshot = ReplacementDraftSnapshot::capture(draft);
        self.request_snapshot(&snapshot, candidate, library, return_focus)
    }

    /// Snapshot-aware activation request used when a host browse interaction
    /// may already have auditioned/mutated the working draft.
    pub fn request_snapshot(
        &mut self,
        snapshot: &ReplacementDraftSnapshot,
        candidate: &Preset,
        library: &[Preset],
        return_focus: ReplacementFocusTarget,
    ) -> Result<ReplacementAssessment, String> {
        if self.pending.is_some() {
            return Err("Forge preset replacement confirmation is already pending".into());
        }
        let assessment = assess_snapshot_replacement(snapshot, candidate, library)?;
        if assessment.action == ReplacementAction::Confirm {
            self.pending = Some(PendingReplacement {
                candidate: candidate.clone(),
                assessment: assessment.clone(),
                return_focus,
                subject_target: snapshot.target,
                subject_edit_revision: snapshot.edit_revision,
            });
        }
        Ok(assessment)
    }

    /// Snapshot-aware activation request which also uses the live working
    /// draft for same-sound detection. Hosts with audible preview should use
    /// this rather than treating the pre-audition sound as the current sound.
    pub fn request_snapshot_current(
        &mut self,
        snapshot: &ReplacementDraftSnapshot,
        current: &Draft,
        candidate: &Preset,
        library: &[Preset],
        return_focus: ReplacementFocusTarget,
    ) -> Result<ReplacementAssessment, String> {
        if self.pending.is_some() {
            return Err("Forge preset replacement confirmation is already pending".into());
        }
        let assessment =
            assess_snapshot_current_replacement(snapshot, current, candidate, library)?;
        if assessment.action == ReplacementAction::Confirm {
            self.pending = Some(PendingReplacement {
                candidate: candidate.clone(),
                assessment: assessment.clone(),
                return_focus,
                subject_target: current.target(),
                subject_edit_revision: current.edit_revision(),
            });
        }
        Ok(assessment)
    }

    /// Consume the pending candidate for confirmation. The caller must use
    /// the canonical browser/selection path so query and cursor semantics stay
    /// centralized. Returns `None` when no prompt is pending.
    pub fn confirm(&mut self) -> Option<Preset> {
        self.pending.take().map(|pending| pending.candidate)
    }

    /// Consume the pending prompt without selecting anything. The returned
    /// focus target is the same activation identity supplied to `request`.
    pub fn cancel(&mut self) -> Option<ReplacementCancellation> {
        Self::cancel_pending(
            self.pending.take(),
            "Replacement cancelled. The draft is unchanged; focus returns to the activating preset control.",
        )
    }

    /// Host focus loss or picker dismissal cancels replacement confirmation.
    pub fn blur(&mut self) -> Option<ReplacementCancellation> {
        self.cancel()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forge::Target;
    use rizz_core::{DeviceId, TrackId};
    use serde_json::json;

    fn target() -> Target {
        Target {
            track: TrackId::new(),
            slot: DeviceId::new(),
            revision: 1,
        }
    }

    fn factory(name: &str) -> Preset {
        Preset::from_factory(rizz_dsp::forge::presets::find(name).unwrap()).unwrap()
    }

    #[test]
    fn pristine_empty_custom_patch_does_not_prompt_for_first_preset() {
        let draft = Draft::new(target(), json!({"version":1,"set":{}})).unwrap();
        let candidate = factory("Wobble 1/8T");
        let assessment = assess_preset_replacement(&draft, &candidate, &[]).unwrap();
        assert_eq!(assessment.action, ReplacementAction::SelectNow);
        assert_eq!(
            assessment.origin_kind,
            ReplacementOriginKind::AppliedCustomPatch
        );
        assert!(assessment.origin_missing);
    }
}
