use super::*;
use crate::{manifold, native_part};
use rizzdaw_cli::Staging;
use rune::{Env, Runtime};
use std::{
    fs,
    time::{Duration, Instant},
};

fn click(rt: &mut Runtime<Studio>, key: &str) {
    assert!(rt.find(key).is_some(), "missing {key}");
    rt.click(key);
    rt.frame(0.016);
}

fn added(dir: &Staging) -> anyhow::Result<Runtime<Studio>> {
    let source = Controller::create(&dir.path().join("Strings.rizz"))?;
    let mut s = Studio::new(Score::load(&source, true)?);
    s.paths.local = dir.path().join("config");
    s.switch(Page::Tracks);
    let mut rt = Runtime::new(s, crate::view, (1920., 1080.), Env::new(true, 1.));
    rt.frame(0.);
    click(&mut rt, "track-manifold");
    Ok(rt)
}

fn mounted(dir: &Staging) -> anyhow::Result<Runtime<Studio>> {
    let mut rt = added(dir)?;
    click(&mut rt, "part-12-0");
    Ok(rt)
}

#[test]
fn undo_cannot_orphan_a_strings_draft_before_a_history_fork() -> anyhow::Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    // Keep Add Strings at the top of document history. Inserting a note
    // first would undo the note instead of removing the draft's owner.
    let mut rt = added(&dir)?;
    let source = rt.state.song.ctl.source().to_owned();
    let original = fs::read(&source)?;
    let added = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    assert!(depth > 0);
    click(&mut rt, "part-tone");
    click(&mut rt, "manifold-preset-1");
    assert!(native_part::draft_pending(&rt.state));
    click(&mut rt, "menu-edit");
    click(&mut rt, "edit-undo");
    assert!(std::sync::Arc::ptr_eq(&added, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    assert!(!rt.state.song.ctl.undo_stack().can_redo());
    assert!(rt.state.notice.contains("Strings") && rt.state.notice.contains("Cancel"));
    assert!(native_part::draft_pending(&rt.state));
    assert!(rt.find("manifold-btn-Apply").is_some());
    click(&mut rt, "manifold-btn-Cancel");
    assert!(!native_part::draft_pending(&rt.state));
    assert!(std::sync::Arc::ptr_eq(&added, rt.state.song.doc()));
    click(&mut rt, "menu-edit");
    click(&mut rt, "edit-undo");
    assert_eq!(rt.state.song.doc().tracks().len() + 1, added.tracks().len());
    assert!(rt.state.song.ctl.undo_stack().can_redo());
    rt.update(|s, _| s.run(|ctl| ctl.set_tempo(131.)));
    assert!(!rt.state.song.ctl.undo_stack().can_redo());
    rt.update(|s, tx| s.request(Transition::Close, tx));
    assert!(matches!(rt.state.prompt, Some(Transition::Close)));
    assert_eq!(fs::read(source)?, original);
    Ok(())
}

fn blocked(rt: &mut Runtime<Studio>, dir: &Staging) {
    let session = rt.state.session_id;
    let next = dir.path().join("Next.rizz");
    rt.update(|s, tx| {
        s.request(Transition::New(next.clone(), None), tx);
        assert!(!next.exists() && s.prompt.is_none());
        s.allow_close = true;
        assert!(matches!(close_request(s, tx), CloseResponse::Defer));
        assert!(!s.allow_close);
        assert!(matches!(quit_request(s, tx), QuitResponse::Defer));
        // A decision approved before the edit began must recheck at exit.
        s.proceed(Transition::Quit, tx);
        assert!(!s.allow_close && s.prompt.is_none());
        assert_eq!(s.session_id, session);
    });
}

#[test]
fn clean_document_with_strings_draft_defers_replacement_and_exit() -> anyhow::Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut rt = mounted(&dir)?;
    rt.update(Studio::save_current);
    click(&mut rt, "part-tone");
    click(&mut rt, "manifold-preset-1");
    assert!(!rt.state.dirty() && native_part::draft_pending(&rt.state));
    blocked(&mut rt, &dir);
    assert!(rt.state.notice.contains("Strings") && rt.state.notice.contains("Apply"));
    assert!(native_part::draft_pending(&rt.state));
    click(&mut rt, "manifold-btn-Apply");
    assert!(rt.state.dirty());
    rt.update(|s, tx| s.request(Transition::Quit, tx));
    assert!(matches!(rt.state.prompt, Some(Transition::Quit)));
    Ok(())
}

#[test]
fn late_strings_draft_preserves_the_original_dirty_decision() -> anyhow::Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut rt = mounted(&dir)?;
    let source = rt.state.song.ctl.source().to_owned();
    let original = fs::read(&source)?;
    let next = dir.path().join("Next.rizz");
    rt.update(|s, tx| s.request(Transition::New(next.clone(), None), tx));
    rt.frame(0.016);
    click(&mut rt, "save-path-continue");
    click(&mut rt, "project-path-select-name");
    rt.paste("Delayed.rizz");
    rt.frame(0.016);
    // Another presentation can stage a draft without changing the revision.
    manifold::dispatch(&mut rt.state, manifold::Action::SelectPreset(1));
    assert!(native_part::draft_pending(&rt.state));
    click(&mut rt, "project-path-confirm");
    assert!(!dir.path().join("Delayed.rizz").exists());
    assert!(rt.state.project_path.active() && rt.state.dirty());
    click(&mut rt, "project-path-cancel");
    rt.update(|s, tx| assert!(matches!(quit_request(s, tx), QuitResponse::Defer)));
    for key in ["save-and-continue", "discard"] {
        click(&mut rt, key);
        assert!(matches!(&rt.state.prompt, Some(Transition::New(p, None)) if p == &next));
        assert!(!next.exists() && rt.state.dirty() && !rt.state.allow_close);
        assert_eq!(fs::read(&source)?, original);
    }
    click(&mut rt, "cancel-discard");
    assert!(native_part::draft_pending(&rt.state));
    manifold::dispatch(&mut rt.state, manifold::Action::Cancel);
    rt.update(|s, tx| s.request(Transition::Close, tx));
    assert!(matches!(rt.state.prompt, Some(Transition::Close)));
    Ok(())
}

#[test]
fn strings_print_survives_exit_requests_until_the_clip_commits() -> anyhow::Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut rt = mounted(&dir)?;
    let track = rt.state.track;
    rt.update(Studio::save_current);
    click(&mut rt, "part-print");
    assert!(native_part::print_pending(&rt.state) && !rt.state.dirty());
    blocked(&mut rt, &dir);
    assert!(rt.state.notice.contains("Strings print"));
    let deadline = Instant::now() + Duration::from_secs(15);
    while native_part::print_pending(&rt.state) {
        anyhow::ensure!(Instant::now() < deadline, "{}", rt.state.notice);
        rt.update(|s, tx| {
            native_part::poll(s, tx);
        });
        std::thread::sleep(Duration::from_millis(4));
    }
    assert_eq!(rt.state.song.doc().tracks()[track].clips().len(), 1);
    rt.update(|s, tx| s.request(Transition::Close, tx));
    assert!(matches!(rt.state.prompt, Some(Transition::Close)));
    Ok(())
}
