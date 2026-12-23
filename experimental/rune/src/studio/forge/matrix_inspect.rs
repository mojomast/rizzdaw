//! Read-only destination-grouped inspection for the canonical Forge Matrix.
//! Rows come only from the bound draft through `matrix_section_view`; no
//! patch, DSP, mapping or automation state is duplicated or mutated.
use super::super::{Studio, fx};
use super::dock::{self, Dock};
use rizz_vm::forge::Draft;
use rizz_vm::forge::matrix::{
    MATRIX_SECTION_COMPACT_WIDTH, MATRIX_SECTION_MINIMUM_WIDTH, MatrixRouteRowView,
    MatrixSectionView, matrix_section_required_height, matrix_section_view,
};
use rizz_vm::forge::modulation::destinations;
use rizzdaw_rune::design::{CAPTION, LABEL, Tokens};
use rune::{El, Tx, col, row, text};

const INSPECTION_TITLE_HEIGHT: f32 = 18.;
const INSPECTION_GROUP_HEIGHT: f32 = 16.;
const INSPECTION_ROW_HEIGHT: f32 = 22.;
const INSPECTION_GAP: f32 = 2.;
/// Separation between the canonical Matrix section and this read-only view.
pub(super) const PAGE_GAP: f32 = 6.;

fn signed_percent(value: f64) -> String {
    format!("{:+.1}%", value * 100.)
}

#[derive(Clone, Debug, PartialEq)]
struct DepthPair {
    text: String,
    accessibility_text: String,
}

