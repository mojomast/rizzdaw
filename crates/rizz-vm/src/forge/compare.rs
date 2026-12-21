//! Host-neutral compare/restore state for a draft and its loaded patch.
//!
//! Compare mode is inspection state only. Entering it never mutates the
//! draft, restoring exits inspection without canceling edits, and neither
//! action emits [`super::Action::Apply`]. Hosts own focus chrome, input
//! routing, undo and publication.
use super::{Draft, DraftPreview, Target};
use crate::forge::control::ScalarControl;
use rizz_dsp::forge::params::{DESCRIPTORS, RATE_PATTERNS};
use serde::Serialize;
use std::collections::BTreeSet;

const MAX_DETAIL_ROWS: usize = 8;

/// Canonical concise compare-entry label.
pub const DRAFT_COMPARE_LABEL: &str = "Compare loaded patch";
/// Canonical concise restore label. Restore exits inspection only.
pub const DRAFT_COMPARE_RESTORE_LABEL: &str = "Back to draft";

/// Inspection phase for one editor-session compare interaction.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub enum DraftComparePhase {
    /// Controls represent the editable local draft.
    #[default]
    Draft,
    /// Compare feedback represents the loaded patch. This is read-only
    /// inspection state; the draft itself is unchanged.
    LoadedPatch,
}

/// One scalar difference using canonical units and exact choice labels.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DraftCompareValueChange {
    pub key: &'static str,
    pub loaded: String,
    pub draft: String,
}

/// Owned visual/accessibility view of the compare control.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DraftCompareView {
    pub phase: DraftComparePhase,
    /// Compare entry is enabled only while semantic or representation-local
    /// changes exist. Restore remains available for the whole compare phase.
    pub compare_enabled: bool,
    pub compare_label: String,
    pub restore_label: String,
    /// Restore is the first control inside the compare surface. Hosts merge
    /// this local ring into their page traversal without skipping it.
    pub restore_focus_order: u32,
    pub modified: bool,
    pub scalar_change_count: usize,
    pub route_change_count: usize,
    /// Structural LFO rate-pattern differences. These live outside scalar
    /// descriptors and matrix routes, but are still audible patch topology.
    pub rate_pattern_change_count: usize,
    pub preset_identity_changed: bool,
    pub changes: Vec<DraftCompareValueChange>,
    pub omitted_change_count: usize,
    pub status_text: String,
    pub accessibility_text: String,
    pub compare_revision: u64,
}

/// Session-local compare/restore state. It deliberately stores no patch copy;
/// the loaded patch is borrowed from the draft only while presenting compare
/// feedback, so entering compare cannot rewrite or replace the draft.
#[derive(Clone, Debug, Default)]
pub struct DraftCompare {
    phase: DraftComparePhase,
    target: Option<Target>,
    captured_edit_revision: u64,
    compare_revision: u64,
}

impl DraftCompare {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn phase(&self) -> DraftComparePhase {
        self.phase
    }

    pub fn comparing(&self) -> bool {
        self.phase == DraftComparePhase::LoadedPatch
    }

    /// Incremented when compare mode is entered or exited. Hosts use this to
    /// rebuild compare-specific focus and accessibility state.
    pub fn compare_revision(&self) -> u64 {
        self.compare_revision
    }

    fn validate_target(&self, draft: &Draft) -> Result<(), String> {
        if let Some(target) = self.target
            && (target.track != draft.target().track || target.slot != draft.target().slot)
        {
            return Err("Forge compare session belongs to a different target".into());
        }
        Ok(())
    }

    fn bind_target(&mut self, draft: &Draft) {
        if self.target.is_none() {
            self.target = Some(draft.target());
        }
    }

