use super::tests::{cell_key, key, studio_runtime_sized};
use super::*;
use rizzdaw_rune::controller::MidiNote;
use rune::{Cx, Env, Runtime};
use std::sync::Arc;

fn notes_of(rt: &Runtime<Studio>) -> anyhow::Result<Vec<MidiNote>> {
    let clip = current(&rt.state).expect("selected midi clip");
    Ok(Controller::midi_grid(clip)?.notes)
}

fn drag(rt: &mut Runtime<Studio>, from: (f32, f32), to: (f32, f32)) {
    rt.pointer_down(from.0, from.1);
    rt.frame(0.016);
    rt.pointer_move((from.0 + to.0) / 2., (from.1 + to.1) / 2.);
    rt.frame(0.016);
    rt.pointer_move(to.0, to.1);
    rt.frame(0.016);
    rt.pointer_up(to.0, to.1);
    rt.frame(0.016);
}

fn shift_key(rt: &mut Runtime<Studio>, key: rune::Key) {
    let event = rune::KeyEvent {
        key,
        mods: rune::Mods {
            shift: true,
            ..Default::default()
        },
    };
    rt.key(event.clone());
    rt.key_up(event);
    rt.frame(0.016);
}

#[test]
fn scale_lock_snaps_draw_move_and_step_preserves_release_and_undo() -> anyhow::Result<()> {
    let mut rt = studio_runtime_sized(1600., 620.)?;
    rt.frame(0.);
    let grid = {
        let clip = current(&rt.state).expect("midi clip");
        Controller::midi_grid(clip)?
    };
    assert_eq!((grid.root, grid.scale), (6, Scale::Minor));
    let original = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let count = grid.notes.len();

    // Pointer and keyboard both toggle view state without editing the document.
    assert!(rt.find("notes-scale-lock").is_some());
    rt.click("notes-scale-lock");
    rt.frame(0.016);
    assert!(rt.state.notes.lock);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    let button = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some("notes-scale-lock"))
        .expect("scale lock button");
    assert!(
        button
            .label
            .as_deref()
            .unwrap_or("")
            .contains("Scale lock on"),
        "{:?}",
        button.label
    );
    rt.update(|s, tx| {
        s.notes.toolbar_cursor = Some("notes-scale-lock".into());
        tx.focus("notes-toolbar", true);
    });
    rt.frame(0.016);
    key(&mut rt, rune::Key::Enter);
    assert!(!rt.state.notes.lock);
    key(&mut rt, rune::Key::Enter);
    assert!(rt.state.notes.lock);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);

    // Clicking an off-scale empty cell writes the nearest in-key pitch.
    rt.click(&cell_key(&rt.state, 65, 0));
    rt.frame(0.016);
    let notes = notes_of(&rt)?;
    assert_eq!(notes.len(), count + 1);
    let added = notes.last().copied().expect("added note");
    assert_eq!((added.key, added.start, added.duration), (64, 0, grid.step));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    assert!(rt.state.song.ctl.undo()?);
    rt.frame(0.016);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));

    // Drag-create snaps pitch while the raw start and release stay exact.
    let start = rt
        .find(&cell_key(&rt.state, 65, 720))
        .expect("draw start cell");
    let end = rt
        .find(&cell_key(&rt.state, 65, 1440))
        .expect("draw end cell");
    drag(&mut rt, start, end);
    let notes = notes_of(&rt)?;
    assert_eq!(notes.len(), count + 1);
    let drawn = notes.last().copied().expect("drawn note");
    assert_eq!(
        (drawn.key, drawn.start, drawn.duration),
        (64, 720, 4 * grid.step)
    );
    assert_eq!(drawn.start + drawn.duration, 720 + 4 * grid.step);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    assert!(rt.state.song.ctl.undo()?);
    rt.frame(0.016);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));

    // Moving an in-key note vertically snaps its pitch and leaves its release.
    let from = rt
        .find(&cell_key(&rt.state, 64, 240))
        .expect("move source cell");
    let to = rt
        .find(&cell_key(&rt.state, 67, 240))
        .expect("move target cell");
    drag(&mut rt, from, to);
    let notes = notes_of(&rt)?;
    let moved = notes
        .iter()
        .find(|note| note.start == 240)
        .copied()
        .expect("moved note");
    assert_eq!((moved.key, moved.start, moved.duration), (66, 240, 360));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    assert!(rt.state.song.ctl.undo()?);
    rt.frame(0.016);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));

    // Step entry via keyboard stays in key and its ghost uses the same pitch.
    rt.click("notes-step-key-up");
    rt.frame(0.016);
    rt.update(|_, tx| tx.focus("notes-toolbar", true));
    rt.state.notes.toolbar_cursor = Some("notes-step-insert".into());
    rt.frame(0.016);
    assert!(rt.find("notes-step-ghost").is_some());
    key(&mut rt, rune::Key::Enter);
    let notes = notes_of(&rt)?;
    let inserted = notes
        .iter()
        .find(|note| note.start == 0 && note.key == 61)
        .copied()
        .expect("step-entered note");
    assert_eq!(inserted.duration, 480);
    assert!(
        notes
            .iter()
            .all(|note| roll_scale::in_scale(6, Scale::Minor, note.key))
    );
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    assert!(rt.state.song.ctl.undo()?);
    rt.frame(0.016);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    Ok(())
}

