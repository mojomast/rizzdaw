//! Reveal controls in the bound draft. The reference is the patch applied to
//! this slot when opened, even if a saved preset has the same display name.
use super::{Dock, Draft, Editor, Page, Studio, Tokens, controls, dock, fx};
use rizz_vm::forge::compare::DraftCompareView;
use rizz_vm::forge::control::{ControlSection, ScalarControl};
use rune::{El, Tx, row, text};
use serde_json::Value;

#[path = "restore.rs"]
mod restore;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stop {
    Sound {
        key: &'static str,
        group: usize,
        anchor: usize,
    },
    Route(u64),
    Depth(u64),
}

#[derive(Default)]
pub(super) struct Navigation {
    // Preserve identity across compare/restore and zero-diff intervals. A
    // flattened index would silently retarget when another edit disappears.
    selected: Option<Stop>,
    // A displayed ordinal is valid only for this exact set of changes.
    position: Option<(u64, usize)>,
}

fn changed(original: &Draft, draft: &Draft, key: &str) -> bool {
    matches!((ScalarControl::bind(original, key), ScalarControl::bind(draft, key)),
        (Some(a), Some(b)) if a.value() != b.value())
}

fn applied_route(draft: &Draft, slot: u64) -> Option<&Value> {
    draft.original()["route"]
        .as_array()?
        .iter()
        .find(|row| row["slot"] == slot)
}

// These are the stored rows in the compared patches. A manual depth
// override is a separate scalar; playback automation belongs to the track.
fn describe_route(row: Option<&Value>) -> String {
    let Some(row) = row else {
        return "empty".into();
    };
    let via = row["via"]
        .as_str()
        .map(|v| format!(" via {v}"))
        .unwrap_or_default();
    format!(
        "{}{via} → {} ({:+.1}%)",
        row["source"].as_str().unwrap_or_default(),
        row["dest"].as_str().unwrap_or_default(),
        row["depth"].as_f64().unwrap_or_default() * 100.
    )
}

pub(super) fn route_differences(draft: &Draft) -> impl Iterator<Item = (u64, String)> + '_ {
    (1..=16).filter_map(move |slot| {
        let loaded = applied_route(draft, slot);
        let current = draft.routes().iter().find(|row| row["slot"] == slot);
        (loaded != current).then(|| {
            (
                slot,
                format!(
                    "Matrix {slot} · loaded {} · draft {}",
                    describe_route(loaded),
                    describe_route(current)
                ),
            )
        })
    })
}

// Build only on explicit navigation. The inspection text is capped at eight
// scalars; its visible rows are not the set of reachable changes.
fn stops(draft: &Draft) -> Result<Vec<Stop>, String> {
    let original = Draft::new(draft.target(), draft.original().clone())?;
    let mut stops = Vec::new();
    for group in 0..ControlSection::ALL.len() {
        for (anchor, d) in controls::ordered_items(group).into_iter().enumerate() {
            if changed(&original, draft, d.key) {
                stops.push(Stop::Sound {
                    key: d.key,
                    group,
                    anchor,
                });
            }
        }
    }
    // Only occupied rows have a destination and depth control. A removed
    // route is still reported by Compare, never mapped to the Add button.
    let mut rows: Vec<_> = draft
        .routes()
        .iter()
        .filter_map(|r| Some((r["slot"].as_u64()?, r)))
        .collect();
    rows.sort_unstable_by_key(|(slot, _)| *slot);
    for (slot, row) in rows {
        if original.routes().iter().find(|r| r["slot"] == slot) != Some(row) {
            stops.push(Stop::Route(slot));
        }
        if changed(&original, draft, &format!("matrix.{slot}.depth")) {
            stops.push(Stop::Depth(slot));
        }
    }
    Ok(stops)
}

fn reveal(s: &mut Studio, tx: &mut Tx, next: bool) -> Result<(), String> {
    let Some(e) = &mut s.forge.editor else {
        return Ok(());
    };
    let changes = stops(&e.draft)?;
    let n = changes.len();
    if n == 0 {
        return Err("No changed control is available in this draft".into());
    }
    let current = changes
        .iter()
        .position(|stop| Some(*stop) == e.changes.selected);
    let index = match (current, next) {
        (None, true) => 0,
        (None, false) => n - 1,
        (Some(i), true) => (i + 1) % n,
        (Some(i), false) => (i + n - 1) % n,
    };
    // Leave inspection through the same VM transition as Back to draft.
    // Do not mutate the patch or override the destination's activity rules.
    if e.compare.comparing() {
        e.compare.restore(&e.draft)?;
    }
    let stop = changes[index];
    e.changes.selected = Some(stop);
    e.changes.position = Some((e.draft.edit_revision(), index + 1));
    let focus = match stop {
        Stop::Sound { key, group, anchor } => {
            e.page = Page::Sound;
            s.forge.controls.group = group;
            s.forge.controls.anchor = anchor;
            format!("forge-deep-{key}")
        }
        Stop::Route(slot) | Stop::Depth(slot) => {
            e.page = Page::Matrix;
            let field = if matches!(stop, Stop::Depth(_)) {
                "depth"
            } else {
                "dest"
            };
            tx.scroll_into_view(format!("forge-matrix-row-{slot}"));
            format!("forge-matrix-{slot}-{field}")
        }
    };
    dock::focus(s, tx, &focus);
    tx.scroll_into_view(focus);
    Ok(())
}

