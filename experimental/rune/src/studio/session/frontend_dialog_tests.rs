//! FRONTEND next-topic queue (issue #162), items 6–8: project-dialog
//! presentation contracts — Save As field label and validation at narrow
//! widths, dirty-prompt distinguishability without color, and resize
//! preserving typed path and focus.

use super::{Controller, Score, Scratch, Studio, Transition};
use crate::session::{Palette, project_overlay};
use rune::{Cx, Env, Key, KeyEvent, Runtime, el};
use std::path::Path;

fn dialog_runtime(source: &Path, size: (f32, f32)) -> anyhow::Result<Runtime<Studio>> {
    let s = Studio::new(Score::load(source, true)?);
    let mut rt = Runtime::new(
        s,
        |s: &Studio, cx: &mut Cx<Studio>| {
            let (w, h) = cx.window_size();
            let p = Palette::new(s.style, w, h, cx.env().scale);
            let tree = el()
                .size(w, h)
                .child(s.project_path.footer(&p).absolute(8., 8.));
            project_overlay(s, &p, w, h, tree)
        },
        size,
        Env::new(true, 1.),
    );
    rt.frame(0.);
    Ok(rt)
}

fn settle(rt: &mut Runtime<Studio>) {
    rt.frame(0.016);
    rt.frame(0.016);
}

fn element(rt: &Runtime<Studio>, key: &str) -> anyhow::Result<rune::ElementInfo> {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .ok_or_else(|| anyhow::anyhow!("missing element {key}"))
}

fn type_text(rt: &mut Runtime<Studio>, text: &str) {
    let event = KeyEvent::from(Key::Text(text.into()));
    rt.key(event.clone());
    rt.key_up(event);
    settle(rt);
}

// Item 6 — the Save As manual path field carries an accessible label and
// validation stays visible at narrow widths.
#[test]
fn save_as_field_label_and_validation_narrow() -> anyhow::Result<()> {
    let scratch = Scratch::new()?;
    let source = Controller::create(&scratch.0.join("Original.rizz"))?;
    for size in [(640., 400.), (400., 300.), (340., 240.)] {
        let mut rt = dialog_runtime(&source, size)?;
        rt.click("project-save-path");
        settle(&mut rt);
        anyhow::ensure!(
            rt.find("project-path-dialog").is_some(),
            "Save As manual dialog never mounted at {size:?}: {}",
            rt.state.notice
        );
        let dialog = element(&rt, "project-path-dialog")?;
        anyhow::ensure!(
            dialog.label.as_deref().is_some_and(|l| !l.is_empty()),
            "dialog has no accessible label at {size:?}"
        );
        let field = element(&rt, "project-path")?;
        anyhow::ensure!(
            field.label.as_deref().is_some_and(|l| !l.is_empty()),
            "path field has no accessible label at {size:?}"
        );
        // Validation: a garbage relative path must produce visible feedback
        // inside the dialog bounds even at the narrowest width.
        type_text(&mut rt, "not-a-path");
        let event = KeyEvent::from(Key::Enter);
        rt.key(event.clone());
        rt.key_up(event);
        settle(&mut rt);
        let message = element(&rt, "project-path-message")?;
        let text = message.text.clone().unwrap_or_default();
        anyhow::ensure!(
            !text.is_empty(),
            "invalid input produced no visible validation at {size:?}"
        );
        let d = dialog.rect;
        let m = message.rect;
        anyhow::ensure!(
            m[0] >= d[0] - 0.5
                && m[1] >= d[1] - 0.5
                && m[0] + m[2] <= d[0] + d[2] + 0.5
                && m[1] + m[3] <= d[1] + d[3] + 0.5,
            "validation message escapes the dialog at {size:?}: msg {m:?} dialog {d:?}"
        );
        // The dialog itself never exceeds the viewport.
        anyhow::ensure!(
            d[0] >= -0.5 && d[0] + d[2] <= size.0 + 0.5,
            "dialog horizontally outside viewport at {size:?}: {d:?}"
        );
    }
    Ok(())
}