#[test]
fn scale_lock_preserves_and_refuses_off_scale_material_atomically() -> anyhow::Result<()> {
    let mut rt = studio_runtime_sized(1600., 620.)?;
    rt.frame(0.);
    let original = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let off_cell = cell_key(&rt.state, 65, 1440);
    rt.click(&off_cell);
    rt.frame(0.016);
    let after_add = rt.state.song.doc().clone();
    assert!(
        notes_of(&rt)?
            .iter()
            .any(|n| n.key == 65 && n.start == 1440)
    );

    // Enabling lock does not rewrite or remove off-scale material.
    rt.click("notes-scale-lock");
    rt.frame(0.016);
    assert!(rt.state.notes.lock);
    assert!(Arc::ptr_eq(&after_add, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    let cell = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(off_cell.as_str()))
        .expect("off-scale cell");
    assert!(
        cell.label.as_deref().unwrap_or("").contains("outside key"),
        "{:?}",
        cell.label
    );

    // A horizontal drag preserves the off-scale pitch and exact release.
    let from = rt.find(&off_cell).expect("off-scale source");
    let to = rt
        .find(&cell_key(&rt.state, 65, 1680))
        .expect("off-scale target");
    drag(&mut rt, from, to);
    let moved = notes_of(&rt)?
        .into_iter()
        .find(|n| n.key == 65)
        .expect("off-scale note");
    assert_eq!((moved.start, moved.duration, moved.key), (1680, 240, 65));
    assert!(rt.state.song.ctl.undo()?);
    rt.frame(0.016);
    assert!(Arc::ptr_eq(&after_add, rt.state.song.doc()));

    // Keyboard pitch edit refuses off-scale material without changing history.
    rt.click(&off_cell);
    rt.frame(0.016);
    let selected = {
        let clip = current(&rt.state).expect("midi clip");
        let index = selected_note_index(&rt.state, clip).expect("selected off-scale note");
        Controller::midi_grid(clip)?.notes[index].key
    };
    assert_eq!(selected, 65);
    let doc = rt.state.song.doc().clone();
    rt.update(|_, tx| tx.focus("notes-grid", true));
    rt.frame(0.016);
    shift_key(&mut rt, rune::Key::Up);
    assert!(
        rt.state.notice.contains("Scale lock")
            && rt.state.notice.contains("Fit the note to the scale first"),
        "{}",
        rt.state.notice
    );
    assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);

    // Clipboard placement also refuses off-key material under lock.
    key(&mut rt, rune::Key::Command('c'));
    key(&mut rt, rune::Key::Command('v'));
    assert!(
        rt.state
            .notice
            .contains("clipboard contains out-of-key notes"),
        "{}",
        rt.state.notice
    );
    assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));

    // Dragging the existing note into the key snaps and preserves its release.
    rt.frame(0.016);
    let from = rt.find(&off_cell).expect("off-scale source");
    let to = rt
        .find(&cell_key(&rt.state, 66, 1440))
        .expect("in-key target");
    drag(&mut rt, from, to);
    let notes = notes_of(&rt)?;
    assert!(
        notes
            .iter()
            .any(|n| n.start == 1440 && n.key == 66 && n.duration == 240)
    );
    assert!(!notes.iter().any(|n| n.start == 1440 && n.key == 65));
    assert!(rt.state.song.ctl.undo()?);
    rt.frame(0.016);
    assert!(Arc::ptr_eq(&after_add, rt.state.song.doc()));

    // Whole-pattern semitone transpose is refused before any write.
    rt.click("notes-pattern-1");
    rt.frame(0.016);
    assert!(
        rt.state.notice.contains("Scale lock") && rt.state.notice.contains("leave the key"),
        "{}",
        rt.state.notice
    );
    assert!(Arc::ptr_eq(&after_add, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);

    // Undo removes only the originally added off-scale note.
    assert!(rt.state.song.ctl.undo()?);
    rt.frame(0.016);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    Ok(())
}

#[test]
fn scale_lock_edits_survive_save_and_reopen() -> anyhow::Result<()> {
    let source =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/night-market");
    let temp =
        std::env::temp_dir().join(format!("rune-scale-lock-{}", rizz_core::ProjectId::new()));
    std::fs::create_dir(&temp)?;
    for entry in std::fs::read_dir(&source)? {
        let entry = entry?;
        if entry.path().is_file() {
            std::fs::copy(entry.path(), temp.join(entry.file_name()))?;
        }
    }
    let path = temp.join("Night Market.rizz.json");
    let song = crate::Score::load(&path, true)?;
    let mut rt = Runtime::new(
        song,
        |s, _: &mut Cx<Studio>| {
            let p = Palette::new(s.style, 1600., 620., 1.);
            view(s, &p, 1600., 620.)
        },
        (1600., 620.),
        Env::new(true, 1.),
    );
    rt.frame(0.);
    rt.click("notes-scale-lock");
    rt.frame(0.016);
    rt.click(&cell_key(&rt.state, 65, 0));
    rt.frame(0.016);
    let edited_id = current(&rt.state).expect("edited clip").id();
    let saved = temp.join("Scaled.rizz");
    rt.state.song.ctl.save_as_verified(&saved)?;
    drop(rt);
    let reopened = crate::Score::load(&saved, true)?;
    let clip = reopened.doc().tracks()[0]
        .clips()
        .iter()
        .find(|clip| clip.id() == edited_id)
        .expect("edited clip survives reopen");
    let grid = Controller::midi_grid(clip)?;
    assert_eq!((grid.root, grid.scale), (6, Scale::Minor));
    assert!(
        grid.notes
            .iter()
            .any(|note| note.start == 0 && note.key == 64 && note.duration == grid.step),
        "{:?}",
        grid.notes
    );
    let _ = std::fs::remove_dir_all(&temp);
    Ok(())
}