    /// Exit compare mode when a newer local edit arrives or the host reopens
    /// this instrument at a new document revision. Either transition makes the
    /// current draft authoritative again; it is not a patch restore and does
    /// not mutate the document. A different track or slot remains an error.
    pub fn sync(&mut self, draft: &Draft) -> Result<bool, String> {
        let revision_changed = self
            .target
            .is_some_and(|target| target.revision != draft.target().revision);
        self.validate_target(draft)?;
        self.bind_target(draft);
        if revision_changed {
            self.target = Some(draft.target());
            self.captured_edit_revision = draft.edit_revision();
            if self.comparing() {
                self.phase = DraftComparePhase::Draft;
                self.compare_revision = self.compare_revision.wrapping_add(1);
                return Ok(true);
            }
            return Ok(false);
        }
        if self.comparing() && draft.edit_revision() != self.captured_edit_revision {
            self.phase = DraftComparePhase::Draft;
            self.compare_revision = self.compare_revision.wrapping_add(1);
            return Ok(true);
        }
        Ok(false)
    }

    /// Enter read-only loaded-patch inspection. Returns `false` when there is
    /// no local modification to compare. A repeated compare request is
    /// idempotent and does not advance the compare revision.
    pub fn begin(&mut self, draft: &Draft) -> Result<bool, String> {
        self.sync(draft)?;
        if self.comparing() {
            return Ok(true);
        }
        if !draft.dirty() {
            return Ok(false);
        }
        self.captured_edit_revision = draft.edit_revision();
        self.phase = DraftComparePhase::LoadedPatch;
        self.compare_revision = self.compare_revision.wrapping_add(1);
        Ok(true)
    }

    /// Restore the editable draft as the interaction subject. This only exits
    /// compare mode: it never cancels edits, applies the draft or swaps patch
    /// memory. Returns `false` when the session was already showing the draft.
    pub fn restore(&mut self, draft: &Draft) -> Result<bool, String> {
        self.validate_target(draft)?;
        self.bind_target(draft);
        if !self.comparing() {
            return Ok(false);
        }
        self.phase = DraftComparePhase::Draft;
        self.compare_revision = self.compare_revision.wrapping_add(1);
        Ok(true)
    }

    /// Borrow the patch currently being inspected. In compare mode this is
    /// the immutable loaded patch; otherwise it is the editable draft patch.
    /// The returned preview has the same hard serialization bound as ordinary
    /// draft previews and remains control/UI-thread data only.
    pub fn preview<'a>(&mut self, draft: &'a Draft) -> Result<DraftPreview<'a>, String> {
        self.sync(draft)?;
        let patch = if self.comparing() {
            draft.original()
        } else {
            draft.patch()
        };
        Ok(DraftPreview {
            target: draft.target(),
            edit_revision: draft.edit_revision(),
            patch,
        })
    }

    /// Build an owned compare view. Rebuilding is control/UI-thread work and
    /// uses canonical descriptor formatting; no DSP or audio state is read.
    pub fn view(&mut self, draft: &Draft) -> Result<DraftCompareView, String> {
        self.sync(draft)?;
        let original = Draft::new(draft.target(), draft.original().clone())?;
        let mut changes = Vec::new();
        let mut scalar_change_count = 0usize;
        for descriptor in &DESCRIPTORS {
            let Some(loaded) = ScalarControl::bind(&original, descriptor.key) else {
                continue;
            };
            let Some(current) = ScalarControl::bind(draft, descriptor.key) else {
                continue;
            };
            if loaded.value() != current.value() {
                scalar_change_count += 1;
                if changes.len() < MAX_DETAIL_ROWS {
                    changes.push(DraftCompareValueChange {
                        key: descriptor.key,
                        loaded: loaded.readout(),
                        draft: current.readout(),
                    });
                }
            }
        }

        let route_change_count = changed_route_slots(&original, draft).len();
        let rate_pattern_change_count = RATE_PATTERNS
            .iter()
            .filter(|key| {
                !rate_patterns_semantically_equal(
                    draft.original()["set"].get(*key),
                    draft.patch()["set"].get(*key),
                )
            })
            .count();
        let preset_identity_changed = draft.original().get("preset") != draft.patch().get("preset");
        let modified = draft.dirty();
        let omitted_change_count = scalar_change_count.saturating_sub(changes.len());
        let detail = if scalar_change_count == 0
            && route_change_count == 0
            && rate_pattern_change_count == 0
            && !preset_identity_changed
        {
            "representation-only local change".to_owned()
        } else {
            let mut parts = vec![
                format!(
                    "{scalar_change_count} scalar{}",
                    plural(scalar_change_count)
                ),
                format!("{route_change_count} route{}", plural(route_change_count)),
            ];
            if rate_pattern_change_count > 0 {
                parts.push(format!(
                    "{rate_pattern_change_count} rate pattern{}",
                    plural(rate_pattern_change_count)
                ));
            }
            let metrics = parts.join(" and ");
            if preset_identity_changed {
                format!("preset identity, {metrics} changed")
            } else {
                format!("{metrics} changed")
            }
        };
        let phase_text = if self.comparing() {
            "Inspecting loaded patch"
        } else {
            "Editing current draft"
        };
        let status_text = format!("{phase_text} · {detail}");
        let accessibility_text = if self.comparing() {
            format!(
                "{status_text}. Back to draft returns to editing without changing, canceling or applying the patch."
            )
        } else if modified {
            format!("{status_text}. Compare loaded patch is available.")
        } else {
            "No local Forge patch changes to compare".to_owned()
        };
        Ok(DraftCompareView {
            phase: self.phase,
            compare_enabled: modified && !self.comparing(),
            compare_label: if self.comparing() {
                "Loaded patch".into()
            } else {
                DRAFT_COMPARE_LABEL.into()
            },
            restore_label: DRAFT_COMPARE_RESTORE_LABEL.into(),
            restore_focus_order: 1,
            modified,
            scalar_change_count,
            route_change_count,
            rate_pattern_change_count,
            preset_identity_changed,
            changes,
            omitted_change_count,
            status_text,
            accessibility_text,
            compare_revision: self.compare_revision,
        })
    }
}

