use super::{Controller, Score, Studio, Transition, save_and_continue, save_dialog};
use rune::{Cx, Env, Runtime, el};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

#[path = "frontend_dialog_tests.rs"]
mod frontend_dialog_tests;
#[path = "path_select_all_tests.rs"]
mod path_select_all_tests;
#[path = "path_tests.rs"]
mod path_tests;

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> anyhow::Result<Self> {
        let dir = std::env::temp_dir().join(format!(
            "rune-save-interrupt-{}",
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

fn runtime(path: &Path) -> anyhow::Result<Runtime<Studio>> {
    let studio = Studio::new(Score::load(path, true)?);
    let mut rt = Runtime::new(
        studio,
        |_: &Studio, _: &mut Cx<Studio>| el().size(200., 80.),
        (200., 80.),
        Env::new(true, 1.),
    );
    rt.frame(0.);
    Ok(rt)
}

fn rename(s: &mut Studio, name: &str) -> anyhow::Result<()> {
    let id = s.song.doc().tracks()[0].id();
    s.song.ctl.rename_track(id, name)?;
    Ok(())
}

fn answer(rt: &mut Runtime<Studio>, path: &Path) {
    rt.resolve_file_dialog(Some(path.to_owned())).unwrap();
    rt.frame(0.016);
}

#[test]
fn mounted_close_cancel_then_quit_save_conflict_keeps_the_dirty_session() -> anyhow::Result<()> {
    use rune::{Key, KeyEvent, Mods};

    let dir = Scratch::new()?;
    // Backup projects require Save As, so a collision is deterministic even
    // on hosts that lock the original file against external changes.
    let source = Controller::create(&dir.0.join("Rune Backup draft.rizz"))?;
    let occupied = Controller::create(&dir.0.join("Existing.rizz"))?;
    let original = (fs::read(&source)?, fs::read(&occupied)?);
    let mut s = Studio::new(Score::load(&source, true)?);
    s.paths.local = dir.0.join("profile");
    s.layout = Default::default();
    s.ui_zoom = 1.;
    s.switch(crate::Page::Arrange);
    assert!(s.target.is_none());
    rename(&mut s, "Unsaved take")?;
    let draft = s.song.doc().clone();
    let session = s.session_id;
    let depth = s.song.ctl.undo_stack().undo_len();
    let size = (1280., 800.);
    let mut rt = crate::studio_input(crate::AppSpec::without_init("Studio", size, crate::view), s)
        .headless_runtime(size, Env::new(true, 1.));
    let settle = |rt: &mut Runtime<Studio>| {
        rt.frame(0.016);
        rt.frame(0.016);
    };
    let check_session = |s: &Studio| {
        assert_eq!(s.session_id, session);
        assert_eq!(s.song.ctl.source(), source.as_path());
        assert!(Arc::ptr_eq(s.song.doc(), &draft));
        assert_eq!(s.song.ctl.undo_stack().undo_len(), depth);
        assert!(s.dirty() && !s.allow_close && s.target.is_none());
    };
    let check_dialog = |rt: &Runtime<Studio>, question: &str| {
        let elements = rt.elements();
        assert!(
            elements
                .iter()
                .any(|e| !e.exiting && e.text.as_deref() == Some(question))
        );
        assert!(elements.iter().any(|e| {
            !e.exiting
                && e.key.as_deref() == Some("unsaved")
                && e.label
                    .as_deref()
                    .is_some_and(|label| label.contains(question))
        }));
        check_session(&rt.state);
    };
    rt.window_focus(true);
    settle(&mut rt);
    rt.update(|s, tx| {
        assert!(matches!(
            super::close_request(s, tx),
            rune::CloseResponse::Defer
        ))
    });
    settle(&mut rt);
    assert!(matches!(rt.state.prompt, Some(Transition::Close)));
    check_dialog(&rt, "Save changes before closing this window?");
    rt.click("cancel-discard");
    settle(&mut rt);
    assert!(rt.state.prompt.is_none());
    check_session(&rt.state);

    let quit = KeyEvent {
        key: Key::Command('q'),
        mods: Mods::CMD
            | if cfg!(target_os = "macos") {
                Mods::LOGO
            } else {
                Mods::CTRL
            },
    };
    rt.key(quit.clone());
    rt.key_up(quit);
    settle(&mut rt);
    let question = "Save changes before quitting RizzDAW?";
    assert!(matches!(rt.state.prompt, Some(Transition::Quit)));
    check_dialog(&rt, question);
    rt.click("save-and-continue");
    settle(&mut rt);
    answer(&mut rt, &occupied);
    settle(&mut rt);
    assert!(
        rt.state.notice.starts_with("Save failed:"),
        "{}",
        rt.state.notice
    );
    assert!(matches!(rt.state.prompt, Some(Transition::Quit)));
    check_dialog(&rt, question);
    rt.click("cancel-discard");
    settle(&mut rt);
    assert!(rt.state.prompt.is_none());
    check_session(&rt.state);
    assert_eq!((fs::read(&source)?, fs::read(&occupied)?), original);
    Ok(())
}

#[cfg(any(unix, windows))]
#[test]
fn undo_to_previous_disk_version_defers_close_and_quit() -> anyhow::Result<()> {
    let dir = Scratch::new()?;
    let path = Controller::create(&dir.0.join("Rollback.rizz"))?;
    let mut rt = runtime(&path)?;
    rt.state.paths.local = dir.0.join("profile");
    let original = rt.state.song.doc().clone();
    rename(&mut rt.state, "Saved edit")?;
    assert!(rt.state.save_in_place());
    assert!(!rt.state.dirty());
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(rt.state.song.doc(), &original));
    assert!(rt.state.dirty());
    rt.update(|s, tx| {
        assert!(matches!(
            super::close_request(s, tx),
            rune::CloseResponse::Defer
        ));
        assert!(matches!(s.prompt.take(), Some(Transition::Close)));
        assert!(matches!(
            super::quit_request(s, tx),
            rune::QuitResponse::Defer
        ));
        assert!(matches!(s.prompt.take(), Some(Transition::Quit)));
        assert!(!s.allow_close);
    });
    assert!(rt.state.song.ctl.redo()? && !rt.state.dirty());
    Ok(())
}

#[cfg(any(unix, windows))]
#[test]
fn ctrl_s_coalesces_explicit_snapshots_and_blocks_replacement_until_polled() -> anyhow::Result<()> {
    let dir = Scratch::new()?;
    let source = Controller::create(&dir.0.join("Project.rizz"))?;
    let other = dir.0.join("Other.rizz");
    let mut rt = runtime(&source)?;
    rename(&mut rt.state, "First")?;
    rt.update(|s, tx| {
        assert!(crate::studio_key(
            s,
            &rune::KeyEvent::from(rune::Key::Command('s')),
            tx
        ));
    });
    assert!(rt.state.saving.is_some() && rt.state.target.is_none() && rt.state.dirty());
    rt.update(|s, tx| {
        assert!(matches!(
            super::close_request(s, tx),
            rune::CloseResponse::Defer
        ));
        assert!(matches!(
            super::quit_request(s, tx),
            rune::QuitResponse::Defer
        ));
        s.request(Transition::New(other.clone(), None), tx);
        save_dialog(s, tx, false);
    });
    assert!(rt.state.prompt.is_none() && !rt.state.allow_close);
    assert!(rt.resolve_file_dialog(Some(other.clone())).is_err());
    assert!(!other.exists());
    for name in ["Superseded", "Last request"] {
        rename(&mut rt.state, name)?;
        rt.update(Studio::save_current);
    }
    rename(&mut rt.state, "Still editing")?;
    super::settle_save(&mut rt);
    assert!(
        rt.state.target.is_some() && rt.state.dirty(),
        "{}",
        rt.state.notice
    );
    assert_eq!(rt.state.song.doc().tracks()[0].name(), "Still editing");
    assert_eq!(
        Controller::open_preserving(&source, true)?
            .project()
            .tracks()[0]
            .name(),
        "Last request"
    );
    let backups = fs::read_dir(&dir.0)?
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .filter(|e| e.file_name().to_string_lossy().starts_with("Rune Backup "))
        .count();
    assert_eq!(backups, 2);
    assert!(rt.state.song.ctl.undo()? && !rt.state.dirty());
    assert!(rt.state.song.ctl.redo()? && rt.state.dirty());
    rt.update(|s, tx| s.request(Transition::Close, tx));
    assert!(matches!(rt.state.prompt, Some(Transition::Close)));
    Ok(())
}

#[cfg(unix)]
#[test]
fn worker_refuses_replaced_generation_and_drops_queued_request() -> anyhow::Result<()> {
    let dir = Scratch::new()?;
    let source = Controller::create(&dir.0.join("Changed.rizz"))?;
    let mut rt = runtime(&source)?;
    rename(&mut rt.state, "Unsaved")?;
    fs::rename(&source, dir.0.join("Old.rizz"))?;
    Controller::create(&source)?;
    let replacement = fs::read(&source)?;
    rt.update(Studio::save_current);
    rt.update(Studio::save_current);
    assert!(rt.state.saving.is_some());
    super::settle_save(&mut rt);
    assert!(rt.state.notice.contains("Save failed") && rt.state.target.is_none());
    assert!(rt.state.dirty());
    assert_eq!(fs::read(&source)?, replacement);
    rt.update(Studio::save_current);
    let sibling = dir.0.join("Rescue.rizz");
    answer(&mut rt, &sibling);
    assert_eq!(rt.state.song.ctl.source(), sibling);
    assert!(rt.state.target.is_some() && !rt.state.dirty());
    Ok(())
}

#[test]
fn recovery_discovery_keeps_the_foreground_error_and_a_usable_offer() -> anyhow::Result<()> {
    use std::time::{Duration, Instant};
    let dir = Scratch::new()?;
    let source = Controller::create(&dir.0.join("Recent.rizz"))?;
    let mut session = runtime(&source)?;
    let s = &mut session.state;
    rename(s, "Before interruption")?;
    assert!(s.recovery.snapshot(&s.song.ctl)?);
    let limit = Instant::now() + Duration::from_secs(10);
    while s.recovery.next_wake().is_some() {
        anyhow::ensure!(Instant::now() < limit, "checkpoint did not finish");
        s.recovery.tick_result(&s.song.ctl)?;
        std::thread::sleep(Duration::from_millis(5));
    }
    drop(session);

    let mut reopened = runtime(&source)?;
    reopened.state.notice = "Save failed · use Save as".into();
    reopened.poll = Some(crate::poll);
    reopened.update(|_, tx| tx.request_poll());
    let limit = Instant::now() + Duration::from_secs(10);
    loop {
        reopened.frame(0.16);
        assert_eq!(reopened.state.notice, "Save failed · use Save as");
        if let Some(path) = reopened.state.recovery.candidate() {
            let ctl = Controller::open_preserving(path, true)?;
            assert_eq!(ctl.project().tracks()[0].name(), "Before interruption");
            break;
        }
        anyhow::ensure!(Instant::now() < limit, "missing recovery offer");
        std::thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}

#[test]
fn recovery_offer_survives_failed_save_as_but_cannot_follow_the_new_source() -> anyhow::Result<()> {
    use std::time::{Duration, Instant};

    fn settle(s: &mut Studio) -> anyhow::Result<()> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(message) = s.recovery.tick(&s.song.ctl) {
                anyhow::ensure!(s.recovery.candidate().is_some(), "{message}");
            }
            if s.recovery.next_wake().is_none() {
                return Ok(());
            }
            anyhow::ensure!(Instant::now() < deadline, "recovery worker did not retire");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    let dir = Scratch::new()?;
    let source = Controller::create(&dir.0.join("Original.rizz"))?;
    let original = fs::read(&source)?;
    {
        let mut interrupted = runtime(&source)?;
        let s = &mut interrupted.state;
        rename(s, "Interrupted take")?;
        assert!(s.recovery.snapshot(&s.song.ctl)?);
        settle(s)?;
        assert!(s.dirty());
    }
    let mut rt = runtime(&source)?;
    settle(&mut rt.state)?;
    let offer = rt
        .state
        .recovery
        .candidate()
        .expect("checkpoint")
        .to_owned();
    let checkpoint = fs::read(&offer)?;
    rename(&mut rt.state, "Alternate take")?;
    rt.update(|s, tx| save_dialog(s, tx, false));
    rt.frame(0.016);
    answer(&mut rt, &offer); // A checkpoint cannot be overwritten.
    assert!(rt.state.dirty());
    assert_eq!(rt.state.recovery.candidate(), Some(offer.as_path()));
    assert_eq!(rt.state.song.ctl.source(), source);

    let alternate = source.with_file_name("Alternate.rizz");
    rt.update(|s, tx| save_dialog(s, tx, false));
    rt.frame(0.016);
    answer(&mut rt, &alternate);
    // This harness has no poll hook. File > Recover must be safe already.
    assert_eq!(rt.state.song.ctl.source(), alternate);
    assert!(!rt.state.dirty());
    assert!(rt.state.recovery.candidate().is_none());
    settle(&mut rt.state)?;
    assert!(rt.state.recovery.candidate().is_none());
    assert_eq!(fs::read(&source)?, original);
    assert_eq!(fs::read(&offer)?, checkpoint);
    let recovered = Controller::open_preserving(&offer, true)?;
    assert_eq!(recovered.project().tracks()[0].name(), "Interrupted take");
    let saved = Controller::open_preserving(&alternate, true)?;
    assert_eq!(saved.project().tracks()[0].name(), "Alternate take");

    // Undo restores the original document Arc, but this unsaved edit now
    // belongs to Alternate. Both projects share an ID, not a checkpoint.
    let s = &mut rt.state;
    assert!(s.song.ctl.undo()? && s.dirty());
    assert!(s.recovery.snapshot(&s.song.ctl)?);
    settle(s)?;
    let offers =
        rizzdaw_rune::controller::recovery::recent_offers(&[source.clone(), alternate.clone()]);
    assert_eq!(offers.len(), 2);
    assert!(
        offers
            .iter()
            .any(|o| o.source == source && o.checkpoint == offer)
    );
    let fresh = offers.iter().find(|o| o.source == alternate).unwrap();
    assert_ne!(fresh.checkpoint, offer);
    let undone = Controller::open_preserving(&fresh.checkpoint, true)?;
    assert_eq!(undone.project(), s.song.doc());
    assert!(s.dirty());
    Ok(())
}

#[test]
fn delayed_save_before_open_rejects_edit_and_undo_then_retries_without_replacing_files()
-> anyhow::Result<()> {
    let dir = Scratch::new()?;
    // A recovered backup has no permission to save in place.
    let source = Controller::create(&dir.0.join("Rune Backup original.rizz"))?;
    let other = Controller::create(&dir.0.join("Other.rizz"))?;
    let original = fs::read(&source)?;
    let existing = fs::read(&other)?;
    let mine = dir.0.join("Mine.rizz");
    let mut rt = runtime(&source)?;
    assert!(rt.state.target.is_none());
    let session = rt.state.session_id;
    rename(&mut rt.state, "First")?;
    rt.update(|s, tx| s.request(Transition::Open(other.clone()), tx));
    for undo in [false, true] {
        let at_request = rt.state.song.doc().clone();
        rt.update(save_and_continue);
        rt.frame(0.016);
        rename(&mut rt.state, if undo { "Transient" } else { "Latest" })?;
        if undo {
            assert!(rt.state.song.ctl.undo()?);
        }
        let live = rt.state.song.doc().clone();
        assert_eq!(Arc::ptr_eq(&at_request, &live), undo);
        answer(&mut rt, &mine);
        assert_eq!(rt.state.session_id, session);
        assert!(Arc::ptr_eq(&live, rt.state.song.doc()));
        assert!(rt.state.dirty() && rt.state.target.is_none());
        assert!(matches!(&rt.state.prompt, Some(Transition::Open(p)) if p == &other));
        assert!(rt.state.notice.contains("retry Save"));
        assert!(!mine.exists());
    }
    // A fresh answer still cannot overwrite the project about to be opened.
    rt.update(save_and_continue);
    rt.frame(0.016);
    answer(&mut rt, &other);
    assert_eq!(fs::read(&other)?, existing);
    assert!(rt.state.dirty() && rt.state.prompt.is_some());
    assert_eq!(rt.state.song.ctl.source(), source);
    rt.update(save_and_continue);
    rt.frame(0.016);
    answer(&mut rt, &mine);
    assert_ne!(rt.state.session_id, session);
    assert_eq!(rt.state.song.ctl.source(), other);
    assert!(rt.state.prompt.is_none());
    assert_eq!(fs::read(&source)?, original);
    assert_eq!(fs::read(&other)?, existing);
    let reopened = Controller::open_preserving(&mine, true)?;
    assert_eq!(reopened.project().tracks()[0].name(), "Latest");
    Ok(())
}

#[test]
fn stale_save_as_cannot_undo_a_new_destination_at_the_same_revision() -> anyhow::Result<()> {
    let dir = Scratch::new()?;
    let source = Controller::create(&dir.0.join("Source.rizz"))?;
    let mut rt = runtime(&source)?;
    rename(&mut rt.state, "New take")?;
    let revision = rt.state.song.ctl.document_revision();
    rt.update(|s, tx| save_dialog(s, tx, false));
    rt.frame(0.016);
    let chosen = source.with_file_name("Chosen.rizz");
    rt.state.target = rt.state.song.ctl.save_as_verified(&chosen)?;
    assert_eq!(rt.state.song.ctl.document_revision(), revision);
    let late = dir.0.join("Late.rizz");
    answer(&mut rt, &late);
    assert!(!late.exists());
    assert_eq!(rt.state.song.ctl.source(), chosen);
    assert!(!rt.state.dirty());
    assert_eq!(
        Controller::open_preserving(&chosen, true)?
            .project()
            .tracks()[0]
            .name(),
        "New take"
    );
    Ok(())
}

#[test]
fn reopen_same_project_does_not_inherit_a_save_as_reply() -> anyhow::Result<()> {
    let dir = Scratch::new()?;
    let source = Controller::create(&dir.0.join("Original.rizz"))?;
    let mut rt = runtime(&source)?;
    let old_session = rt.state.session_id;
    let revision = rt.state.song.ctl.document_revision();
    rt.update(|s, tx| save_dialog(s, tx, false));
    rt.frame(0.016);
    rt.update(|s, tx| s.request(Transition::Open(source.clone()), tx));
    assert_ne!(rt.state.session_id, old_session);
    assert_eq!(rt.state.song.ctl.document_revision(), revision);
    assert_eq!(rt.state.song.ctl.source(), source);
    let late = dir.0.join("Wrong session.rizz");
    rt.state.notice = "Reopened".into();
    answer(&mut rt, &late);
    assert_eq!(rt.state.notice, "Reopened");
    assert_eq!(rt.state.song.ctl.source(), source);
    assert!(!late.exists());
    Ok(())
}

#[cfg(any(unix, windows))]
#[test]
fn cancelled_prompt_cannot_authorize_a_late_in_place_save() -> anyhow::Result<()> {
    let dir = Scratch::new()?;
    let source = Controller::create(&dir.0.join("Cancel.rizz"))?;
    let original = fs::read(&source)?;
    let mut rt = runtime(&source)?;
    assert!(rt.state.target.is_some());
    rename(&mut rt.state, "Keep editing")?;
    rt.update(|s, tx| s.request(Transition::Quit, tx));
    assert!(matches!(rt.state.prompt.take(), Some(Transition::Quit)));
    rt.update(save_and_continue);
    assert!(rt.state.dirty());
    assert!(!rt.state.allow_close);
    assert_eq!(fs::read(&source)?, original);
    Ok(())
}

// Windows pins the name against external replacement. Unix instead checks
// the pinned generation at save time, even on a clean undo stack.
#[cfg(unix)]
#[test]
fn failed_in_place_save_cannot_consume_close_even_after_undo_to_clean() -> anyhow::Result<()> {
    let dir = Scratch::new()?;
    let source = Controller::create(&dir.0.join("Project.rizz"))?;
    let mut rt = runtime(&source)?;
    assert!(rt.state.target.is_some());
    rename(&mut rt.state, "Unsaved take")?;
    rt.update(|s, tx| s.request(Transition::Close, tx));
    assert!(matches!(rt.state.prompt, Some(Transition::Close)));
    assert!(rt.state.song.ctl.undo()?);
    assert!(!rt.state.dirty());
    let moved = dir.0.join("Moved.rizz");
    fs::rename(&source, &moved)?;
    Controller::create(&source)?;
    let replacement = fs::read(&source)?;
    rt.update(save_and_continue);
    assert!(rt.state.notice.contains("Save failed"));
    assert!(matches!(rt.state.prompt, Some(Transition::Close)));
    assert!(!rt.state.allow_close);
    // Cancel, recover the edit and explicitly save it to a fresh sibling.
    rt.state.prompt = None;
    assert!(rt.state.song.ctl.redo()?);
    let recovered = dir.0.join("Recovered.rizz");
    rt.update(|s, tx| save_dialog(s, tx, false));
    rt.frame(0.016);
    answer(&mut rt, &recovered);
    assert!(!rt.state.dirty() && rt.state.target.is_some());
    assert_eq!(fs::read(&source)?, replacement);
    assert_eq!(
        Controller::open_preserving(&recovered, true)?
            .project()
            .tracks()[0]
            .name(),
        "Unsaved take"
    );
    Ok(())
}
