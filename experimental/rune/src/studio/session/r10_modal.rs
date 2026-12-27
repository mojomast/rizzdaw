//! Exercise the real footer, modal and piano roll with separate pointer frames.
use super::{Controller, Page, Score, Studio, Transition};
use rizz_core::{ClipId, Document};
use rune::{AppSpec, Env, Key, KeyEvent, Mods, Pick, Runtime};
use std::{fs, path::PathBuf, sync::Arc};

const FOOTER: &str = "project-path-actions";
const DIALOG: &str = "project-path-dialog";
const CONFIRM: &str = "project-path-confirm";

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

struct Roll {
    _scratch: Scratch,
    source: PathBuf,
    original: Vec<u8>,
    clip: ClipId,
    before: Arc<Document>,
    baseline: (u64, usize, usize),
}

fn mounted() -> anyhow::Result<(Runtime<Studio>, Roll)> {
    let dir = std::env::temp_dir().join(format!("rune-modal-{}", rizz_core::ProjectId::new()));
    fs::create_dir(&dir)?;
    let scratch = Scratch(dir);
    let source = Controller::create(&scratch.0.join("Project.rizz"))?;
    let original = fs::read(&source)?;
    let mut s = Studio::new(Score::load(&source, true)?);
    s.paths.local = scratch.0.join("profile");
    s.ui_zoom = 1.;
    let track = s.song.doc().tracks()[0].id();
    let clip = s.song.ctl.append_midi(track)?;
    // Keep a real redo branch: a stray edit would discard it even on Cancel.
    s.song.ctl.rename_track(track, "Later")?;
    assert!(s.song.ctl.undo()?);
    s.switch(Page::Notes);
    let size = (1920., 1200.);
    let mut rt = AppSpec {
        on_key: Some(crate::studio_key),
        ..AppSpec::without_init("Studio", size, crate::view)
    }
    .with_state(s)
    .on_key_capture(crate::studio_key_capture)
    .headless_runtime(size, Env::new(true, 1.));
    rt.frame(0.);
    // Taller rows put both button centres clear of the inter-row gutters.
    rt.click("notes-pitch-in");
    rt.click("project-path-toggle");
    rt.frame(0.016);
    let before = rt.state.song.doc().clone();
    let lane = &before.tracks()[0];
    let grid = Controller::editable_midi_grid(lane, &lane.clips()[0])?;
    assert!(grid.notes.is_empty());
    let baseline = history(&rt.state);
    assert!(baseline.1 > 0 && baseline.2 > 0 && rt.state.dirty());
    Ok((
        rt,
        Roll {
            _scratch: scratch,
            source,
            original,
            clip,
            before,
            baseline,
        },
    ))
}

impl Roll {
    fn unchanged(&self, rt: &Runtime<Studio>) {
        assert!(Arc::ptr_eq(&self.before, rt.state.song.doc()));
        assert_eq!(history(&rt.state), self.baseline);
    }

    // Positive control: a fresh click without moving the pointer must write
    // precisely the note beneath the former modal, in one undo step.
    fn fresh_click(
        &self,
        rt: &mut Runtime<Studio>,
        cell: &str,
        x: f32,
        y: f32,
    ) -> anyhow::Result<()> {
        self.unchanged(rt);
        assert_eq!(rt.presented_focus_key(), Some(FOOTER));
        assert!(!rt.pressing());
        assert!(rt.contains_with(cell, x, y, Pick::new().interactive(true)));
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
            format!("notes-cell-{}-{}-{}", self.clip, note.key, note.start)
        );
        let (revision, undo, redo) = history(&rt.state);
        assert!(revision > self.baseline.0 && rt.state.dirty());
        assert_eq!((undo, redo), (self.baseline.1 + 1, 0));
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&self.before, rt.state.song.doc()));
        Ok(())
    }
}

fn path_field(rt: &Runtime<Studio>) -> String {
    assert_eq!(rt.presented_focus_key(), Some("project-path"));
    assert!(rt.file_dialog().is_none());
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("project-path"))
        .and_then(|e| e.text)
        .expect("mounted path input")
}

fn press(rt: &mut Runtime<Studio>, key: Key, mods: Mods) {
    let event = KeyEvent { key, mods };
    rt.key(event.clone());
    rt.key_up(event);
    rt.frame(0.016);
}

