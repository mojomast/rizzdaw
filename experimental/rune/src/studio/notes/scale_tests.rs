use super::tests::{cell_key, key, studio_runtime_sized};
use super::*;
use rizzdaw_rune::controller::MidiNote;
use rune::{Cx, Env, Runtime};
use std::sync::Arc;

fn notes_of(rt: &Runtime<Studio>) -> anyhow::Result<Vec<MidiNote>> {
    let clip = current(&rt.state).expect("selected midi clip");
    Ok(Controller::midi_grid(clip)?.notes)
}

fn folded_map(rt: &Runtime<Studio>) -> anyhow::Result<(Vec<u8>, Viewport)> {
    let clip = current(&rt.state).expect("selected midi clip");
    let grid = Controller::midi_grid(clip)?;
    let vp = viewport(&rt.state, clip, &grid);
    let rows = visible_rows(&rt.state);
    let pitches = roll_scale::rows(grid.root, grid.scale, vp.low, rows, rt.state.notes.fold);
    Ok((pitches, vp))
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
    rt.invalidate();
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
    rt.invalidate();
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
    rt.invalidate();
    rt.frame(0.016);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));

    // Step entry via keyboard stays in key and its ghost uses the same pitch.
    rt.click(super::STEP_MODE);
    rt.frame(0.016);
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
    // An octave preserves pitch class, but a pre-existing off-key note still
    // needs fitting. Require a fresh refusal, not the previous key's notice.
    rt.state.notice.clear();
    let octave = rune::KeyEvent {
        key: rune::Key::Down,
        mods: rune::Mods {
            shift: true,
            alt: true,
            ..Default::default()
        },
    };
    rt.key(octave.clone());
    rt.key_up(octave);
    rt.frame(0.016);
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
        Studio::new(song),
        |s: &Studio, _: &mut Cx<Studio>| {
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

#[test]
fn scale_lock_paste_refusal_preserves_clipboard_and_redo() -> anyhow::Result<()> {
    let folder =
        std::env::temp_dir().join(format!("rune-scale-paste-{}", rizz_core::ProjectId::new()));
    std::fs::create_dir(&folder)?;
    let path = folder.join("Scale Paste.rizz");
    crate::Controller::create(&path)?;
    let mut s = Studio::new(crate::Score::load(&path, true)?);
    let track = s.song.doc().tracks()[0].id();
    let id = s.song.ctl.append_midi_bars(track, 4)?;
    let clip = s.song.doc().tracks()[0].clip(id).unwrap().clone();
    s.song.ctl.set_midi_key(&clip, 0, Scale::Major)?;
    let clip = s.song.doc().tracks()[0].clip(id).unwrap().clone();
    s.song.ctl.insert_note(&clip, 1440, 61, 240, 91)?;
    let index = s.song.doc().tracks()[0]
        .clips()
        .iter()
        .position(|clip| clip.id() == id)
        .expect("inserted clip");
    s.select_clip(0, index);
    s.switch(crate::Page::Notes);
    let mut rt = Runtime::new(s, crate::view, (1600., 940.), Env::new(true, 1.));
    rt.frame(0.);
    let original = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();

    rt.click("notes-scale-lock");
    rt.frame(0.016);
    assert!(rt.state.notes.lock);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    let from = rt
        .find(&cell_key(&rt.state, 61, 1440))
        .expect("off-scale drag source");
    let to = rt
        .find(&cell_key(&rt.state, 61, 1680))
        .expect("off-scale drag target");
    drag(&mut rt, from, to);
    assert!(
        notes_of(&rt)?
            .iter()
            .any(|note| note.key == 61 && note.start == 1680)
    );
    assert!(rt.state.song.ctl.undo()?);
    rt.invalidate();
    rt.frame(0.016);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().redo_len(), 1);

    rt.click(&cell_key(&rt.state, 61, 1440));
    rt.frame(0.016);
    rt.update(|_, tx| tx.focus("notes-grid", true));
    rt.frame(0.016);
    key(&mut rt, rune::Key::Command('c'));
    key(&mut rt, rune::Key::Command('v'));
    assert!(
        rt.state
            .notice
            .contains("clipboard contains out-of-key notes"),
        "{}",
        rt.state.notice
    );
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    assert_eq!(rt.state.song.ctl.undo_stack().redo_len(), 1);

    rt.click("notes-scale-lock");
    rt.frame(0.016);
    assert!(!rt.state.notes.lock);
    key(&mut rt, rune::Key::Command('v'));
    let notes = notes_of(&rt)?;
    for start in [1440, 1680] {
        assert!(
            notes.iter().any(|note| {
                note.key == 61 && note.start == start && note.duration == 240 && note.velocity == 91
            }),
            "missing exact clipboard note at {start}: {notes:?}"
        );
    }
    assert_eq!(rt.state.song.ctl.undo_stack().redo_len(), 0);
    drop(rt);
    std::fs::remove_dir_all(folder)?;
    Ok(())
}