/// Whether the loaded-vs-draft difference list has edits or the patch is
/// clean. A filtered view with zero matches is still `Edited` when unfiltered
/// edits exist; the match count carries the filter outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PatchDiffState {
    Clean,
    Edited,
}

/// One edited control in canonical registry order. Values are effective
/// patch values: when a side carries no explicit override, the wire and text
/// are the implicit descriptor default and the matching `_explicit` flag is
/// false. Physical values are canonical denormalized units for continuous
/// controls, the integer itself for integer controls, and absent for
/// choice/boolean controls whose wire already is the physical identity.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PatchDiffRowView {
    pub key: &'static str,
    pub section_title: &'static str,
    pub section_caption: &'static str,
    pub old_wire: serde_json::Value,
    pub new_wire: serde_json::Value,
    pub old_explicit: bool,
    pub new_explicit: bool,
    pub old_physical: Option<f64>,
    pub new_physical: Option<f64>,
    pub old_text: String,
    pub new_text: String,
    pub text: String,
    pub accessibility_text: String,
}

/// Rows of one canonical control section in stable `ControlSection::ALL`
/// order. Empty-after-filter sections are omitted entirely so hosts never
/// render hollow group headers.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PatchDiffGroupView {
    pub section_title: &'static str,
    pub section_caption: &'static str,
    pub row_count: usize,
    pub rows: Vec<PatchDiffRowView>,
}

/// Filterable, section-grouped loaded-vs-edited control difference list.
/// Read-only inspection: building the view never mutates the draft. Matrix
/// route slots and LFO rate-pattern objects are audible patch topology but
/// are not control rows; compare-mode count evidence covers them and hosts
/// must not expect them here.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PatchDiffView {
    pub state: PatchDiffState,
    pub query: String,
    pub total_edits: usize,
    pub matched_edits: usize,
    pub group_count: usize,
    pub groups: Vec<PatchDiffGroupView>,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

const PATCH_DIFF_QUERY_LIMIT: usize = 256;

fn patch_diff_side_text(explicit: bool, readout: String) -> String {
    if explicit {
        readout
    } else {
        format!("{readout} (default)")
    }
}

