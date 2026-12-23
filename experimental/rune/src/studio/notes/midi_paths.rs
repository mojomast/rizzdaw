use super::{Controller, Page, Studio, current, export, import};
use rune::{Env, Key, KeyEvent, Mods, Runtime};
use std::{fs, path::Path, sync::Arc, time::Instant};

// 480 PPQ, E4 at tick 240 for one beat, velocity 96.
const PHRASE: &[u8] = b"MThd\0\0\0\x06\0\0\0\x01\x01\xe0MTrk\0\0\0\x0e\x81\x70\x92\x40\x60\x83\x60\x82\x40\0\0\xff\x2f\0";

fn mount(dir: &Path) -> anyhow::Result<Runtime<Studio>> {
    let source = Controller::create(&dir.join("Song.rizz"))?;
    let mut s = Studio::new(crate::Score::load(&source, true)?);
    s.paths.local = dir.join("profile");
    s.layout = Default::default();
    s.ui_zoom = 1.;
    let track = s.song.doc().tracks()[0].id();
    let midi = dir.join("Original.mid");
    fs::write(&midi, PHRASE)?;
    s.song.ctl.import_midi(track, &midi)?;
    s.song.reindex();
    s.select_clip(0, 0);
    s.switch(Page::Notes);
    let mut rt = Runtime::new(s, crate::view, (1600., 960.), Env::new(true, 1.));
    settle(&mut rt);
    Ok(rt)
}

fn settle(rt: &mut Runtime<Studio>) {
    rt.frame(0.016);
    rt.frame(0.016);
}

fn fallback(rt: &mut Runtime<Studio>, save: bool, late: &Path) {
    rt.click(if save { "notes-export" } else { "notes-import" });
    settle(rt);
    assert!(rt.file_dialog().is_some());
    // The outstanding native request forces a real chooser error on the next one.
    if save {
        rt.update(export);
    } else {
        rt.update(import);
    }
    settle(rt);
    assert_eq!(rt.presented_focus_key(), Some("project-path"));
    let before = rt.state.song.doc().clone();
    rt.resolve_file_dialog(Some(late.to_owned())).unwrap();
    settle(rt);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert!(rt.state.project_path.active());
}

fn enter(rt: &mut Runtime<Studio>, path: &Path) {
    assert_eq!(rt.presented_focus_key(), Some("project-path"));
    rt.key(KeyEvent {
        key: Key::Command('a'),
        mods: Mods {
            cmd: true,
            ..Default::default()
        },
    });
    rt.paste(path.to_str().unwrap());
    rt.frame(0.016);
    rt.key(KeyEvent::from(Key::Enter));
    settle(rt);
}

#[test]
fn mounted_midi_error_retries_and_round_trips_one_undoable_append() -> anyhow::Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut rt = mount(dir.path())?;
    let source = rt.state.song.ctl.source().to_owned();
    let saved = fs::read(&source)?;
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let output = dir.path().join("Lead 夜.MIDI");
    let occupied = dir.path().join("Occupied.mid");
    fs::write(&occupied, b"preserve")?;
    fallback(&mut rt, true, &output);
    assert!(!output.exists());
    for invalid in [
        dir.path().join("Wrong.wav"),
        dir.path().join("NoExtension"),
        occupied.clone(),
    ] {
        enter(&mut rt, &invalid);
        assert!(rt.state.project_path.active());
        if invalid != occupied {
            assert!(!invalid.exists() && !invalid.with_extension("mid").exists());
        }
    }
    assert_eq!(fs::read(&occupied)?, b"preserve");
    enter(&mut rt, &output);
    assert!(!rt.state.project_path.active());
    assert!(fs::read(&output)?.starts_with(b"MThd"));
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));

    fallback(&mut rt, false, &output);
    for invalid in [
        Path::new("relative.mid"),
        Path::new("file:///phrase.mid"),
        &source,
        &occupied,
    ] {
        enter(&mut rt, invalid);
        assert!(rt.state.project_path.active());
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!((rt.state.track, rt.state.clip), (0, 0));
    }
    assert!(rt.state.notice.contains("Invalid MIDI header"));
    enter(&mut rt, &output);
    assert!(!rt.state.project_path.active());
    assert!(rt.state.page == Page::Notes);
    assert_eq!((rt.state.track, rt.state.clip), (0, 1));
    let clip = current(&rt.state).unwrap();
    assert_eq!(clip.start().get(), 3840);
    let grid = Controller::midi_grid(clip)?;
    assert_eq!(grid.notes.len(), 1);
    let n = grid.notes[0];
    assert_eq!((n.start, n.duration, n.key, n.velocity), (480, 960, 64, 96));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.source(), source);
    assert_eq!(fs::read(source)?, saved);
    Ok(())
}