#[test]
fn folded_rows_draw_scroll_zoom_and_hit_testing_agree() -> anyhow::Result<()> {
    let mut rt = studio_runtime_sized(1600., 940.)?;
    rt.frame(0.);
    let count = notes_of(&rt)?.len();
    let original = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    assert!(rt.find("notes-scale-fold").is_some());
    rt.click("notes-scale-fold");
    rt.frame(0.016);
    assert!(rt.state.notes.fold);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    let button = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some("notes-scale-fold"))
        .expect("fold button");
    assert!(
        button
            .label
            .as_deref()
            .unwrap_or("")
            .contains("Fold to scale on"),
        "{:?}",
        button.label
    );
    let (pitches, vp) = folded_map(&rt)?;
    assert_eq!(pitches.len(), visible_rows(&rt.state) as usize);
    assert_eq!(pitches[0], 61);
    assert_eq!(vp.low, 61);
    assert!(
        pitches
            .iter()
            .all(|&key| roll_scale::in_scale(6, Scale::Minor, key))
    );
    let mut labels: Vec<u8> = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting)
        .filter_map(|e| {
            e.key
                .as_deref()
                .and_then(|key| key.strip_prefix("roll-row-label-"))
                .and_then(|key| key.parse::<u8>().ok())
        })
        .collect();
    labels.sort_unstable();
    let anchors: Vec<u8> = pitches
        .iter()
        .copied()
        .filter(|key| key % 12 == 6)
        .collect();
    assert!(!anchors.is_empty(), "folded rows need octave anchors");
    assert_eq!(
        labels, anchors,
        "dense folded rows label only octave anchors"
    );
    for &key in &pitches {
        assert!(
            rt.find(&cell_key(&rt.state, key, 0)).is_some(),
            "missing cell {key}"
        );
    }
    for key in [60u8, 63, 65, 67] {
        assert!(
            rt.find(&cell_key(&rt.state, key, 0)).is_none(),
            "off-scale cell {key} still mounted"
        );
    }

    // Hit testing: a visible note cell selects the note; an empty cell draws
    // its exact folded pitch and undoes as one edit.
    rt.click(&cell_key(&rt.state, 64, 240));
    rt.frame(0.016);
    assert_eq!(
        selected_note_index(&rt.state, current(&rt.state).unwrap()),
        Some(0)
    );
    rt.click(&cell_key(&rt.state, pitches[0], 1440));
    rt.frame(0.016);
    let notes = notes_of(&rt)?;
    assert_eq!(notes.len(), count + 1);
    let added = notes.last().copied().expect("drawn note");
    assert_eq!((added.key, added.start), (pitches[0], 1440));
    assert!(rt.state.song.ctl.undo()?);
    rt.invalidate();
    rt.frame(0.016);

    // Vertical drag follows folded rows instead of chromatic semitone gaps.
    let from = rt
        .find(&cell_key(&rt.state, 64, 240))
        .expect("folded drag source");
    let to = rt
        .find(&cell_key(&rt.state, 68, 240))
        .expect("folded drag target");
    drag(&mut rt, from, to);
    let notes = notes_of(&rt)?;
    let moved = notes
        .iter()
        .find(|note| note.start == 240)
        .copied()
        .expect("moved note");
    assert_eq!((moved.key, moved.duration), (68, 360));
    assert!(rt.state.song.ctl.undo()?);
    rt.invalidate();
    rt.frame(0.016);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));

    // Scroll one octave: the folded map shifts and its cells follow. A full
    // 36-key-tone window anchored at 73 would pass MIDI 127, so the top edge
    // clamps the anchor to 66 and keeps the last 36 key tones through 126.
    rt.click("notes-up");
    rt.frame(0.016);
    let (up_pitches, up_vp) = folded_map(&rt)?;
    assert_eq!(up_vp.low, 66);
    assert_eq!(up_pitches.len(), 36);
    assert_eq!(up_pitches[0], 66);
    assert_eq!(up_pitches.last(), Some(&126));
    assert!(
        up_pitches
            .iter()
            .all(|&key| roll_scale::in_scale(6, Scale::Minor, key))
    );
    assert!(rt.find(&cell_key(&rt.state, up_pitches[0], 0)).is_some());
    assert!(rt.find(&cell_key(&rt.state, up_pitches[35], 0)).is_some());
    assert!(rt.find(&cell_key(&rt.state, pitches[0], 0)).is_none());
    rt.click("notes-down");
    rt.frame(0.016);
    let (back_pitches, back_vp) = folded_map(&rt)?;
    assert_eq!(back_vp.low, 54);
    assert_eq!(back_pitches.len(), 36);
    assert_eq!(back_pitches[0], 54);
    assert!(back_pitches.binary_search(&64).is_ok());
    assert!(rt.find(&cell_key(&rt.state, back_pitches[0], 0)).is_some());
    // Restore the opening folded viewport before the wheel/zoom checks.
    rt.update(|s, _| s.notes.window = Some(vp));
    rt.invalidate();
    rt.frame(0.016);

    // Plain wheel moves exactly one visible row in folded mode.
    let (x, y) = rt.find("notes-grid").unwrap();
    rt.wheel_event(
        rune::WheelEvent::new(0., 100.)
            .ticks(Some(1.))
            .notch(true)
            .at(x, y),
    );
    rt.frame(0.016);
    let (wheel_pitches, wheel_vp) = folded_map(&rt)?;
    assert_eq!(wheel_vp.low, pitches[1]);
    assert_eq!(wheel_pitches[0], pitches[1]);
    assert_eq!(wheel_pitches[..pitches.len() - 1], pitches[1..]);
    rt.wheel_event(
        rune::WheelEvent::new(0., -100.)
            .ticks(Some(-1.))
            .notch(true)
            .at(x, y),
    );
    rt.frame(0.016);
    let (_, back_vp) = folded_map(&rt)?;
    assert_eq!(back_vp.low, 61);

    // Time zoom changes columns only; every row and cell stays folded in place.
    let cells = |rt: &Runtime<Studio>| {
        rt.elements()
            .into_iter()
            .filter(|e| {
                !e.exiting
                    && e.key
                        .as_deref()
                        .is_some_and(|key| key.starts_with("notes-cell-"))
            })
            .count()
    };
    assert_eq!(cells(&rt), pitches.len() * 64);
    rt.click("notes-zoom-in");
    rt.frame(0.016);
    let (zoom_pitches, zoom_vp) = folded_map(&rt)?;
    assert_eq!(zoom_vp.zoom, 2);
    assert_eq!(zoom_pitches, pitches);
    assert_eq!(cells(&rt), pitches.len() * 32);
    rt.click("notes-zoom-out");
    rt.frame(0.016);

    // Pitch zoom rewrites cells and labels from the same narrowed map.
    rt.click(&cell_key(&rt.state, 64, 240));
    rt.frame(0.016);
    rt.click("notes-pitch-in");
    rt.frame(0.016);
    let (narrow_pitches, _) = folded_map(&rt)?;
    assert_eq!(narrow_pitches.len(), 24);
    assert!(narrow_pitches.binary_search(&64).is_ok());
    let mut narrow_labels: Vec<u8> = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting)
        .filter_map(|e| {
            e.key
                .as_deref()
                .and_then(|key| key.strip_prefix("roll-row-label-"))
                .and_then(|key| key.parse::<u8>().ok())
        })
        .collect();
    narrow_labels.sort_unstable();
    assert_eq!(narrow_labels, narrow_pitches);
    assert!(rt.find(&cell_key(&rt.state, 64, 240)).is_some());
    rt.click("notes-pitch-out");
    rt.frame(0.016);
    let (wide_pitches, _) = folded_map(&rt)?;
    assert_eq!(wide_pitches.len(), 36);
    assert!(wide_pitches.binary_search(&64).is_ok());
    assert!(rt.find(&cell_key(&rt.state, 64, 240)).is_some());
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    Ok(())
}

