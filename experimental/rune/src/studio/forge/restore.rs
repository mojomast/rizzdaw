//! Restore the scalar or route selected by changed-control navigation, never a whole
//! preset or the last control that happened to receive a gesture.
use super::{
    ControlSection, Dock, Draft, Editor, El, Page, ScalarControl, Stop, Studio, Tokens, dock, fx,
};
use crate::forge::control_edit_active;
use rizz_vm::forge::voice::{voice_section_required_height, voice_section_view};

const BUTTON: &str = "forge-change-restore";

// Use the same active-path decision as the mounted Voice lanes. In particular,
// a zero glide base alone doesn't tell us whether modulation can raise it.
fn check_activity(draft: &Draft, key: &str) -> Result<(), String> {
    if rizz_vm::forge::control::control_section(key) != Some(ControlSection::Voice) {
        return Ok(());
    }
    let width = 600.;
    let v = voice_section_view(draft, width, voice_section_required_height(width)?)?;
    let (enabled, reason) = match key {
        "mode" => (v.mode.enabled, v.mode.activity_text),
        "polyphony" => (v.polyphony.enabled, v.polyphony.activity_text),
        "routing" => (v.routing.enabled, v.routing.activity_text),
        "glide.time" => (v.glide_time.enabled, v.glide_time.activity_text),
        "glide.trigger" => (v.glide_trigger.enabled, v.glide_trigger.activity_text),
        "glide.type" => (v.glide_type.enabled, v.glide_type.activity_text),
        _ => return Err(format!("Unknown Voice lane: {key}")),
    };
    if !enabled {
        return Err(format!("Cannot restore {key}: {reason}"));
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Scalar(&'static str),
    Route(u64),
}

fn available(s: &Studio, e: &Editor, stop: Stop) -> Result<Action, (&'static str, String)> {
    if e.compare.comparing() {
        return Err((
            "Inspecting",
            "Back to draft enables per-control restore.".into(),
        ));
    }
    if !e.writable(s, e.draft.target())
        || s.forge.playable
        || s.forge.picker.is_some()
        || control_edit_active(s)
    {
        return Err((
            "Restore locked",
            "Finish the current edit before restoring a control.".into(),
        ));
    }
    let stale = || {
        (
            "Select change",
            String::from("Use Previous or Next to reveal a current draft change."),
        )
    };
    if e.changes.selected != Some(stop)
        || e.changes
            .position
            .is_none_or(|(rev, _)| rev != e.draft.edit_revision())
    {
        return Err(stale());
    }
    let key = match stop {
        Stop::Sound { key, group, anchor }
            if e.page == Page::Sound
                && (s.forge.controls.group, s.forge.controls.anchor) == (group, anchor) =>
        {
            key
        }
        Stop::Depth(slot) if e.page == Page::Matrix => {
            ScalarControl::bind(&e.draft, &format!("matrix.{slot}.depth"))
                .ok_or_else(stale)?
                .key()
        }
        Stop::Route(slot) if e.page == Page::Matrix => {
            let Some(applied) = super::applied_route(&e.draft, slot) else {
                return Err((
                    "New route",
                    format!(
                        "Matrix {slot} was empty in the applied patch. Use Remove to delete the new route and its manual override."
                    ),
                ));
            };
            if !e
                .draft
                .routes()
                .iter()
                .any(|r| r["slot"] == slot && r != applied)
            {
                return Err(stale());
            }
            crate::forge::matrix::check_route_automation(s, e.draft.target(), slot)
                .map_err(|reason| ("Route locked", reason))?;
            return Ok(Action::Route(slot));
        }
        _ => return Err(stale()),
    };
    check_activity(&e.draft, key).map_err(|reason| ("Inactive", reason))?;
    Ok(Action::Scalar(key))
}

/// The VM owns defaults, route-depth fallback, validation and edit metadata.
/// It does not expose per-key omission, so report any explicit wire residue.
fn restore(draft: &mut Draft, key: &str) -> Result<bool, String> {
    check_activity(draft, key)?;
    let original = Draft::new(draft.target(), draft.original().clone())?;
    let applied = original
        .value(key)
        .ok_or_else(|| format!("No applied value for {key}"))?;
    let current = draft
        .value(key)
        .ok_or_else(|| format!("Unavailable draft control: {key}"))?;
    if current != applied {
        draft.set(key, applied)?;
    }
    Ok(draft.patch()["set"].get(key) != draft.original()["set"].get(key))
}

pub(super) fn button(s: &Studio, e: &Editor, stop: Stop, t: Tokens, dock: &Dock) -> El {
    let action = match available(s, e, stop) {
        Ok(action) => action,
        Err((face, reason)) => {
            return fx::button(t, BUTTON, face, 126., false, false, |_| {})
                .h(20.)
                .label(format!("Restore unavailable: {reason}"))
                .help(reason);
        }
    };
    let target = e.draft.target();
    let binding = super::super::comparison::key(e);
    let session = s.session_id;
    let (caption, mut help) = match action {
        Action::Scalar(key) => (
            "Restore control".to_owned(),
            format!(
                "Restore {key} to its applied value in the draft. This does not Apply the patch."
            ),
        ),
        Action::Route(slot) => (
            format!("Restore route {slot}"),
            format!(
                "Restore Matrix {slot} to the applied {}. Keeps manual depth overrides and all other edits. Apply to publish.",
                super::describe_route(super::applied_route(&e.draft, slot))
            ),
        ),
    };
    if action == Action::Scalar("filter1.drive") && e.draft.shaper_requested() {
        help.push_str(" Restoring drive also unlinks Grit from the Shaper.");
    }
    if matches!(s.song.ctl.track_locked(target.track), Ok(true)) {
        help.push_str(" Mixer automation is locked; draft restore does not edit automation.");
    }
    let face = fx::button(t, BUTTON, &caption, 126., false, true, |_| {})
        .h(20.)
        .label(help.clone())
        .help(help);
    dock.button(face, BUTTON, move |s, tx| {
        if s.session_id != session
            || !s.forge.editor.as_ref().is_some_and(|e| {
                e.draft.target() == target
                    && super::super::comparison::key(e) == binding
                    && available(s, e, stop).ok() == Some(action)
            })
        {
            return;
        }
        let mut message = String::new();
        super::super::edit(s, target, |draft| {
            message = match action {
                Action::Scalar(key) => {
                    if restore(draft, key)? {
                        format!(
                            "Restored {key} · value matches, explicit setting remains in the draft"
                        )
                    } else {
                        format!("Restored {key} to its applied value in the draft")
                    }
                }
                Action::Route(slot) => {
                    let original = super::applied_route(draft, slot)
                        .cloned()
                        .ok_or("Applied route unavailable")?;
                    draft.route(slot, Some(original))?;
                    format!("Restored Matrix {slot} routing in the draft · manual overrides kept")
                }
            };
            Ok(())
        });
        if s.notice.is_empty() {
            s.notice = message;
            let focus = match stop {
                Stop::Depth(slot) => format!("forge-matrix-{slot}-depth"),
                Stop::Route(slot) => format!("forge-matrix-{slot}-dest"),
                Stop::Sound { key, .. } => format!("forge-deep-{key}"),
            };
            dock::focus(s, tx, &focus);
            tx.scroll_into_view(focus);
        }
    })
}

#[cfg(test)]
#[test]
fn restore_omitted_value_is_idempotent_and_rejects_unavailable_controls() -> Result<(), String> {
    let target = rizz_vm::forge::Target {
        track: rizz_core::TrackId::new(),
        slot: rizz_core::DeviceId::new(),
        revision: 1,
    };
    let mut draft = Draft::new(target, super::super::preset("Gold Finch")?.patch)?;
    let initial = draft.value("osc2.pos").unwrap();
    assert!(draft.patch()["set"].get("osc2.pos").is_none());
    draft.set_plain("osc2.pos", 0.75)?;
    assert!(restore(&mut draft, "osc2.pos")?);
    assert_eq!(draft.value("osc2.pos"), Some(initial));
    assert!(draft.dirty());
    draft.set("mode", "mono".into())?;
    draft.set_plain("glide.time", 0.)?;
    let revision = draft.edit_revision();
    let before = draft.patch().clone();
    assert!(restore(&mut draft, "osc2.pos")?);
    assert!(
        restore(&mut draft, "glide.trigger")
            .unwrap_err()
            .contains("inactive")
    );
    assert!(restore(&mut draft, "not-a-descriptor").is_err());
    assert_eq!(draft.edit_revision(), revision);
    assert_eq!(draft.patch(), &before);
    Ok(())
}