pub(super) fn view(s: &Studio, e: &Editor, view: &DraftCompareView, t: Tokens, dock: &Dock) -> El {
    if !e.writable(s, e.draft.target()) {
        return text("Restore locked")
            .key("forge-restore-locked")
            .font(super::CAPTION)
            .color(t.warning)
            .help("The draft is busy or the applied patch is no longer current. Reopen a changed source before restoring controls.");
    }
    let removed = e.draft.original()["route"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|old| !e.draft.routes().iter().any(|r| r["slot"] == old["slot"]))
        .count();
    let count = view.scalar_change_count + view.route_change_count.saturating_sub(removed);
    if count == 0 {
        if removed == 0
            && !view.preset_identity_changed
            && view.rate_pattern_change_count == 0
            && e.draft.patch()["set"] != e.draft.original()["set"]
        {
            return text("Values match · explicit settings remain")
                .key("forge-restore-residue")
                .font(super::CAPTION)
                .color(t.warning)
                .help("The applied values match, but the draft still stores explicit settings. Cancel discards the entire draft, including any other pending changes.");
        }
        return text("No changed controls to show")
            .key("forge-changes-unavailable")
            .font(super::CAPTION).color(t.secondary)
            .help("Removed routes, rate patterns and preset identity have no draft control to focus. See Compare for details.");
    }
    let target = e.draft.target();
    let revision = e.draft.edit_revision();
    let phase = e.compare.compare_revision();
    let session = s.session_id;
    let enabled = !super::super::control_edit_active(s) && s.forge.picker.is_none();
    let progress = match e.changes.position {
        Some((rev, i)) if revision == rev => format!("{i}/{count}"),
        _ => format!("{count} Δ"),
    };
    let mut nav = row().gap(4.).center_y().h(20.).child(
        text(progress)
            .key("forge-change-count")
            .font(super::CAPTION)
            .color(t.accent)
            .help("Changed controls in the draft compared with the applied patch"),
    );
    let selected = e.changes.selected;
    for (next, key, face, short, name) in [
        (
            false,
            "forge-change-prev",
            "‹ Prev change",
            "‹ Prev",
            "Previous",
        ),
        (true, "forge-change-next", "Next change ›", "Next ›", "Next"),
    ] {
        let label = format!("{name} changed control in draft · {count} available");
        let (face, width) = if selected.is_some() {
            (short, 56.)
        } else {
            (face, 104.)
        };
        let button = fx::button(t, key, face, width, false, enabled, |_| {})
            .h(20.).label(label.clone())
            .help(format!("{label}. Return to the draft and focus a difference from the applied patch. Stored controls can be inactive."));
        let button = if enabled {
            dock.button(button, key, move |s, tx| {
                if s.session_id != session
                    || s.forge.playable
                    || s.forge.picker.is_some()
                    || super::super::control_edit_active(s)
                    || !s.forge.editor.as_ref().is_some_and(|e| {
                        e.writable(s, target)
                            && e.draft.edit_revision() == revision
                            && e.compare.compare_revision() == phase
                    })
                {
                    return;
                }
                if let Err(message) = reveal(s, tx, next) {
                    s.notice = message;
                }
            })
        } else {
            button
        };
        nav = nav.child(button);
    }
    if let Some(stop) = selected {
        // The same visible button can name another slot on the next frame.
        // Retire its held pointer together with the selection and draft.
        let selected_key = match stop {
            Stop::Sound { key, .. } => key.to_owned(),
            Stop::Route(slot) => format!("route-{slot}"),
            Stop::Depth(slot) => format!("depth-{slot}"),
        };
        nav = nav.child(
            row()
                .key(format!(
                    "{}-restore-{selected_key}",
                    super::comparison::key(e)
                ))
                .child(restore::button(s, e, stop, t, dock)),
        );
    }
    nav
}