#[test]
fn folded_pitch_zoom_keeps_selected_chord_visible() -> anyhow::Result<()> {
    let folder =
        std::env::temp_dir().join(format!("rune-folded-chord-{}", rizz_core::ProjectId::new()));
    std::fs::create_dir(&folder)?;
    let path = folder.join("Folded Chord.rizz");
    crate::Controller::create(&path)?;
    let mut s = Studio::new(crate::Score::load(&path, true)?);
    let track = s.song.doc().tracks()[0].id();
    let id = s.song.ctl.append_midi_bars(track, 4)?;
    let clip = s.song.doc().tracks()[0].clip(id).unwrap().clone();
    s.song.ctl.set_midi_key(&clip, 0, Scale::Major)?;
    let clip = s.song.doc().tracks()[0].clip(id).unwrap().clone();
    s.song.ctl.insert_notes(&clip, 0, &[60, 64, 67], 180, 96)?;
    let index = s.song.doc().tracks()[0]
        .clips()
        .iter()
        .position(|clip| clip.id() == id)
        .expect("inserted clip");
    s.select_clip(0, index);
    s.switch(crate::Page::Notes);
    let mut rt = Runtime::new(s, crate::view, (1600., 940.), Env::new(true, 1.));
    rt.frame(0.);
    let original = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();

    rt.click("notes-scale-fold");
    rt.frame(0.016);
    assert!(rt.state.notes.fold);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    rt.click(&cell_key(&rt.state, 60, 0));
    rt.frame(0.016);
    let gather = rune::KeyEvent {
        key: rune::Key::Command('u'),
        mods: rune::Mods {
            ctrl: true,
            cmd: true,
            shift: true,
            ..Default::default()
        },
    };
    rt.key(gather.clone());
    rt.key_up(gather);
    rt.frame(0.016);
    assert_eq!(rt.state.notes.batch.count(), 3, "{}", rt.state.notice);
    for key in [60, 64, 67] {
        assert!(
            rt.find(&cell_key(&rt.state, key, 0)).is_some(),
            "key {key} before folded pitch zoom"
        );
    }

    rt.click("notes-pitch-in");
    rt.frame(0.016);
    let (pitches, _) = folded_map(&rt)?;
    assert_eq!(pitches.len(), 24);
    assert_eq!(rt.state.notes.batch.count(), 3);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    for key in [60, 64, 67] {
        assert!(pitches.contains(&key), "key {key} left folded row map");
        assert!(
            rt.find(&cell_key(&rt.state, key, 0)).is_some(),
            "key {key} after folded pitch zoom"
        );
    }
    drop(rt);
    std::fs::remove_dir_all(folder)?;
    Ok(())
}

