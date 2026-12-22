//! Exercise the real footer, modal and piano roll with separate pointer frames.
use super::{Controller, Page, Score, Studio};
use rune::{Env, Pick, Runtime};
use std::{fs, path::PathBuf, sync::Arc};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn history(s: &Studio) -> (u64, usize, usize) {
    let ctl = &s.song.ctl;
    let stack = ctl.undo_stack();
    (ctl.document_revision(), stack.undo_len(), stack.redo_len())
}

fn dismiss(button: &str, save: bool) -> anyhow::Result<()> {
    let dir = std::env::temp_dir().join(format!("rune-modal-{}", rizz_core::ProjectId::new()));
    fs::create_dir(&dir)?;
    let scratch = Scratch(dir);
    let source = Controller::create(&scratch.0.join("Project.rizz"))?;
    let original = fs::read(&source)?;
    let copy = source.with_file_name("Project - Copy.rizz");
    let mut s = Studio::new(Score::load(&source, true)?);
    s.paths.local = scratch.0.join("profile");
    s.ui_zoom = 1.;
    let track = s.song.doc().tracks()[0].id();
    let clip = s.song.ctl.append_midi(track)?;
    // Keep a real redo branch: a stray edit would discard it even on Cancel.
    s.song.ctl.rename_track(track, "Later")?;
    assert!(s.song.ctl.undo()?);
    s.switch(Page::Notes);
    let mut rt = Runtime::new(s, crate::view, (1920., 1200.), Env::new(true, 1.));
    rt.frame(0.);
    // Taller rows put both button centres clear of the inter-row gutters.
    rt.click("notes-pitch-in");
    let before = rt.state.song.doc().clone();
    let lane = &before.tracks()[0];
    let grid = Controller::editable_midi_grid(lane, &lane.clips()[0])?;
    assert!(grid.notes.is_empty());
    let baseline = history(&rt.state);
    assert!(baseline.1 > 0 && baseline.2 > 0 && rt.state.dirty());

    rt.click("project-save-path");
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("project-path"));
    assert!(rt.file_dialog().is_none());
    let (x, y) = rt.find(button).expect("mounted path button");
    rt.pointer_move(x, y);
    rt.frame(0.016);
    let interactive = Pick::new().interactive(true);
    let hit = rt.element_at_with(x, y, interactive).expect("live button");
    assert_eq!(hit.key(), Some(button));
    assert!(rt.contains("project-path-dialog", x, y));
    // Geometric picking also sees behind the modal. The same cell must not
    // be a live pointer target until this particular gesture has finished.
    let cell = rt
        .elements_at_in("notes-grid", x, y)
        .into_iter()
        .find_map(|e| {
            e.key()
                .filter(|k| k.starts_with("notes-cell-"))
                .map(str::to_owned)
        })
        .expect("button centre must cover a note cell, not a gutter");
    assert!(!rt.contains_with(&cell, x, y, interactive));

    rt.pointer_down(x, y);
    rt.frame(0.016);
    assert!(rt.state.project_path.active(), "{button} dismissed on down");
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(history(&rt.state), baseline);
    assert!(rt.state.dirty() && !copy.exists());
    rt.pointer_up(x, y);
    for _ in 0..3 {
        rt.frame(0.016);
        assert!(
            Arc::ptr_eq(&before, rt.state.song.doc()),
            "{button} edited the roll"
        );
        assert_eq!(history(&rt.state), baseline);
    }
    assert!(!rt.state.project_path.active(), "{}", rt.state.notice);
    assert!(rt.find("project-path-dialog").is_none());
    assert_eq!(rt.state.dirty(), !save);
    let expected = if save { &copy } else { &source };
    assert_eq!(rt.state.song.ctl.source(), expected);
    assert_eq!(fs::read(&source)?, original);
    assert_eq!(copy.is_file(), save);
    if save {
        let saved = Controller::open_preserving(&copy, true)?;
        assert_eq!(saved.project(), &before);
    }

    // Positive control: a fresh click without moving the pointer must write
    // precisely the note beneath the former button, in one undo step.
    assert!(rt.contains_with(&cell, x, y, interactive));
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    let lane = &rt.state.song.doc().tracks()[0];
    let grid = Controller::editable_midi_grid(lane, &lane.clips()[0])?;
    assert_eq!(grid.notes.len(), 1, "{}", rt.state.notice);
    let note = &grid.notes[0];
    assert_eq!(
        cell,
        format!("notes-cell-{clip}-{}-{}", note.key, note.start)
    );
    let (revision, undo, redo) = history(&rt.state);
    assert!(revision > baseline.0 && rt.state.dirty());
    assert_eq!((undo, redo), (baseline.1 + 1, 0));
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[test]
fn save_as_release_does_not_write_through_to_notes() -> anyhow::Result<()> {
    dismiss("project-path-confirm", true)
}

#[test]
fn cancel_release_does_not_write_through_to_notes() -> anyhow::Result<()> {
    dismiss("project-path-cancel", false)
}
