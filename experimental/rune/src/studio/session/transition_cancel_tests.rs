use super::{Controller, Score, Studio, Transition, save_dialog};
use crate::session::{Palette, project_overlay};
use rune::{Cx, Env, Runtime, el};
use std::{fs, path::Path, sync::Arc};

struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new() -> anyhow::Result<Self> {
        let dir = std::env::temp_dir().join(format!(
            "rune-transition-cancel-{}",
            rizz_core::ProjectId::new()
        ));
        fs::create_dir(&dir)?;
        Ok(Self(dir))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn overlay_runtime(path: &Path) -> anyhow::Result<Runtime<Studio>> {
    let studio = Studio::new(Score::load(path, true)?);
    let mut rt = Runtime::new(
        studio,
        |s: &Studio, _: &mut Cx<Studio>| {
            let p = Palette::new(s.style, 640., 400., 1.);
            project_overlay(s, &p, 640., 400., el().size(640., 400.))
        },
        (640., 400.),
        Env::new(true, 1.),
    );
    rt.frame(0.);
    Ok(rt)
}

fn dirty_two_track_session(rt: &mut Runtime<Studio>, name: &str) -> anyhow::Result<()> {
    rt.state.song.ctl.add_track("Second")?;
    let id = rt.state.song.doc().tracks()[1].id();
    rt.state.song.ctl.rename_track(id, name)?;
    rt.state.song.ctl.rename_track(id, "Transient")?;
    assert!(rt.state.song.ctl.undo()?);
    rt.state.track = 1;
    rt.state.clip = 0;
    Ok(())
}

fn state_snapshot(
    rt: &Runtime<Studio>,
) -> (rizz_core::ProjectId, u64, usize, usize, (usize, usize)) {
    (
        rt.state.session_id,
        rt.state.song.ctl.document_revision(),
        rt.state.song.ctl.undo_stack().undo_len(),
        rt.state.song.ctl.undo_stack().redo_len(),
        (rt.state.track, rt.state.clip),
    )
}

fn assert_state_snapshot(
    rt: &Runtime<Studio>,
    snapshot: (rizz_core::ProjectId, u64, usize, usize, (usize, usize)),
) {
    assert_eq!(
        state_snapshot(rt),
        snapshot,
        "session, revision, history and selection must be preserved"
    );
}

#[test]
fn dirty_new_cancel_preserves_edit_history_selection_and_active_document() -> anyhow::Result<()> {
    let dir = Scratch::new()?;
    let source = Controller::create(&dir.0.join("Original.rizz"))?;
    let source_bytes = fs::read(&source)?;
    let new_target = dir.0.join("Abandoned.rizz");
    let mut rt = overlay_runtime(&source)?;
    dirty_two_track_session(&mut rt, "Unsaved new edit")?;
    let document = rt.state.song.doc().clone();
    let snapshot = state_snapshot(&mut rt);
    assert!(snapshot.2 > 0 && snapshot.3 == 1);
    assert!(rt.state.dirty());

    rt.update(|s, tx| save_dialog(s, tx, true));
    rt.frame(0.016);
    rt.resolve_file_dialog(Some(new_target.clone())).unwrap();
    rt.frame(0.016);
    assert!(matches!(
        &rt.state.prompt,
        Some(Transition::New(path, None)) if path == &new_target
    ));
    assert!(!new_target.exists());
    assert!(rt.find("cancel-discard").is_some());

    rt.click("cancel-discard");
    rt.frame(0.016);
    assert!(rt.state.prompt.is_none());
    assert!(rt.state.dirty());
    assert!(Arc::ptr_eq(rt.state.song.doc(), &document));
    assert_state_snapshot(&rt, snapshot);
    assert_eq!(rt.state.song.ctl.source(), source.as_path());
    assert_eq!(rt.state.song.doc().tracks()[1].name(), "Unsaved new edit");
    assert!(!new_target.exists());
    assert_eq!(fs::read(&source)?, source_bytes);
    Ok(())
}

#[test]
fn dirty_open_save_as_cancel_leaves_original_session_active() -> anyhow::Result<()> {
    let dir = Scratch::new()?;
    // Reserved backup names intentionally have no in-place target, so Save
    // and continue must use Save As even though the project already exists.
    let source = Controller::create(&dir.0.join("Rune Backup original.rizz"))?;
    let other = Controller::create(&dir.0.join("Other.rizz"))?;
    let source_bytes = fs::read(&source)?;
    let other_bytes = fs::read(&other)?;
    let entries_before: Vec<_> = fs::read_dir(&dir.0)?
        .map(|entry| entry.unwrap().file_name())
        .collect();
    let mut rt = overlay_runtime(&source)?;
    assert!(rt.state.target.is_none());
    dirty_two_track_session(&mut rt, "Unsaved open edit")?;
    let document = rt.state.song.doc().clone();
    let snapshot = state_snapshot(&mut rt);
    assert!(rt.state.dirty());

    rt.update(|s, tx| s.request(Transition::Open(other.clone()), tx));
    rt.frame(0.016);
    assert!(matches!(
        &rt.state.prompt,
        Some(Transition::Open(path)) if path == &other
    ));
    rt.click("save-and-continue");
    rt.frame(0.016);
    assert!(rt.file_dialog().is_some(), "Save As chooser must be open");

    rt.resolve_file_dialog(None).unwrap();
    rt.frame(0.016);
    assert!(matches!(
        &rt.state.prompt,
        Some(Transition::Open(path)) if path == &other
    ));
    assert!(rt.state.dirty());
    assert!(rt.state.target.is_none());
    assert!(Arc::ptr_eq(rt.state.song.doc(), &document));
    assert_state_snapshot(&rt, snapshot);
    assert_eq!(rt.state.song.ctl.source(), source.as_path());
    assert_eq!(fs::read(&source)?, source_bytes);
    assert_eq!(fs::read(&other)?, other_bytes);
    let entries_after: Vec<_> = fs::read_dir(&dir.0)?
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(
        entries_after, entries_before,
        "cancel wrote no partial save"
    );

    rt.click("cancel-discard");
    rt.frame(0.016);
    assert!(rt.state.prompt.is_none());
    assert!(rt.state.dirty());
    assert!(Arc::ptr_eq(rt.state.song.doc(), &document));
    assert_state_snapshot(&rt, snapshot);
    assert_eq!(rt.state.song.ctl.source(), source.as_path());
    assert_eq!(fs::read(&source)?, source_bytes);
    assert_eq!(fs::read(&other)?, other_bytes);
    Ok(())
}
