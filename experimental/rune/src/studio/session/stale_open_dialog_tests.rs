use super::{Controller, Score, Studio, Transition, open};
use crate::session::{Palette, project_overlay};
use rune::{Cx, Env, Runtime, el};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> anyhow::Result<Self> {
        let dir = std::env::temp_dir().join(format!(
            "rune-stale-open-dialog-{}",
            rizz_core::ProjectId::new()
        ));
        fs::create_dir(&dir)?;
        Ok(Self(rizz_persist::paths::canonical_path(&dir)?))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn create_project_with_tempo(dir: &Path, name: &str, tempo: f64) -> anyhow::Result<PathBuf> {
    let target = dir.join(name);
    if (tempo - 120.).abs() < f64::EPSILON {
        return Controller::create(&target);
    }
    let seed = Controller::create(&dir.join(format!("Seed-{}.rizz", rizz_core::ProjectId::new())))?;
    let mut ctl = Controller::open(&seed, true)?;
    ctl.set_tempo(tempo)?;
    ctl.save_as(&target)?;
    drop(ctl);
    let _ = fs::remove_file(seed);
    Ok(rizz_persist::paths::canonical_path(&target)?)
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

#[test]
fn stale_native_open_after_revision_bump_at_same_document_preserves_state_and_retries_once()
-> anyhow::Result<()> {
    let dir = Scratch::new()?;
    let original = create_project_with_tempo(&dir.0, "Original.rizz", 120.)?;
    let candidate = create_project_with_tempo(&dir.0, "Candidate.rizz", 138.)?;
    let orig_bytes = fs::read(&original)?;
    let cand_bytes = fs::read(&candidate)?;

    let mut rt = overlay_runtime(&original)?;
    let session_before = rt.state.session_id;
    let doc_before = rt.state.song.doc().clone();
    let rev_before = rt.state.song.ctl.document_revision();
    let selection_before = (rt.state.track, rt.state.clip);

    rt.update(open);
    rt.frame(0.016);
    assert!(
        rt.file_dialog().is_some(),
        "native Open chooser must be open"
    );

    // Edit + undo returns to the exact same Arc<Document> while bumping revision.
    rt.state.song.ctl.set_tempo(143.)?;
    assert!(rt.state.song.ctl.undo()?);
    let rev_after_undo = rt.state.song.ctl.document_revision();
    assert!(Arc::ptr_eq(&doc_before, rt.state.song.doc()));
    assert!(rev_after_undo > rev_before);
    assert_eq!(rt.state.song.ctl.source(), original.as_path());
    assert!(!rt.state.dirty());
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), 0);
    assert_eq!(rt.state.song.ctl.undo_stack().redo_len(), 1);

    // Late native Open reply must be rejected with a retry notice and no replacement.
    rt.resolve_file_dialog(Some(candidate.clone())).unwrap();
    rt.frame(0.016);
    assert_eq!(
        rt.state.notice,
        "Project changed while choosing a file · retry Open"
    );
    assert_eq!(rt.state.session_id, session_before);
    assert_eq!(rt.state.song.ctl.source(), original.as_path());
    assert!(Arc::ptr_eq(&doc_before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.document_revision(), rev_after_undo);
    assert!(!rt.state.dirty());
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), 0);
    assert_eq!(rt.state.song.ctl.undo_stack().redo_len(), 1);
    assert_eq!((rt.state.track, rt.state.clip), selection_before);
    assert!(rt.state.prompt.is_none());
    assert!(rt.file_dialog().is_none());
    assert_eq!(fs::read(&original)?, orig_bytes);
    assert_eq!(fs::read(&candidate)?, cand_bytes);

    // A fresh native Open retry succeeds exactly once.
    rt.update(open);
    rt.frame(0.016);
    assert!(rt.file_dialog().is_some());
    rt.resolve_file_dialog(Some(candidate.clone())).unwrap();
    rt.frame(0.016);
    let retried_session = rt.state.session_id;
    let retried_doc = rt.state.song.doc().clone();
    assert_ne!(retried_session, session_before);
    assert_eq!(rt.state.song.ctl.source(), candidate.as_path());
    assert!((rt.state.song.doc().tempo().get() - 138.).abs() < f64::EPSILON);
    assert!(rt.state.prompt.is_none());
    assert!(rt.file_dialog().is_none());
    assert!(!rt.state.dirty());
    assert_eq!(fs::read(&original)?, orig_bytes);
    assert_eq!(fs::read(&candidate)?, cand_bytes);

    rt.frame(0.016);
    assert_eq!(rt.state.session_id, retried_session);
    assert!(Arc::ptr_eq(&retried_doc, rt.state.song.doc()));
    Ok(())
}