fn paste_path(rt: &mut Runtime<Studio>, path: &std::path::Path) {
    assert_eq!(rt.presented_focus_key(), Some("project-path"));
    press(
        rt,
        Key::Command('a'),
        Mods {
            cmd: true,
            ..Default::default()
        },
    );
    let text = path.to_str().unwrap();
    rt.paste(text);
    rt.frame(0.016);
    assert_eq!(path_field(rt), text);
}

fn press_button(rt: &mut Runtime<Studio>, button: &str) -> (String, f32, f32) {
    let (x, y) = rt.find(button).expect("mounted path button");
    rt.pointer_move(x, y);
    rt.frame(0.016);
    let interactive = Pick::new().interactive(true);
    let hit = rt.element_at_with(x, y, interactive).expect("live button");
    assert_eq!(hit.key(), Some(button));
    assert!(rt.contains(DIALOG, x, y));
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
    assert!(rt.pressing());
    assert_eq!(rt.presented_focus_key(), Some(button));
    assert!(rt.state.project_path.active(), "{button} dismissed on down");
    (cell, x, y)
}

fn dismiss(button: &str, save: bool) -> anyhow::Result<()> {
    let (mut rt, roll) = mounted()?;
    let copy = roll.source.with_file_name("Take.rizz");
    rt.click("project-save-path");
    rt.frame(0.016);
    paste_path(&mut rt, &copy);
    let (cell, x, y) = press_button(&mut rt, button);
    roll.unchanged(&rt);
    assert!(rt.state.dirty() && !copy.exists());
    rt.pointer_up(x, y);
    for _ in 0..3 {
        rt.frame(0.016);
        roll.unchanged(&rt);
    }
    assert!(!rt.state.project_path.active(), "{}", rt.state.notice);
    assert!(rt.find(DIALOG).is_none());
    assert_eq!(rt.state.dirty(), !save);
    let expected = if save { &copy } else { &roll.source };
    assert_eq!(rt.state.song.ctl.source(), expected);
    assert_eq!(fs::read(&roll.source)?, roll.original);
    assert!(!roll.source.with_file_name("Project - Copy.rizz").exists());
    assert_eq!(copy.is_file(), save);
    if save {
        let saved = Controller::open_preserving(&copy, true)?;
        assert_eq!(saved.project(), &roll.before);
    }
    roll.fresh_click(&mut rt, &cell, x, y)
}

#[test]
fn save_as_release_does_not_write_through_to_notes() -> anyhow::Result<()> {
    dismiss(CONFIRM, true)
}

#[test]
fn cancel_release_does_not_write_through_to_notes() -> anyhow::Result<()> {
    dismiss("project-path-cancel", false)
}

fn outside_cell(rt: &Runtime<Studio>, dialog: &str) -> (String, f32, f32) {
    let (cell, x, y) = rt
        .elements()
        .into_iter()
        .find_map(|e| {
            let key = e.key.filter(|k| k.starts_with("notes-cell-"))?;
            let (x, y) = rt.find(&key)?;
            (!rt.contains(dialog, x, y) && rt.contains(&key, x, y)).then_some((key, x, y))
        })
        .expect("mounted note cell outside dialog");
    assert!(!rt.contains_with(&cell, x, y, Pick::new().interactive(true)));
    (cell, x, y)
}

#[test]
fn save_drag_outside_releases_capture_without_saving_or_drawing() -> anyhow::Result<()> {
    let (mut rt, roll) = mounted()?;
    let destination = roll.source.with_file_name("Dragged.rizz");
    rt.click("project-save-path");
    rt.frame(0.016);
    paste_path(&mut rt, &destination);
    let (cell, x, y) = outside_cell(&rt, DIALOG);
    press_button(&mut rt, CONFIRM);
    rt.pointer_move(x, y);
    rt.frame(0.016);
    assert!(rt.pressing());
    assert_eq!(rt.presented_focus_key(), Some(CONFIRM));
    roll.unchanged(&rt);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert!(!rt.pressing());
    assert!(rt.state.project_path.active());
    roll.unchanged(&rt);
    // The path modal also swallows a fresh outside press, without dismissal.
    rt.pointer_down(x, y);
    rt.frame(0.016);
    assert!(!rt.pressing());
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert!(rt.state.project_path.active());
    press(&mut rt, Key::Escape, Mods::default());
    assert!(!rt.state.project_path.active());
    assert!(!destination.exists() && rt.state.dirty());
    assert_eq!(rt.state.song.ctl.source(), roll.source);
    assert_eq!(fs::read(&roll.source)?, roll.original);
    roll.fresh_click(&mut rt, &cell, x, y)
}