/// Paired stored route depth versus explicit manual override, using the same
/// canonical row data as `matrix_section_view` (the override is effective when
/// `depth_overridden` is true, including a physical zero override).
fn depth_pair(row: &MatrixRouteRowView) -> DepthPair {
    let stored_text = signed_percent(row.base_depth);
    let effective = row.depth.physical_value;
    if row.depth.depth_overridden {
        let override_text = signed_percent(effective);
        DepthPair {
            text: format!("stored {stored_text} · manual override {override_text} effective"),
            accessibility_text: format!(
                "Stored route depth {stored_text}; explicit manual override {override_text} is effective."
            ),
        }
    } else {
        DepthPair {
            text: format!("stored {stored_text} effective · no manual override"),
            accessibility_text: format!(
                "Stored route depth {stored_text} is effective with no manual override."
            ),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct InspectionEntry {
    slot: u64,
    display_text: String,
    accessibility_text: String,
    jump_label: String,
    jump_accessibility_label: String,
    jump_target_key: String,
}

#[derive(Clone, Debug, PartialEq)]
struct InspectionGroup {
    destination: String,
    route_count: usize,
    entries: Vec<InspectionEntry>,
}

#[derive(Clone, Debug, PartialEq)]
struct DestinationInspection {
    total_route_count: usize,
    groups: Vec<InspectionGroup>,
    status_text: String,
    accessibility_status: String,
}

fn section_view(draft: &Draft, width: f32) -> Result<MatrixSectionView, String> {
    let width = if width.is_finite() {
        width.max(MATRIX_SECTION_MINIMUM_WIDTH)
    } else {
        MATRIX_SECTION_MINIMUM_WIDTH
    };
    let compact = width < MATRIX_SECTION_COMPACT_WIDTH;
    let rows = draft.routes().len();
    let can_add = draft.first_free_route_slot().is_some();
    let height = matrix_section_required_height(compact, rows, can_add);
    matrix_section_view(draft, width, height)
}

/// Group occupied rows by canonical destination order. Entries keep canonical
/// matrix-row order and each carries the exact focus key of its original row.
fn destination_inspection(draft: &Draft, width: f32) -> Result<DestinationInspection, String> {
    let section = section_view(draft, width)?;
    let total_route_count = section.rows.len();
    let mut groups = Vec::new();
    let mut inspected = 0usize;
    for descriptor in destinations() {
        let mut entries = Vec::new();
        for (index, row) in section.rows.iter().enumerate() {
            if row.destination_value.as_str() != descriptor.key {
                continue;
            }
            let row_number = index + 1;
            let pair = depth_pair(row);
            let source_text = match &row.via_value {
                Some(via) => format!("{} via {via}", row.source_value),
                None => row.source_value.clone(),
            };
            let display_text = format!("row {row_number} · {source_text} · {}", pair.text);
            let accessibility_text = format!(
                "Matrix slot {}, canonical matrix row {row_number}: {source_text} modulates {}. {} Jump returns to canonical matrix row {row_number} without reordering routes.",
                row.slot, row.destination_value, pair.accessibility_text
            );
            let jump_label = format!("Jump to row {row_number}");
            let jump_accessibility_label = format!(
                "Matrix inspection · slot {} · jump to canonical matrix row {row_number} for {}",
                row.slot, row.destination_value
            );
            entries.push(InspectionEntry {
                slot: row.slot,
                display_text,
                accessibility_text,
                jump_label,
                jump_accessibility_label,
                jump_target_key: format!("forge-matrix-{}-source", row.slot),
            });
        }
        if !entries.is_empty() {
            inspected += entries.len();
            groups.push(InspectionGroup {
                destination: descriptor.key.to_owned(),
                route_count: entries.len(),
                entries,
            });
        }
    }
    if inspected != total_route_count {
        return Err(format!(
            "matrix destination inspection omitted routes: {inspected} of {total_route_count}"
        ));
    }
    let occupied_destination_count = groups.len();
    let status_text = if total_route_count == 0 {
        "No modulation routes to inspect".to_owned()
    } else {
        let route_word = if total_route_count == 1 {
            "route"
        } else {
            "routes"
        };
        let destination_word = if occupied_destination_count == 1 {
            "destination"
        } else {
            "destinations"
        };
        format!(
            "{total_route_count} {route_word} across {occupied_destination_count} {destination_word} · matrix order unchanged"
        )
    };
    let accessibility_status = format!(
        "{status_text}. Destination inspection is read-only; route entries keep original matrix row jump targets."
    );
    Ok(DestinationInspection {
        total_route_count,
        groups,
        status_text,
        accessibility_status,
    })
}

/// Height the Matrix page must reserve below the canonical matrix section.
pub(super) fn required_height(draft: &Draft, width: f32) -> f32 {
    let inspection = match destination_inspection(draft, width) {
        Ok(inspection) => inspection,
        Err(_) => return INSPECTION_TITLE_HEIGHT,
    };
    if inspection.total_route_count == 0 {
        return 0.;
    }
    let entries: usize = inspection
        .groups
        .iter()
        .map(|group| group.entries.len())
        .sum();
    let children = 1 + inspection.groups.len() + entries;
    let gaps = children.saturating_sub(1) as f32 * INSPECTION_GAP;
    INSPECTION_TITLE_HEIGHT
        + inspection.groups.len() as f32 * INSPECTION_GROUP_HEIGHT
        + entries as f32 * INSPECTION_ROW_HEIGHT
        + gaps
}

/// Render the read-only destination inspection. Jump controls only move focus
/// to the occupied slot's canonical row source; they never edit the draft.
pub(super) fn view(draft: &Draft, t: Tokens, width: f32, enabled: bool, dock: &Dock) -> El {
    let height = required_height(draft, width);
    let inspection = match destination_inspection(draft, width) {
        Ok(inspection) => inspection,
        Err(reason) => {
            return col()
                .key("forge-matrix-inspect")
                .size(width, INSPECTION_TITLE_HEIGHT)
                .role("group")
                .label("Matrix destination inspection unavailable")
                .child(
                    text(format!("Destination inspection unavailable · {reason}"))
                        .key("forge-matrix-inspect-unavailable")
                        .font(CAPTION)
                        .color(t.secondary),
                );
        }
    };
    if inspection.total_route_count == 0 {
        return col().size(width, 0.);
    }
    let mut body = col()
        .size(width, height)
        .key("forge-matrix-inspect")
        .role("group")
        .label(inspection.accessibility_status.clone())
        .gap(INSPECTION_GAP)
        .child(
            row().h(INSPECTION_TITLE_HEIGHT).items_center().child(
                text(format!(
                    "Inspect by destination · {}",
                    inspection.status_text
                ))
                .key("forge-matrix-inspect-title")
                .font(CAPTION)
                .color(t.secondary)
                .label(format!(
                    "Inspect by destination · {}",
                    inspection.accessibility_status
                ))
                .help(inspection.accessibility_status.clone()),
            ),
        );
    let text_width = (width - 110.).max(120.);
    for group in &inspection.groups {
        let route_word = if group.route_count == 1 {
            "route"
        } else {
            "routes"
        };
        body = body.child(
            row().h(INSPECTION_GROUP_HEIGHT).items_center().child(
                text(format!(
                    "{} · {} {route_word}",
                    group.destination, group.route_count
                ))
                .key(format!("forge-matrix-inspect-group-{}", group.destination))
                .font(LABEL)
                .color(t.accent)
                .label(format!(
                    "Matrix inspection destination {}. {} {route_word} modulate {}. Entries are read-only and keep their original matrix row order targets.",
                    group.destination, group.route_count, group.destination
                )),
            ),
        );
        for entry in &group.entries {
            let jump_key = format!("forge-matrix-inspect-jump-{}", entry.slot);
            let jump_face = fx::button(
                t,
                jump_key.clone(),
                &entry.jump_label,
                96.,
                false,
                enabled,
                |_| {},
            )
            .h(20.)
            .label(entry.jump_accessibility_label.clone())
            .help(entry.accessibility_text.clone());
            let jump = if enabled {
                let target_key = entry.jump_target_key.clone();
                let scroll_key = target_key.clone();
                dock.button(jump_face, jump_key, move |s: &mut Studio, tx: &mut Tx| {
                    dock::focus(s, tx, target_key.clone());
                    tx.scroll_into_view(scroll_key.clone());
                })
            } else {
                jump_face
            };
            body = body.child(
                row()
                    .key(format!("forge-matrix-inspect-row-{}", entry.slot))
                    .h(INSPECTION_ROW_HEIGHT)
                    .items_center()
                    .gap(6.)
                    .child(
                        text(entry.display_text.clone())
                            .key(format!("forge-matrix-inspect-entry-{}", entry.slot))
                            .font(CAPTION)
                            .color(t.text)
                            .w(text_width)
                            .max_lines(1)
                            .truncate_fade()
                            .label(entry.accessibility_text.clone())
                            .help(entry.accessibility_text.clone()),
                    )
                    .child(jump),
            );
        }
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    use rizz_core::{DeviceId, TrackId};
    use rizz_vm::forge::Target;
    use rune::{Cx, Env, Runtime};
    use serde_json::json;

    fn target() -> Target {
        Target {
            track: TrackId::new(),
            slot: DeviceId::new(),
            revision: 0,
        }
    }

    #[test]
    fn destination_inspection_groups_by_canonical_destination_without_mutating_draft()
    -> Result<(), String> {
        let mut draft = Draft::new(
            target(),
            json!({
                "version": 1,
                "set": {},
                "route": [
                    {"slot": 8, "source": "macro2", "dest": "osc1.pos", "depth": 0.2},
                    {"slot": 5, "source": "macro2", "via": "macro1", "dest": "filter1.cutoff", "depth": -0.1},
                    {"slot": 1, "source": "lfo1", "dest": "filter1.cutoff", "depth": 0.3}
                ]
            }),
        )?;
        draft.set_plain("matrix.5.depth", -0.25)?;
        let before_patch = draft.patch().clone();
        let before_revision = draft.edit_revision();
        let view = destination_inspection(&draft, 960.)?;
        assert_eq!(view.total_route_count, 3);
        assert_eq!(view.groups.len(), 2);
        let expected_order: Vec<&str> = destinations()
            .iter()
            .map(|descriptor| descriptor.key)
            .filter(|key| *key == "filter1.cutoff" || *key == "osc1.pos")
            .collect();
        assert_eq!(
            view.groups
                .iter()
                .map(|group| group.destination.as_str())
                .collect::<Vec<_>>(),
            expected_order
        );
        let filter = view
            .groups
            .iter()
            .find(|group| group.destination == "filter1.cutoff")
            .expect("filter destination group");
        assert_eq!(filter.route_count, 2);
        assert_eq!(
            filter
                .entries
                .iter()
                .map(|entry| entry.slot)
                .collect::<Vec<_>>(),
            vec![1, 5]
        );
        assert_eq!(
            filter.entries[0].display_text,
            "row 1 · lfo1 · stored +30.0% effective · no manual override"
        );
        assert_eq!(
            filter.entries[1].display_text,
            "row 2 · macro2 via macro1 · stored -10.0% · manual override -25.0% effective"
        );
        assert_eq!(filter.entries[1].jump_label, "Jump to row 2");
        assert_eq!(filter.entries[1].jump_target_key, "forge-matrix-5-source");
        assert!(
            filter.entries[1].accessibility_text.contains(
                "Stored route depth -10.0%; explicit manual override -25.0% is effective."
            )
        );
        assert_eq!(
            view.status_text,
            "3 routes across 2 destinations · matrix order unchanged"
        );
        assert!(view.accessibility_status.contains(
            "Destination inspection is read-only; route entries keep original matrix row jump targets."
        ));
        assert_eq!(draft.patch(), &before_patch);
        assert_eq!(draft.edit_revision(), before_revision);
        Ok(())
    }

    #[test]
    fn empty_draft_has_no_inspection_groups_or_height() -> Result<(), String> {
        let draft = Draft::new(target(), json!({"version": 1, "set": {}}))?;
        let view = destination_inspection(&draft, 960.)?;
        assert_eq!(view.total_route_count, 0);
        assert!(view.groups.is_empty());
        assert_eq!(view.status_text, "No modulation routes to inspect");
        assert_eq!(required_height(&draft, 960.), 0.);
        Ok(())
    }

    #[test]
    fn depth_pair_reports_stored_override_and_zero_override_precedence() -> Result<(), String> {
        let mut draft = Draft::new(
            target(),
            json!({
                "version": 1,
                "set": {},
                "route": [
                    {"slot": 1, "source": "lfo1", "dest": "filter1.cutoff", "depth": 0.6}
                ]
            }),
        )?;
        let section = section_view(&draft, 960.)?;
        let pair = depth_pair(&section.rows[0]);
        assert_eq!(pair.text, "stored +60.0% effective · no manual override");
        assert_eq!(
            pair.accessibility_text,
            "Stored route depth +60.0% is effective with no manual override."
        );
        draft.set_plain("matrix.1.depth", 0.0)?;
        let section = section_view(&draft, 960.)?;
        let pair = depth_pair(&section.rows[0]);
        assert_eq!(pair.text, "stored +60.0% · manual override +0.0% effective");
        assert_eq!(
            pair.accessibility_text,
            "Stored route depth +60.0%; explicit manual override +0.0% is effective."
        );
        draft.set_plain("matrix.1.depth", -0.25)?;
        let section = section_view(&draft, 960.)?;
        assert_eq!(
            depth_pair(&section.rows[0]).text,
            "stored +60.0% · manual override -25.0% effective"
        );
        Ok(())
    }

    #[test]
    fn mounted_destination_inspection_reads_canonical_rows_and_jumps_without_edits()
    -> anyhow::Result<()> {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = crate::Controller::create(&folder.path().join("MatrixInspect.rizz"))?;
        let mut score = crate::Score::load(&path, true)?;
        score.ctl.add_forge_track("Gold Finch")?;
        score.reindex();
        let mut s = Studio::new(score);
        crate::forge::open_first_editor_matrix(&mut s);
        {
            let draft = &mut s.forge.editor.as_mut().unwrap().draft;
            for slot in 1..=16 {
                if draft.routes().iter().any(|row| row["slot"] == slot) {
                    draft
                        .set_route_present(slot, false)
                        .map_err(anyhow::Error::msg)?;
                }
            }
            draft
                .route(
                    2,
                    Some(json!({
                        "slot": 2,
                        "source": "env1",
                        "dest": "filter1.cutoff",
                        "depth": 0.5
                    })),
                )
                .map_err(anyhow::Error::msg)?;
            draft
                .set_plain("matrix.2.depth", -0.125)
                .map_err(anyhow::Error::msg)?;
            draft
                .route(
                    4,
                    Some(json!({
                        "slot": 4,
                        "source": "macro2",
                        "via": "wheel",
                        "dest": "osc1.level",
                        "depth": 0.25
                    })),
                )
                .map_err(anyhow::Error::msg)?;
        }
        let before = s.forge.editor.as_ref().unwrap().draft.patch().clone();
        let mut rt = Runtime::new(
            s,
            |s: &Studio, _: &mut Cx<Studio>| crate::forge::view(s, 980., 1400.),
            (980., 1400.),
            Env::new(true, 1.),
        );
        rt.frame(0.016);
        let element = |rt: &Runtime<Studio>, key: &str| {
            rt.elements()
                .into_iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        };
        assert_eq!(
            element(&rt, "forge-matrix-inspect")
                .expect("destination inspection group")
                .role,
            "group"
        );
        let title = element(&rt, "forge-matrix-inspect-title").expect("inspection title");
        assert!(title.text.as_deref().is_some_and(|line| {
            line.contains("Inspect by destination · 2 routes across 2 destinations")
        }));
        let entry = element(&rt, "forge-matrix-inspect-entry-2").expect("slot 2 entry");
        let label = entry.label.clone().expect("slot 2 accessible label");
        assert!(
            label.contains("Matrix slot 2, canonical matrix row 1: env1 modulates filter1.cutoff."),
            "{label}"
        );
        assert!(
            label.contains(
                "Stored route depth +50.0%; explicit manual override -12.5% is effective."
            ),
            "{label}"
        );
        assert!(
            label.contains("Jump returns to canonical matrix row 1 without reordering routes."),
            "{label}"
        );
        let entry4 = element(&rt, "forge-matrix-inspect-entry-4").expect("slot 4 entry");
        let label4 = entry4.label.clone().expect("slot 4 accessible label");
        assert!(
            label4.contains("macro2 via wheel modulates osc1.level."),
            "{label4}"
        );
        assert!(
            label4.contains("Stored route depth +25.0% is effective with no manual override."),
            "{label4}"
        );
        let jump = element(&rt, "forge-matrix-inspect-jump-2").expect("slot 2 jump");
        assert!(jump.label.as_deref().is_some_and(|line| {
            line.contains("jump to canonical matrix row 1 for filter1.cutoff")
        }));
        rt.click("forge-matrix-inspect-jump-2");
        rt.frame(0.016);
        let focused = rt.presented_focus_key();
        let docked = rt.state.forge.dock_cursor.clone();
        assert!(
            focused.as_deref() == Some("forge-matrix-2-source")
                || docked.as_deref() == Some("forge-matrix-2-source"),
            "jump must focus canonical row source: focus {focused:?}, docked {docked:?}"
        );
        assert_eq!(
            rt.state.forge.editor.as_ref().unwrap().draft.patch(),
            &before
        );
        Ok(())
    }
}