/// Build the filterable grouped difference list. `query` is host-supplied
/// raw text: trimmed, then matched case-insensitively as a substring of the
/// canonical key, the concise section title or the spoken section caption.
/// Empty query matches every edited control.
pub fn patch_diff_view(
    draft: &Draft,
    query: &str,
    bounds: super::control::LogicalRect,
) -> Result<PatchDiffView, String> {
    let query = query.trim();
    if query.len() > PATCH_DIFF_QUERY_LIMIT {
        return Err(format!(
            "Forge patch diff query must be at most {PATCH_DIFF_QUERY_LIMIT} characters"
        ));
    }
    let needle = query.to_lowercase();
    let matches = |key: &str, title: &str, caption: &str| {
        needle.is_empty()
            || key.to_lowercase().contains(&needle)
            || title.to_lowercase().contains(&needle)
            || caption.to_lowercase().contains(&needle)
    };
    let original = Draft::new(draft.target(), draft.original().clone())?;
    let mut rows = Vec::new();
    for descriptor in &DESCRIPTORS {
        if descriptor.key.starts_with("matrix.") {
            continue;
        }
        let Some(section) = super::control::control_section(descriptor.key) else {
            continue;
        };
        let Some(loaded) = ScalarControl::bind(&original, descriptor.key) else {
            continue;
        };
        let Some(current) = ScalarControl::bind(draft, descriptor.key) else {
            continue;
        };
        if loaded.value() == current.value() {
            continue;
        }
        let old_explicit = draft.original()["set"].get(descriptor.key).is_some();
        let new_explicit = draft.patch()["set"].get(descriptor.key).is_some();
        let old_text = loaded.readout();
        let new_text = current.readout();
        let old_side = patch_diff_side_text(old_explicit, old_text.clone());
        let new_side = patch_diff_side_text(new_explicit, new_text.clone());
        rows.push(PatchDiffRowView {
            key: descriptor.key,
            section_title: section.title(),
            section_caption: section.accessibility_caption(),
            old_wire: loaded.value().clone(),
            new_wire: current.value().clone(),
            old_explicit,
            new_explicit,
            old_physical: physical_diff_value(descriptor, loaded.value()),
            new_physical: physical_diff_value(descriptor, current.value()),
            old_text: old_text.clone(),
            new_text: new_text.clone(),
            text: format!("{} · {old_side} → {new_side}", descriptor.key),
            accessibility_text: format!(
                "{} · {} changed from {old_side} to {new_side}",
                section.accessibility_caption(),
                descriptor.key
            ),
        });
    }
    let total_edits = rows.len();
    // Groups emit in stable `ControlSection::ALL` order regardless of where
    // the first edited key of a section happens to sit in the registry.
    let mut groups: Vec<PatchDiffGroupView> = Vec::new();
    for section in super::control::ControlSection::ALL {
        let section_rows: Vec<_> = rows
            .iter()
            .filter(|row| {
                super::control::control_section(row.key) == Some(section)
                    && matches(row.key, row.section_title, row.section_caption)
            })
            .cloned()
            .collect();
        if !section_rows.is_empty() {
            groups.push(PatchDiffGroupView {
                section_title: section.title(),
                section_caption: section.accessibility_caption(),
                row_count: section_rows.len(),
                rows: section_rows,
            });
        }
    }
    let matched_edits = groups.iter().map(|group| group.rows.len()).sum();
    let state = if total_edits == 0 {
        PatchDiffState::Clean
    } else {
        PatchDiffState::Edited
    };
    let text = match state {
        PatchDiffState::Clean => "patch clean · no edited controls".to_owned(),
        PatchDiffState::Edited if needle.is_empty() => {
            format!("{total_edits} edited controls")
        }
        PatchDiffState::Edited => {
            format!("{matched_edits} of {total_edits} edited controls match `{query}`")
        }
    };
    let accessibility_text = match state {
        PatchDiffState::Clean => {
            "No edited controls: the draft matches the loaded patch. This inspection is read-only and does not modify the patch.".to_owned()
        }
        PatchDiffState::Edited => {
            let group_summary = groups
                .iter()
                .map(|group| format!("{} in {}", group.rows.len(), group.section_caption))
                .collect::<Vec<_>>()
                .join(", ");
            let filter_sentence = if needle.is_empty() {
                String::new()
            } else if matched_edits == 0 {
                format!(" No edited controls match the filter `{query}`; {total_edits} edits exist unfiltered.")
            } else {
                format!(" Filtered by `{query}`.")
            };
            let listing = if matched_edits == 0 {
                String::new()
            } else {
                format!(" Groups: {group_summary}.")
            };
            format!(
                "{total_edits} edited controls differ from the loaded patch.{filter_sentence}{listing} Values marked default are implicit descriptor defaults without an explicit override. Matrix routes and rate patterns are not control rows and are not listed here. This inspection is read-only and does not modify the patch."
            )
        }
    };
    Ok(PatchDiffView {
        state,
        query: query.to_owned(),
        total_edits,
        matched_edits,
        group_count: groups.len(),
        groups,
        text,
        accessibility_text,
        bounds,
    })
}