#[test]
fn stale_native_open_after_source_change_at_same_revision_preserves_state_and_retries_once()
-> anyhow::Result<()> {
    let dir = Scratch::new()?;
    let original = create_project_with_tempo(&dir.0, "Original.rizz", 120.)?;
    let candidate = create_project_with_tempo(&dir.0, "Candidate.rizz", 138.)?;
    let orig_bytes = fs::read(&original)?;
    let cand_bytes = fs::read(&candidate)?;

    let mut rt = overlay_runtime(&original)?;
    let session_before = rt.state.session_id;
    let doc_before = rt.state.song.doc().clone();
    let rev_before = rt.state.song.ctl.document_revision();
    let selection_before = (rt.state.track, rt.state.clip);

    rt.update(open);
    rt.frame(0.016);
    assert!(
        rt.file_dialog().is_some(),
        "native Open chooser must be open"
    );

    // Save As changes controller source while preserving document revision and Arc<Document>.
    let renamed = dir.0.join("Renamed.rizz");
    rt.state.song.ctl.save_as(&renamed)?;
    let renamed = rizz_persist::paths::canonical_path(&renamed)?;
    let renamed_bytes = fs::read(&renamed)?;
    assert_eq!(rt.state.song.ctl.source(), renamed.as_path());
    assert_eq!(rt.state.song.ctl.document_revision(), rev_before);
    assert!(Arc::ptr_eq(&doc_before, rt.state.song.doc()));
    assert_eq!(rt.state.session_id, session_before);

    // Late native Open reply must be rejected with a retry notice and no replacement.
    rt.resolve_file_dialog(Some(candidate.clone())).unwrap();
    rt.frame(0.016);
    assert_eq!(
        rt.state.notice,
        "Project changed while choosing a file · retry Open"
    );
    assert_eq!(rt.state.session_id, session_before);
    assert_eq!(rt.state.song.ctl.source(), renamed.as_path());
    assert!(Arc::ptr_eq(&doc_before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.document_revision(), rev_before);
    assert!(!rt.state.dirty());
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), 0);
    assert_eq!(rt.state.song.ctl.undo_stack().redo_len(), 0);
    assert_eq!((rt.state.track, rt.state.clip), selection_before);
    assert!(rt.state.prompt.is_none());
    assert!(rt.file_dialog().is_none());
    assert_eq!(fs::read(&original)?, orig_bytes);
    assert_eq!(fs::read(&renamed)?, renamed_bytes);
    assert_eq!(fs::read(&candidate)?, cand_bytes);

    // A fresh native Open retry succeeds exactly once.
    rt.update(open);
    rt.frame(0.016);
    assert!(rt.file_dialog().is_some());
    rt.resolve_file_dialog(Some(candidate.clone())).unwrap();
    rt.frame(0.016);
    let retried_session = rt.state.session_id;
    let retried_doc = rt.state.song.doc().clone();
    assert_ne!(retried_session, session_before);
    assert_eq!(rt.state.song.ctl.source(), candidate.as_path());
    assert!((rt.state.song.doc().tempo().get() - 138.).abs() < f64::EPSILON);
    assert!(rt.state.prompt.is_none());
    assert!(rt.file_dialog().is_none());
    assert!(!rt.state.dirty());
    assert_eq!(fs::read(&original)?, orig_bytes);
    assert_eq!(fs::read(&renamed)?, renamed_bytes);
    assert_eq!(fs::read(&candidate)?, cand_bytes);

    rt.frame(0.016);
    assert_eq!(rt.state.session_id, retried_session);
    assert!(Arc::ptr_eq(&retried_doc, rt.state.song.doc()));
    Ok(())
}