#[test]
fn folded_keyboard_entry_ghost_and_selection_agree() -> anyhow::Result<()> {
    let mut rt = studio_runtime_sized(1600., 940.)?;
    rt.frame(0.);
    rt.update(|s, tx| {
        s.notes.toolbar_cursor = Some("notes-scale-fold".into());
        tx.focus("notes-toolbar", true);
    });
    rt.frame(0.016);
    key(&mut rt, rune::Key::Enter);
    assert!(rt.state.notes.fold);
    rt.click("notes-scale-lock");
    rt.frame(0.016);
    assert!(rt.state.notes.lock);

    // Default step root 60 is off-scale; stepping up lands on key 61, which
    // is the first visible folded row. Its ghost must use that same row.
    rt.click(super::STEP_MODE);
    rt.frame(0.016);
    rt.click("notes-step-key-up");
    rt.frame(0.016);
    let (pitches, _) = folded_map(&rt)?;
    assert_eq!(pitches[0], 61);
    let ghost = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some("notes-step-ghost"))
        .expect("step ghost");
    let cell_61 = cell_key(&rt.state, 61, 0);
    let cell = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(cell_61.as_str()))
        .expect("folded row cell");
    assert!(
        (ghost.rect[1] - cell.rect[1]).abs() <= 2.,
        "ghost {:?} cell {:?}",
        ghost.rect,
        cell.rect
    );

    // Keyboard activation writes the exact in-key pitch; one undo restores.
    let original = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    rt.update(|_, tx| tx.focus("notes-toolbar", true));
    rt.state.notes.toolbar_cursor = Some("notes-step-insert".into());
    rt.frame(0.016);
    key(&mut rt, rune::Key::Enter);
    let notes = notes_of(&rt)?;
    let inserted = notes
        .iter()
        .find(|note| note.start == 0 && note.key == 61)
        .copied()
        .expect("step-entered note");
    assert_eq!(inserted.duration, 480);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    assert!(rt.state.song.ctl.undo()?);
    rt.frame(0.016);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));

    // Zoom to twelve rows and scroll up; keyboard Home reveals the early
    // note through the folded map and selects it without editing.
    rt.click(&cell_key(&rt.state, 64, 240));
    rt.frame(0.016);
    for _ in 0..2 {
        rt.click("notes-pitch-in");
        rt.frame(0.016);
    }
    assert_eq!(visible_rows(&rt.state), 12);
    for _ in 0..2 {
        rt.click("notes-up");
        rt.frame(0.016);
    }
    let (scrolled, _) = folded_map(&rt)?;
    assert!(!scrolled.contains(&64));
    rt.update(|_, tx| tx.focus("notes-grid", true));
    rt.frame(0.016);
    key(&mut rt, rune::Key::Home);
    let (revealed, _) = folded_map(&rt)?;
    assert!(revealed.contains(&64), "{revealed:?}");
    assert!(rt.find(&cell_key(&rt.state, 64, 240)).is_some());
    assert_eq!(
        selected_note_index(&rt.state, current(&rt.state).unwrap()),
        Some(0)
    );
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    Ok(())
}