fn physical_diff_value(
    descriptor: &'static rizz_dsp::forge::params::Descriptor,
    wire: &serde_json::Value,
) -> Option<f64> {
    use rizz_dsp::forge::params::Taper;
    match descriptor.taper {
        rizz_dsp::forge::params::Taper::Linear | rizz_dsp::forge::params::Taper::Log => {
            wire.as_f64().and_then(|x| descriptor.denormalize(x))
        }
        Taper::Integer => wire.as_f64(),
        Taper::Choice(_) => None,
    }
}

/// One effective matrix change group keyed by routing slot. Reassignment
/// (source or destination) is identified separately from depth, via and
/// enablement changes; enablement is the canonical effective-depth-nonzero
/// state, because an effective-depth-zero route is inert in playback. Depths
/// are canonical effective depths: a `matrix.N.depth` override replaces the
/// preset depth on whichever side carries it. The slot is the stable jump
/// target and never renumbers or reorders when the view is filtered.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MatrixRouteDiffRowView {
    pub slot: u64,
    pub added: bool,
    pub removed: bool,
    pub reassigned: bool,
    pub depth_changed: bool,
    pub via_changed: bool,
    pub enablement_changed: bool,
    pub old_source: Option<String>,
    pub new_source: Option<String>,
    pub old_dest: Option<String>,
    pub new_dest: Option<String>,
    pub old_via: Option<String>,
    pub new_via: Option<String>,
    pub old_effective_depth: Option<f64>,
    pub new_effective_depth: Option<f64>,
    pub old_enabled: bool,
    pub new_enabled: bool,
    pub jump_target: String,
    pub text: String,
    pub accessibility_text: String,
}

/// Filterable, slot-grouped effective matrix difference list.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MatrixRouteDiffView {
    pub state: PatchDiffState,
    pub total_changes: usize,
    pub matched_changes: usize,
    pub rows: Vec<MatrixRouteDiffRowView>,
    pub query: String,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

fn route_row_for(draft: &Draft, slot: u64) -> Option<serde_json::Value> {
    draft
        .routes()
        .iter()
        .find(|row| row["slot"].as_u64() == Some(slot))
        .cloned()
}

pub(crate) fn effective_route_depth(patch: &serde_json::Value, row: &serde_json::Value) -> f64 {
    let slot = row["slot"].as_u64().unwrap_or(0);
    let override_key = format!("matrix.{slot}.depth");
    if let Some(wire) = patch["set"].get(&override_key)
        && let Some(wire) = wire.as_f64()
    {
        // matrix.N.depth wires are normalized over -1..=1, so the physical
        // effective depth is wire × 2 − 1.
        return wire * 2. - 1.;
    }
    row["depth"].as_f64().unwrap_or(0.)
}

fn via_of(row: &serde_json::Value) -> Option<String> {
    row.get("via")
        .and_then(|value| value.as_str())
        .map(str::to_owned)
}