#[test]
fn dirty_open_outside_dismissal_owns_up_and_restores_footer() -> anyhow::Result<()> {
    let (mut rt, roll) = mounted()?;
    let other = Controller::create(&roll.source.with_file_name("Other.rizz"))?;
    let other_bytes = fs::read(&other)?;
    rt.click("project-open-path");
    rt.frame(0.016);
    paste_path(&mut rt, &other);
    let (_, x, y) = press_button(&mut rt, CONFIRM);
    assert!(rt.state.prompt.is_none());
    roll.unchanged(&rt);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert!(!rt.pressing() && !rt.state.project_path.active());
    assert!(matches!(&rt.state.prompt, Some(Transition::Open(path)) if path == &other));
    assert_eq!(rt.presented_focus_key(), Some("save-and-continue"));
    roll.unchanged(&rt);
    // Unlike path entry, the dirty prompt closes on outside DOWN. The grid
    // is live again before UP, but never received the start of the gesture.
    let (cell, x, y) = outside_cell(&rt, "unsaved");
    rt.pointer_move(x, y);
    rt.frame(0.016);
    rt.pointer_down(x, y);
    rt.frame(0.016);
    assert!(rt.state.prompt.is_none() && rt.find("unsaved").is_none());
    assert!(!rt.pressing());
    assert_eq!(rt.presented_focus_key(), Some(FOOTER));
    assert!(rt.contains_with(&cell, x, y, Pick::new().interactive(true)));
    roll.unchanged(&rt);
    rt.pointer_up(x, y);
    for _ in 0..3 {
        rt.frame(0.016);
        roll.unchanged(&rt);
    }
    assert!(rt.state.dirty());
    assert_eq!(rt.state.song.ctl.source(), roll.source);
    assert_eq!(fs::read(&roll.source)?, roll.original);
    assert_eq!(fs::read(other)?, other_bytes);
    roll.fresh_click(&mut rt, &cell, x, y)
}

#[test]
fn path_input_undo_redo_is_local_until_escape_restores_document_shortcuts() -> anyhow::Result<()> {
    let (mut rt, roll) = mounted()?;
    rt.click("project-save-path");
    rt.frame(0.016);
    let suggestion = path_field(&rt);
    let destination = roll.source.with_file_name("Take 夜.rizz");
    paste_path(&mut rt, &destination);
    roll.unchanged(&rt);
    let undo = Mods {
        cmd: true,
        ..Default::default()
    };
    let redo = Mods {
        shift: true,
        ..undo
    };
    press(&mut rt, Key::Command('z'), undo);
    assert_eq!(path_field(&rt), suggestion);
    roll.unchanged(&rt);
    press(&mut rt, Key::Command('z'), redo);
    assert_eq!(path_field(&rt), destination.to_str().unwrap());
    roll.unchanged(&rt);
    press(&mut rt, Key::Escape, Mods::default());
    assert_eq!(rt.presented_focus_key(), Some(FOOTER));
    assert!(!rt.state.project_path.active() && !destination.exists());
    roll.unchanged(&rt);
    press(&mut rt, Key::Command('z'), redo);
    assert_eq!(rt.state.song.doc().tracks()[0].name(), "Later");
    assert_eq!(rt.state.song.ctl.undo_stack().redo_len(), 0);
    press(&mut rt, Key::Command('z'), undo);
    assert!(Arc::ptr_eq(&roll.before, rt.state.song.doc()));
    let (revision, undo, redo) = history(&rt.state);
    assert!(revision > roll.baseline.0 && rt.state.dirty());
    assert_eq!((undo, redo), (roll.baseline.1, roll.baseline.2));
    Ok(())
}