#[test]
fn stale_native_open_after_session_replacement_is_dropped_and_retries_once() -> anyhow::Result<()> {
    let dir = Scratch::new()?;
    let original = create_project_with_tempo(&dir.0, "Original.rizz", 120.)?;
    let replacement = create_project_with_tempo(&dir.0, "Replacement.rizz", 126.)?;
    let candidate = create_project_with_tempo(&dir.0, "Candidate.rizz", 138.)?;
    let orig_bytes = fs::read(&original)?;
    let repl_bytes = fs::read(&replacement)?;
    let cand_bytes = fs::read(&candidate)?;

    let mut rt = overlay_runtime(&original)?;
    let orig_session = rt.state.session_id;

    rt.update(open);
    rt.frame(0.016);
    assert!(
        rt.file_dialog().is_some(),
        "native Open chooser must be open"
    );

    // Replace the session owner while the original native Open chooser is outstanding.
    rt.update(|s, tx| s.request(Transition::Open(replacement.clone()), tx));
    rt.frame(0.016);
    let owner_session = rt.state.session_id;
    let owner_doc = rt.state.song.doc().clone();
    let owner_rev = rt.state.song.ctl.document_revision();
    let owner_selection = (rt.state.track, rt.state.clip);
    let owner_notice = rt.state.notice.clone();
    assert_ne!(owner_session, orig_session);
    assert_eq!(rt.state.song.ctl.source(), replacement.as_path());
    assert!((rt.state.song.doc().tempo().get() - 126.).abs() < f64::EPSILON);

    // Late reply from the superseded session must be silently dropped by Ticket::accept.
    rt.resolve_file_dialog(Some(candidate.clone())).unwrap();
    rt.frame(0.016);
    assert_eq!(rt.state.session_id, owner_session);
    assert_eq!(rt.state.song.ctl.source(), replacement.as_path());
    assert!(Arc::ptr_eq(&owner_doc, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.document_revision(), owner_rev);
    assert!(!rt.state.dirty());
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), 0);
    assert_eq!(rt.state.song.ctl.undo_stack().redo_len(), 0);
    assert_eq!((rt.state.track, rt.state.clip), owner_selection);
    assert!(rt.state.prompt.is_none());
    assert_eq!(rt.state.notice, owner_notice);
    assert!(rt.file_dialog().is_none());
    assert_eq!(fs::read(&original)?, orig_bytes);
    assert_eq!(fs::read(&replacement)?, repl_bytes);
    assert_eq!(fs::read(&candidate)?, cand_bytes);

    // A fresh native Open retry on the newer owner succeeds exactly once.
    rt.update(open);
    rt.frame(0.016);
    assert!(rt.file_dialog().is_some());
    rt.resolve_file_dialog(Some(candidate.clone())).unwrap();
    rt.frame(0.016);
    let retried_session = rt.state.session_id;
    let retried_doc = rt.state.song.doc().clone();
    assert_ne!(retried_session, owner_session);
    assert_ne!(retried_session, orig_session);
    assert_eq!(rt.state.song.ctl.source(), candidate.as_path());
    assert!((rt.state.song.doc().tempo().get() - 138.).abs() < f64::EPSILON);
    assert!(rt.state.prompt.is_none());
    assert!(rt.file_dialog().is_none());
    assert!(!rt.state.dirty());
    assert_eq!(fs::read(&original)?, orig_bytes);
    assert_eq!(fs::read(&replacement)?, repl_bytes);
    assert_eq!(fs::read(&candidate)?, cand_bytes);

    rt.frame(0.016);
    assert_eq!(rt.state.session_id, retried_session);
    assert!(Arc::ptr_eq(&retried_doc, rt.state.song.doc()));
    Ok(())
}