fn route_diff_depth_text(depth: Option<f64>) -> String {
    match depth {
        Some(depth) => format!("{depth:+.2}"),
        None => "·".into(),
    }
}

/// Read-only slot-grouped effective matrix difference list between the
/// loaded patch and the current draft. Filtering matches case-insensitively
/// across the slot, source, via and destination identities; it never
/// renumbers or reorders rows, so `jump_target` stays a stable host focus
/// identity. Matrix routes are topology, not scalar controls; companion
/// control-level edits appear in `patch_diff_view` instead.
pub fn matrix_route_diff_view(
    draft: &Draft,
    query: &str,
    bounds: super::control::LogicalRect,
) -> Result<MatrixRouteDiffView, String> {
    let query = query.trim();
    if query.len() > PATCH_DIFF_QUERY_LIMIT {
        return Err(format!(
            "Forge matrix route diff query must be at most {PATCH_DIFF_QUERY_LIMIT} characters"
        ));
    }
    let needle = query.to_lowercase();
    let original = Draft::new(draft.target(), draft.original().clone())?;

    let mut slots = BTreeSet::new();
    for row in original.routes().iter().chain(draft.routes()) {
        if let Some(slot) = row["slot"].as_u64() {
            slots.insert(slot);
        }
    }

    let mut rows = Vec::new();
    for slot in slots {
        let old_row = route_row_for(&original, slot);
        let new_row = route_row_for(draft, slot);
        let override_key = format!("matrix.{slot}.depth");
        let override_changed =
            original.patch()["set"].get(&override_key) != draft.patch()["set"].get(&override_key);
        if old_row == new_row && !override_changed {
            continue;
        }
        let added = old_row.is_none() && new_row.is_some();
        let removed = old_row.is_some() && new_row.is_none();
        let field = |row: &Option<serde_json::Value>, key: &str| {
            row.as_ref()
                .and_then(|row| row[key].as_str().map(str::to_owned))
        };
        let old_source = field(&old_row, "source");
        let new_source = field(&new_row, "source");
        let old_dest = field(&old_row, "dest");
        let new_dest = field(&new_row, "dest");
        let old_via = old_row.as_ref().and_then(via_of);
        let new_via = new_row.as_ref().and_then(via_of);
        let old_depth = old_row
            .as_ref()
            .map(|row| effective_route_depth(original.patch(), row));
        let new_depth = new_row
            .as_ref()
            .map(|row| effective_route_depth(draft.patch(), row));
        let reassigned = !added && !removed && (old_source != new_source || old_dest != new_dest);
        let depth_changed = !added && !removed && old_depth != new_depth;
        let via_changed = !added && !removed && old_via != new_via;
        let old_enabled = old_depth.is_some_and(|depth| depth != 0.);
        let new_enabled = new_depth.is_some_and(|depth| depth != 0.);
        let enablement_changed =
            old_row.is_some() && new_row.is_some() && old_enabled != new_enabled;

        if !(added || removed || reassigned || depth_changed || via_changed || enablement_changed) {
            continue;
        }

        let route_label = |source: &Option<String>, dest: &Option<String>| {
            format!(
                "{}→{}",
                source.clone().unwrap_or_else(|| "·".into()),
                dest.clone().unwrap_or_else(|| "·".into())
            )
        };
        let mut detail = Vec::new();
        if added {
            detail.push(format!("added {}", route_label(&new_source, &new_dest)));
        }
        if removed {
            detail.push(format!("removed {}", route_label(&old_source, &old_dest)));
        }
        if reassigned {
            detail.push(format!(
                "reassigned {} to {}",
                route_label(&old_source, &old_dest),
                route_label(&new_source, &new_dest)
            ));
        }
        if depth_changed {
            detail.push(format!(
                "depth {}→{}",
                route_diff_depth_text(old_depth),
                route_diff_depth_text(new_depth)
            ));
        }
        if via_changed {
            detail.push(format!(
                "via {}→{}",
                old_via.clone().unwrap_or_else(|| "none".into()),
                new_via.clone().unwrap_or_else(|| "none".into())
            ));
        }
        if enablement_changed {
            detail.push(
                if new_enabled {
                    "route enabled"
                } else {
                    "route disabled"
                }
                .to_owned(),
            );
        }
        let jump_target = format!("matrix-slot-{slot}");
        let text = format!("slot {slot} · {}", detail.join(" · "));
        let accessibility_text = format!(
            "Matrix slot {slot}: {}. The jump target {jump_target} is stable while filtering.",
            detail.join("; ")
        );
        rows.push(MatrixRouteDiffRowView {
            slot,
            added,
            removed,
            reassigned,
            depth_changed,
            via_changed,
            enablement_changed,
            old_source,
            new_source,
            old_dest,
            new_dest,
            old_via,
            new_via,
            old_effective_depth: old_depth,
            new_effective_depth: new_depth,
            old_enabled,
            new_enabled,
            jump_target,
            text,
            accessibility_text,
        });
    }

    let total_changes = rows.len();
    if needle.is_empty() {
        // no filtering
    } else {
        rows.retain(|row| {
            let haystack = format!(
                "slot {} {} {} {} {} {} {}",
                row.slot,
                row.old_source.clone().unwrap_or_default(),
                row.new_source.clone().unwrap_or_default(),
                row.old_dest.clone().unwrap_or_default(),
                row.new_dest.clone().unwrap_or_default(),
                row.old_via.clone().unwrap_or_default(),
                row.new_via.clone().unwrap_or_default(),
            )
            .to_lowercase();
            haystack.contains(&needle)
        });
    }
    let matched_changes = rows.len();
    let state = if total_changes == 0 {
        PatchDiffState::Clean
    } else {
        PatchDiffState::Edited
    };
    let text = match state {
        PatchDiffState::Clean => "matrix clean · no route changes".to_owned(),
        PatchDiffState::Edited if needle.is_empty() => {
            format!("{total_changes} changed route slots")
        }
        PatchDiffState::Edited => {
            format!("{matched_changes} of {total_changes} changed route slots match `{query}`")
        }
    };
    let accessibility_text = match state {
        PatchDiffState::Clean => {
            "The modulation matrix is clean: no routing slot differs from the loaded patch."
                .to_owned()
        }
        PatchDiffState::Edited if matched_changes == 0 && !needle.is_empty() => format!(
            "No changed route slots match the filter `{query}`; {total_changes} changed slots exist unfiltered."
        ),
        PatchDiffState::Edited if needle.is_empty() => format!(
            "{total_changes} routing slots differ from the loaded patch, grouped by stable slot in ascending order. Reassignments are identified separately from depth, via and enablement changes."
        ),
        PatchDiffState::Edited => format!(
            "{matched_changes} of {total_changes} changed routing slots match the filter `{query}`. Slot jump targets are stable while filtering."
        ),
    };
    Ok(MatrixRouteDiffView {
        state,
        total_changes,
        matched_changes,
        rows,
        query: query.to_owned(),
        text,
        accessibility_text,
        bounds,
    })
}

fn rate_patterns_semantically_equal(
    loaded: Option<&serde_json::Value>,
    draft: Option<&serde_json::Value>,
) -> bool {
    match (loaded, draft) {
        (None, None) => true,
        (Some(loaded), Some(draft)) => {
            loaded["steps"] == draft["steps"]
                && loaded
                    .get("mode")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("reset")
                    == draft
                        .get("mode")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("reset")
        }
        _ => false,
    }
}

fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}

fn changed_route_slots(loaded: &Draft, draft: &Draft) -> Vec<u64> {
    let mut slots = BTreeSet::new();
    for row in loaded.routes().iter().chain(draft.routes()) {
        if let Some(slot) = row["slot"].as_u64() {
            slots.insert(slot);
        }
    }
    slots
        .into_iter()
        .filter(|slot| {
            let find = |draft: &Draft| {
                draft
                    .routes()
                    .iter()
                    .find(move |row| row["slot"] == *slot)
                    .cloned()
            };
            find(loaded) != find(draft)
        })
        .collect()
}