// Item 7 — the dirty prompt distinguishes Save, Discard and Cancel without
// relying on color: distinct names, distinct accessible labels, and the
// destructive choice carries its consequence in text.
#[test]
fn dirty_prompt_distinguishable_without_color() -> anyhow::Result<()> {
    let scratch = Scratch::new()?;
    let source = Controller::create(&scratch.0.join("Original.rizz"))?;
    let mut rt = dialog_runtime(&source, (640., 400.))?;
    super::rename(&mut rt.state, "Dirty edit")?;
    rt.update(|s, tx| s.request(Transition::Quit, tx));
    settle(&mut rt);
    anyhow::ensure!(
        rt.find("unsaved").is_some(),
        "dirty quit never surfaced the unsaved-changes dialog"
    );
    let dialog = element(&rt, "unsaved")?;
    anyhow::ensure!(dialog.role == "dialog", "dirty prompt is not a dialog role");
    anyhow::ensure!(
        dialog
            .label
            .as_deref()
            .is_some_and(|l| l.contains("Unsaved changes")),
        "dialog accessible label does not announce unsaved changes: {:?}",
        dialog.label
    );
    let save = element(&rt, "save-and-continue")?;
    let discard = element(&rt, "discard")?;
    let cancel = element(&rt, "cancel-discard")?;
    let visible_in = |rect: [f32; 4]| {
        rt.elements()
            .iter()
            .filter(|e| {
                e.text.as_deref().is_some_and(|t| !t.is_empty())
                    && e.rect[0] >= rect[0] - 0.5
                    && e.rect[1] >= rect[1] - 0.5
                    && e.rect[0] + e.rect[2] <= rect[0] + rect[2] + 1.5
                    && e.rect[1] + e.rect[3] <= rect[1] + rect[3] + 1.5
            })
            .filter_map(|e| e.text.clone())
            .collect::<Vec<_>>()
            .join(" ")
    };
    let names: Vec<String> = [&save, &discard, &cancel]
        .iter()
        .map(|e| visible_in(e.rect))
        .collect();
    anyhow::ensure!(
        names[0] != names[1] && names[1] != names[2] && names[0] != names[2],
        "button names not pairwise distinct: {names:?}"
    );
    // Non-color distinction: each control's visible name itself carries the
    // outcome — Save / Don't save / Cancel — and the destructive one spells
    // out the consequence in its help text.
    anyhow::ensure!(
        names.iter().any(|n| n.contains("Save")) && names.iter().any(|n| n.contains("on't save")),
        "Save/Don't save not textually distinct: {names:?}"
    );
    let help = discard.help.clone().unwrap_or_default();
    anyhow::ensure!(
        help.contains("lost"),
        "destructive choice does not state its consequence without relying on color: {help:?}"
    );
    // All three are keyboard-reachable focus stops inside the dialog.
    for (key, e) in [
        ("save-and-continue", &save),
        ("discard", &discard),
        ("cancel-discard", &cancel),
    ] {
        anyhow::ensure!(e.focusable && !e.disabled, "{key} not an active focus stop");
    }
    Ok(())
}

// Item 8 — resizing compact to wide preserves the typed path and focus, and
// never double-activates.
#[test]
fn resize_preserves_typed_path_focus_no_duplicate_activation() -> anyhow::Result<()> {
    let scratch = Scratch::new()?;
    let source = Controller::create(&scratch.0.join("Original.rizz"))?;
    let target = scratch.0.join("Resized.rizz");
    let mut rt = dialog_runtime(&source, (400., 300.))?;
    rt.click("project-save-path");
    settle(&mut rt);
    anyhow::ensure!(
        rt.find("project-path-dialog").is_some(),
        "manual Save As never mounted"
    );
    // Type a full valid destination at the compact size.
    type_text(&mut rt, target.to_str().unwrap());
    let before = element(&rt, "project-path")?.text.unwrap_or_default();
    anyhow::ensure!(!before.is_empty(), "typed text never reached the draft");
    // Resize compact → wide repeatedly, including fractional scales.
    for (size, scale) in [
        ((911., 512.), 1.5f32),
        ((400., 300.), 1.),
        ((1280., 800.), 1.),
    ] {
        rt.set_viewport(size, scale);
        settle(&mut rt);
    }
    // The draft text survives every resize exactly.
    let after = element(&rt, "project-path")?.text.unwrap_or_default();
    anyhow::ensure!(
        after == before,
        "resize rewrote the typed path: {before:?} → {after:?}"
    );
    // Focus stays inside the dialog — never stranding on unmounted chrome.
    anyhow::ensure!(
        rt.presented_focus_key() == Some("project-path"),
        "focus left the path field across resize: {:?}",
        rt.presented_focus_key()
    );
    // No activation happened during resize: the target must not exist yet.
    anyhow::ensure!(
        !target.exists(),
        "resize itself activated the save — duplicate activation"
    );
    // One explicit submit publishes exactly once.
    let events = rt.state.song.ctl.document_revision();
    rt.click("project-path-confirm");
    for _ in 0..30 {
        rt.frame(0.016);
        if target.exists() {
            break;
        }
    }
    anyhow::ensure!(
        target.exists(),
        "explicit confirm never saved: {}",
        rt.state.notice
    );
    let after_save = rt.state.song.ctl.document_revision();
    anyhow::ensure!(
        after_save == events || after_save == events + 1,
        "save advanced the document revision more than once: {events} → {after_save}"
    );
    Ok(())
}