#[test]
fn cancelled_midi_chooser_disarms_stationary_press_and_existing_note_move() -> anyhow::Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut rt = mount(dir.path())?;
    let doc = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let selected = rt.state.notes.selected.as_ref().map(|(_, i)| *i);
    // The fixture's E4 spans ticks 480..1440. Its visible sustain is an
    // existing-note target; use a separate empty cell to exercise creation.
    for (from, to, creating) in [(1920, 1920, true), (960, 960, false), (480, 1920, false)] {
        let start = rt
            .find(&super::tests::cell_key(&rt.state, 64, from))
            .unwrap();
        let end = rt.find(&super::tests::cell_key(&rt.state, 64, to)).unwrap();
        rt.pointer_down(start.0, start.1);
        settle(&mut rt);
        if from != to {
            rt.pointer_move(end.0, end.1);
            settle(&mut rt);
        }
        assert_eq!(rt.state.notes.create.is_some(), creating);
        assert_eq!(rt.state.notes.drag.is_some(), !creating);
        rt.update(import);
        settle(&mut rt);
        rt.resolve_file_dialog(None).unwrap();
        settle(&mut rt);
        rt.pointer_up(end.0, end.1);
        settle(&mut rt);
        assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        assert_eq!(rt.state.notes.selected.as_ref().map(|(_, i)| *i), selected);
    }
    rt.click(&super::tests::cell_key(&rt.state, 64, 1920));
    settle(&mut rt);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
    Ok(())
}

#[test]
fn midi_chooser_retires_held_piano_roll_draw_before_cancel() -> anyhow::Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut rt = mount(dir.path())?;
    let doc = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let start = rt
        .find(&super::tests::cell_key(&rt.state, 64, 1680))
        .unwrap();
    let end = rt
        .find(&super::tests::cell_key(&rt.state, 64, 1920))
        .unwrap();
    rt.pointer_down(start.0, start.1);
    settle(&mut rt);
    rt.pointer_move(end.0, end.1);
    settle(&mut rt);
    assert!(rt.state.notes.create.is_some());
    rt.update(import);
    settle(&mut rt);
    assert!(rt.file_dialog().is_some());
    assert!(rt.state.notes.create.is_none());
    rt.resolve_file_dialog(None).unwrap();
    settle(&mut rt);
    rt.pointer_up(end.0, end.1);
    settle(&mut rt);
    assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    // The cancelled gesture must not disable the next deliberate edit.
    rt.click(&super::tests::cell_key(&rt.state, 64, 1680));
    settle(&mut rt);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
    Ok(())
}

#[test]
fn mounted_midi_cancel_selection_revision_and_take_retire_requests() -> anyhow::Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut rt = mount(dir.path())?;
    let midi = dir.path().join("Original.mid");
    let output = dir.path().join("Stale.mid");
    let before = rt.state.song.doc().clone();
    rt.click("notes-import");
    settle(&mut rt);
    rt.resolve_file_dialog(None).unwrap();
    settle(&mut rt);
    assert!(!rt.state.project_path.active());
    fallback(&mut rt, false, &midi);
    rt.key(KeyEvent::from(Key::Escape));
    settle(&mut rt);
    assert!(!rt.state.project_path.active());
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));

    fallback(&mut rt, false, &midi);
    rt.state.song.ctl.set_tempo(143.)?;
    assert!(rt.state.song.ctl.undo()?);
    enter(&mut rt, &midi);
    assert!(!rt.state.project_path.active());
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));

    rt.update(import);
    settle(&mut rt);
    rt.resolve_file_dialog(Some(midi.clone())).unwrap();
    settle(&mut rt);
    assert_eq!(rt.state.clip, 1);
    let after = rt.state.song.doc().clone();
    fallback(&mut rt, true, &output);
    rt.state.select_clip(0, 0);
    enter(&mut rt, &output);
    assert!(!rt.state.project_path.active() && !output.exists());

    fallback(&mut rt, false, &midi);
    let _writer = rt.state.midiin.input.inject("Keys");
    rt.state
        .midiin
        .input
        .start_take(Instant::now(), 120., 0)
        .unwrap();
    enter(&mut rt, &midi);
    assert!(rt.state.midiin.active());
    assert!(!rt.state.project_path.active());
    assert!(Arc::ptr_eq(&after, rt.state.song.doc()));
    Ok(())
}
