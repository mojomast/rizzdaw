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

#[cfg(unix)]
#[test]
fn failed_in_place_save_blocks_open_replacement_and_retry_continues_exactly_once()
-> anyhow::Result<()> {
    use crate::session::{Palette, project_overlay};
    use rune::{Key, KeyEvent, Mods};

    let dir = Scratch::new()?;
    let source = Controller::create(&dir.0.join("Original.rizz"))?;
    let other = Controller::create(&dir.0.join("Other.rizz"))?;
    let other_bytes = fs::read(&other)?;

    let mut studio = Studio::new(Score::load(&source, true)?);
    studio.paths.local = dir.0.join("profile");
    assert!(studio.target.is_some());
    studio.song.ctl.add_track("Second")?;
    let second_id = studio.song.doc().tracks()[1].id();
    studio.song.ctl.rename_track(second_id, "Unsaved edit")?;
    studio.song.ctl.rename_track(second_id, "Transient")?;
    assert!(studio.song.ctl.undo()?);
    studio.track = 1;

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

    let session_before = rt.state.session_id;
    let doc_before = rt.state.song.doc().clone();
    let history_before = (
        rt.state.song.ctl.undo_stack().undo_len(),
        rt.state.song.ctl.undo_stack().redo_len(),
    );
    assert!(history_before.0 > 0 && history_before.1 == 1);
    let selection_before = (rt.state.track, rt.state.clip);

    rt.update(|s, tx| s.request(Transition::Open(other.clone()), tx));
    rt.frame(0.016);
    assert!(matches!(&rt.state.prompt, Some(Transition::Open(p)) if p == &other));

    // Externally replace the pinned file so the in-place save fails.
    fs::rename(&source, dir.0.join("Moved.rizz"))?;
    Controller::create(&source)?;
    let external_bytes = fs::read(&source)?;

    rt.click("save-and-continue");
    rt.frame(0.016);
    assert!(
        rt.state.notice.contains("Save failed"),
        "{}",
        rt.state.notice
    );
    assert_eq!(rt.state.session_id, session_before);
    assert_eq!(rt.state.song.ctl.source(), source.as_path());
    assert!(Arc::ptr_eq(rt.state.song.doc(), &doc_before));
    assert_eq!((rt.state.track, rt.state.clip), selection_before);
    assert!(rt.state.dirty());
    assert_eq!(
        (
            rt.state.song.ctl.undo_stack().undo_len(),
            rt.state.song.ctl.undo_stack().redo_len(),
        ),
        history_before
    );
    assert!(matches!(&rt.state.prompt, Some(Transition::Open(p)) if p == &other));
    assert_eq!(fs::read(&source)?, external_bytes);
    assert_eq!(fs::read(&other)?, other_bytes);

    // Retry via Save As path to a fresh sibling; replacement continues once.
    let rescue = dir.0.join("Rescue.rizz");
    rt.click("save-path-continue");
    rt.frame(0.016);
    rt.frame(0.016);
    rt.key(KeyEvent {
        key: Key::Command('a'),
        mods: Mods {
            cmd: true,
            ..Default::default()
        },
    });
    rt.key(KeyEvent::from(Key::Text(rescue.to_str().unwrap().into())));
    rt.frame(0.016);
    rt.key(KeyEvent::from(Key::Enter));
    rt.frame(0.016);
    rt.frame(0.016);

    let session_after = rt.state.session_id;
    assert_ne!(session_after, session_before);
    assert_eq!(rt.state.song.ctl.source(), other.as_path());
    assert!(rt.state.prompt.is_none() && !rt.state.dirty());
    assert_eq!(fs::read(&source)?, external_bytes);
    assert_eq!(fs::read(&other)?, other_bytes);
    let rescued_bytes = fs::read(&rescue)?;
    assert_eq!(
        Controller::open_preserving(&rescue, true)?
            .project()
            .tracks()[1]
            .name(),
        "Unsaved edit"
    );

    // A duplicate continuation call must not re-run the replacement.
    rt.update(save_and_continue);
    rt.frame(0.016);
    assert_eq!(rt.state.session_id, session_after);
    assert_eq!(rt.state.song.ctl.source(), other.as_path());
    assert!(rt.state.prompt.is_none() && !rt.state.dirty());
    assert_eq!(fs::read(&rescue)?, rescued_bytes);
    assert_eq!(fs::read(&other)?, other_bytes);
    Ok(())
}

#[test]
fn failed_save_as_blocks_new_replacement_and_retry_continues_exactly_once() -> anyhow::Result<()> {
    let dir = Scratch::new()?;
    let source = Controller::create(&dir.0.join("Rune Backup draft.rizz"))?;
    let occupied = Controller::create(&dir.0.join("Existing.rizz"))?;
    let next = dir.0.join("Fresh.rizz");
    let rescue = dir.0.join("Rescued.rizz");
    let (source_bytes, occupied_bytes) = (fs::read(&source)?, fs::read(&occupied)?);

    let mut rt = runtime(&source)?;
    rt.state.paths.local = dir.0.join("profile");
    assert!(rt.state.target.is_none());
    rt.state.song.ctl.add_track("Second")?;
    let second_id = rt.state.song.doc().tracks()[1].id();
    rt.state.song.ctl.rename_track(second_id, "Unsaved new")?;
    rt.state.song.ctl.rename_track(second_id, "Transient")?;
    assert!(rt.state.song.ctl.undo()?);
    rt.state.track = 1;

    let session_before = rt.state.session_id;
    let doc_before = rt.state.song.doc().clone();
    let history_before = (
        rt.state.song.ctl.undo_stack().undo_len(),
        rt.state.song.ctl.undo_stack().redo_len(),
    );
    assert!(history_before.0 > 0 && history_before.1 == 1);
    let selection_before = (rt.state.track, rt.state.clip);

    rt.update(|s, tx| s.request(Transition::New(next.clone(), None), tx));
    assert!(matches!(&rt.state.prompt, Some(Transition::New(p, None)) if p == &next));

    // Colliding Save As destination fails and blocks creating/switching to `next`.
    rt.update(save_and_continue);
    rt.frame(0.016);
    answer(&mut rt, &occupied);
    assert!(
        rt.state.notice.starts_with("Save failed:"),
        "{}",
        rt.state.notice
    );
    assert_eq!(rt.state.session_id, session_before);
    assert_eq!(rt.state.song.ctl.source(), source.as_path());
    assert!(Arc::ptr_eq(rt.state.song.doc(), &doc_before));
    assert_eq!((rt.state.track, rt.state.clip), selection_before);
    assert!(rt.state.dirty() && rt.state.target.is_none());
    assert_eq!(
        (
            rt.state.song.ctl.undo_stack().undo_len(),
            rt.state.song.ctl.undo_stack().redo_len(),
        ),
        history_before
    );
    assert!(matches!(&rt.state.prompt, Some(Transition::New(p, None)) if p == &next));
    assert!(!next.exists());
    assert_eq!(fs::read(&source)?, source_bytes);
    assert_eq!(fs::read(&occupied)?, occupied_bytes);

    // Retry with a fresh sibling saves and continues Transition::New once.
    rt.update(save_and_continue);
    rt.frame(0.016);
    answer(&mut rt, &rescue);
    let session_after = rt.state.session_id;
    assert_ne!(session_after, session_before);
    assert_eq!(rt.state.song.ctl.source(), next.as_path());
    assert!(next.is_file());
    assert!(rt.state.prompt.is_none() && !rt.state.dirty());
    assert_eq!(fs::read(&source)?, source_bytes);
    assert_eq!(fs::read(&occupied)?, occupied_bytes);
    assert_eq!(
        Controller::open_preserving(&rescue, true)?
            .project()
            .tracks()[1]
            .name(),
        "Unsaved new"
    );

    // A duplicate continuation call is a no-op (no second New / no collision).
    let next_bytes = fs::read(&next)?;
    let notice_after = rt.state.notice.clone();
    rt.update(save_and_continue);
    rt.frame(0.016);
    assert_eq!(rt.state.session_id, session_after);
    assert_eq!(rt.state.song.ctl.source(), next.as_path());
    assert!(rt.state.prompt.is_none() && !rt.state.dirty());
    assert_eq!(rt.state.notice, notice_after);
    assert_eq!(fs::read(&next)?, next_bytes);
    Ok(())
}

#[cfg(any(unix, windows))]
#[test]
fn unreadable_replacement_after_successful_save_retains_original_clean_state() -> anyhow::Result<()>
{
    let dir = Scratch::new()?;
    let source = Controller::create(&dir.0.join("Original.rizz"))?;
    let initial_bytes = fs::read(&source)?;
    let corrupt = dir.0.join("Unreadable.rizz");
    let corrupt_bytes = b"not a valid rizz project";
    fs::write(&corrupt, corrupt_bytes)?;

    let mut s = Studio::new(Score::load(&source, true)?);
    s.paths.local = dir.0.join("profile");
    s.layout = Default::default();
    s.ui_zoom = 1.;
    s.switch(crate::Page::Arrange);
    assert!(s.target.is_some());

    let track0 = s.song.doc().tracks()[0].id();
    s.song.ctl.append_midi(track0)?;
    let kept_clip = s.song.ctl.append_midi(track0)?;
    s.song.ctl.rename_track(track0, "Saved edit")?;
    s.song.ctl.rename_track(track0, "Redo branch")?;
    assert!(s.song.ctl.undo()?);
    s.song.reindex();
    s.select_clip(0, 1);
    s.edit.group.insert(kept_clip);

    let size = (1280., 800.);
    let mut rt = crate::studio_input(crate::AppSpec::without_init("Studio", size, crate::view), s)
        .headless_runtime(size, Env::new(true, 1.));
    let settle = |rt: &mut Runtime<Studio>| {
        rt.frame(0.016);
        rt.frame(0.016);
    };
    let history = |s: &Studio| {
        let ctl = &s.song.ctl;
        let stack = ctl.undo_stack();
        (ctl.document_revision(), stack.undo_len(), stack.redo_len())
    };
    settle(&mut rt);

    let session = rt.state.session_id;
    let saved_doc = rt.state.song.doc().clone();
    let selection = (rt.state.track, rt.state.clip, rt.state.edit.group.clone());
    let expected_history = history(&rt.state);
    assert!(expected_history.1 >= 3 && expected_history.2 == 1 && rt.state.dirty());

    let assert_clean_retained = |s: &Studio, expected_source: &Path| {
        assert_eq!(s.session_id, session);
        assert!(s.prompt.is_none());
        assert!(s.notice.starts_with("Open:"), "{}", s.notice);
        assert!(s.page != crate::Page::Relink);
        assert_eq!(s.song.ctl.source(), expected_source);
        assert!(Arc::ptr_eq(s.song.doc(), &saved_doc));
        assert_eq!(
            (s.track, s.clip, s.edit.group.clone()),
            selection,
            "selection must survive failed replacement"
        );
        assert!(!s.dirty() && s.target.is_some());
        assert_eq!(history(s), expected_history);
        assert!(!s.layout.recents.entries.iter().any(|e| e.path == corrupt));
    };

    // Phase A: Dirty prompt -> Save in place succeeds -> unreadable Open fails.
    rt.update(|s, tx| s.request(Transition::Open(corrupt.clone()), tx));
    settle(&mut rt);
    assert!(matches!(&rt.state.prompt, Some(Transition::Open(p)) if p == &corrupt));
    assert!(rt.state.dirty());
    rt.click("save-and-continue");
    settle(&mut rt);
    assert_clean_retained(&rt.state, source.as_path());

    let saved_bytes = fs::read(&source)?;
    assert_ne!(saved_bytes, initial_bytes);
    assert_eq!(
        Controller::open_preserving(&source, true)?.project(),
        &saved_doc
    );
    assert_eq!(fs::read(&corrupt)?.as_slice(), corrupt_bytes);
    let backups = fs::read_dir(&dir.0)?
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .filter(|e| e.file_name().to_string_lossy().starts_with("Rune Backup "))
        .count();
    assert!(backups >= 1, "in-place save must leave a backup sibling");

    // Phase B: Already clean after save -> File > Open unreadable replacement fails.
    rt.update(super::open);
    rt.frame(0.016);
    answer(&mut rt, &corrupt);
    settle(&mut rt);
    assert_clean_retained(&rt.state, source.as_path());
    assert_eq!(fs::read(&source)?, saved_bytes);
    assert_eq!(fs::read(&corrupt)?.as_slice(), corrupt_bytes);

    // Undo/redo clean-mark remains intact after failed replacements.
    assert!(rt.state.song.ctl.undo()? && rt.state.dirty());
    assert!(rt.state.song.ctl.redo()? && !rt.state.dirty());
    assert!(Arc::ptr_eq(rt.state.song.doc(), &saved_doc));

    // Phase C: Save As continuation (target.is_none()) succeeds -> unreadable Open fails.
    let backup = Controller::create(&dir.0.join("Rune Backup Draft.rizz"))?;
    let backup_bytes = fs::read(&backup)?;
    let mut s2 = Studio::new(Score::load(&backup, true)?);
    s2.paths.local = dir.0.join("profile2");
    s2.layout = Default::default();
    s2.ui_zoom = 1.;
    s2.switch(crate::Page::Arrange);
    assert!(s2.target.is_none());
    let track2 = s2.song.doc().tracks()[0].id();
    let clip2 = s2.song.ctl.append_midi(track2)?;
    s2.song.ctl.rename_track(track2, "Sibling edit")?;
    s2.song.ctl.rename_track(track2, "Sibling redo")?;
    assert!(s2.song.ctl.undo()?);
    s2.song.reindex();
    s2.select_clip(0, 0);
    s2.edit.group.insert(clip2);

    let mut rt2 = crate::studio_input(
        crate::AppSpec::without_init("Studio", size, crate::view),
        s2,
    )
    .headless_runtime(size, Env::new(true, 1.));
    settle(&mut rt2);
    let session2 = rt2.state.session_id;
    let doc2 = rt2.state.song.doc().clone();
    let selection2 = (
        rt2.state.track,
        rt2.state.clip,
        rt2.state.edit.group.clone(),
    );
    let history2 = history(&rt2.state);
    assert!(history2.1 >= 2 && history2.2 == 1 && rt2.state.dirty());

    let sibling = dir.0.join("Saved Sibling.rizz");
    rt2.update(|s, tx| s.request(Transition::Open(corrupt.clone()), tx));
    settle(&mut rt2);
    assert!(matches!(&rt2.state.prompt, Some(Transition::Open(p)) if p == &corrupt));
    rt2.click("save-and-continue");
    settle(&mut rt2);
    answer(&mut rt2, &sibling);
    settle(&mut rt2);

    assert_eq!(rt2.state.session_id, session2);
    assert!(rt2.state.prompt.is_none());
    assert!(
        rt2.state.notice.starts_with("Open:"),
        "{}",
        rt2.state.notice
    );
    assert!(rt2.state.page != crate::Page::Relink);
    assert_eq!(rt2.state.song.ctl.source(), sibling.as_path());
    assert!(Arc::ptr_eq(rt2.state.song.doc(), &doc2));
    assert_eq!(
        (
            rt2.state.track,
            rt2.state.clip,
            rt2.state.edit.group.clone()
        ),
        selection2
    );
    assert!(!rt2.state.dirty() && rt2.state.target.is_some());
    assert_eq!(history(&rt2.state), history2);
    assert_eq!(fs::read(&backup)?, backup_bytes);
    assert_eq!(
        Controller::open_preserving(&sibling, true)?.project(),
        &doc2
    );
    assert_eq!(fs::read(&corrupt)?.as_slice(), corrupt_bytes);
    Ok(())
}

#[test]
fn unapplied_forge_draft_blocks_replacement_after_preview_discard() -> anyhow::Result<()> {
    let dir = Scratch::new()?;
    let source = Controller::create(&dir.0.join("Song.rizz"))?;
    let other = Controller::create(&dir.0.join("Other.rizz"))?;
    let next = dir.0.join("Next.rizz");
    let mut s = Studio::new(Score::load(&source, true)?);
    s.paths.local = dir.0.join("profile");
    s.layout = Default::default();
    s.ui_zoom = 1.;
    let instrument = s.song.ctl.add_forge_track("Gold Finch")?;
    s.song.reindex();
    assert!(s.save_in_place());
    let source_bytes = fs::read(&source)?;
    let other_bytes = fs::read(&other)?;

    let lane = s.song.doc().tracks().len() - 1;
    s.select_track(lane);
    s.switch(crate::Page::Devices);

    let size = (1280., 800.);
    let mut rt = crate::studio_input(crate::AppSpec::without_init("Studio", size, crate::view), s)
        .headless_runtime(size, Env::new(true, 1.));
    rt.frame(0.);

    // Open the Forge Play surface and create an unapplied draft on a clean saved document.
    rt.click("forge-play");
    rt.frame(0.016);
    crate::forge::stop_audition(&mut rt.state);
    assert!(crate::forge::select_for_editor(
        &mut rt.state,
        instrument,
        "Ballast"
    ));
    assert!(!rt.state.dirty() && crate::forge::pending(&rt.state));
    rt.frame(0.016);

    // Open the Forge preset browser, preview a different preset, then discard
    // the preview with Escape. The pre-browse unapplied draft must remain pending.
    rt.click("forge-play-browse");
    rt.frame(0.016);
    assert!(rt.find("forge-picker-search").is_some());
    rt.key(rune::Key::Down.into());
    rt.frame(0.016);
    rt.key(rune::Key::Escape.into());
    rt.frame(0.016);
    assert!(rt.find("forge-picker").is_none());
    assert!(crate::forge::pending(&rt.state));

    let session = rt.state.session_id;
    let doc = rt.state.song.doc().clone();
    let selection = (rt.state.track, rt.state.clip, rt.state.anchor);
    let history = (
        rt.state.song.ctl.document_revision(),
        rt.state.song.ctl.undo_stack().undo_len(),
        rt.state.song.ctl.undo_stack().redo_len(),
    );

    // Replacement requests (Open, New, and an approved proceed) must all defer.
    rt.update(|s, tx| {
        s.request(Transition::Open(other.clone()), tx);
        assert!(s.prompt.is_none());
        assert!(s.notice.contains("Forge"));
        s.request(Transition::New(next.clone(), None), tx);
        assert!(!next.exists() && s.prompt.is_none());
        s.proceed(Transition::Open(other.clone()), tx);
    });
    assert_eq!(rt.state.session_id, session);
    assert_eq!(rt.state.song.ctl.source(), source.as_path());
    assert!(Arc::ptr_eq(rt.state.song.doc(), &doc));
    assert_eq!((rt.state.track, rt.state.clip, rt.state.anchor), selection);
    assert_eq!(
        (
            rt.state.song.ctl.document_revision(),
            rt.state.song.ctl.undo_stack().undo_len(),
            rt.state.song.ctl.undo_stack().redo_len(),
        ),
        history
    );
    assert!(!rt.state.dirty() && !rt.state.allow_close);
    assert!(crate::forge::pending(&rt.state));
    assert_eq!(fs::read(&source)?, source_bytes);
    assert_eq!(fs::read(&other)?, other_bytes);
    assert!(!next.exists());

    // Cancelling the unapplied Forge draft unblocks project replacement.
    rt.frame(0.016);
    rt.click("forge-cancel");
    rt.frame(0.016);
    assert!(!crate::forge::pending(&rt.state));
    rt.update(|s, tx| s.request(Transition::Open(other.clone()), tx));
    assert_ne!(rt.state.session_id, session);
    assert_eq!(rt.state.song.ctl.source(), other.as_path());
    assert_eq!(fs::read(&source)?, source_bytes);
    assert_eq!(fs::read(&other)?, other_bytes);
    Ok(())
}

#[test]
fn late_forge_draft_blocks_save_and_preserves_dirty_prompt_on_discard() -> anyhow::Result<()> {
    let dir = Scratch::new()?;
    let source = Controller::create(&dir.0.join("Song.rizz"))?;
    let other = Controller::create(&dir.0.join("Other.rizz"))?;
    let mut s = Studio::new(Score::load(&source, true)?);
    s.paths.local = dir.0.join("profile");
    s.layout = Default::default();
    s.ui_zoom = 1.;
    let instrument = s.song.ctl.add_forge_track("Gold Finch")?;
    s.song.reindex();
    assert!(s.save_in_place());
    let source_bytes = fs::read(&source)?;
    let other_bytes = fs::read(&other)?;

    rename(&mut s, "Unsaved take")?;
    rename(&mut s, "Later")?;
    assert!(s.song.ctl.undo()?);
    let lane = s.song.doc().tracks().len() - 1;
    s.select_track(lane);
    s.switch(crate::Page::Arrange);

    let size = (1280., 800.);
    let mut rt = crate::studio_input(crate::AppSpec::without_init("Studio", size, crate::view), s)
        .headless_runtime(size, Env::new(true, 1.));
    rt.frame(0.);

    let session = rt.state.session_id;
    let doc = rt.state.song.doc().clone();
    let selection = (rt.state.track, rt.state.clip, rt.state.anchor);
    let history = (
        rt.state.song.ctl.document_revision(),
        rt.state.song.ctl.undo_stack().undo_len(),
        rt.state.song.ctl.undo_stack().redo_len(),
    );
    assert!(rt.state.dirty() && history.1 > 0 && history.2 > 0);

    // Stage an open replacement dirty prompt, then a late unapplied Forge draft.
    rt.update(|s, tx| s.request(Transition::Open(other.clone()), tx));
    rt.frame(0.016);
    assert!(matches!(&rt.state.prompt, Some(Transition::Open(p)) if p == &other));
    assert!(rt.find("unsaved").is_some());

    crate::forge::open_first_editor(&mut rt.state);
    crate::forge::stop_audition(&mut rt.state);
    assert!(crate::forge::select_for_editor(
        &mut rt.state,
        instrument,
        "Ballast"
    ));
    assert!(crate::forge::pending(&rt.state));
    rt.frame(0.016);

    // Clicking Don't save ("discard") must refuse replacement AND keep the dirty prompt.
    rt.click("discard");
    rt.frame(0.016);
    assert_eq!(rt.state.session_id, session);
    assert_eq!(rt.state.song.ctl.source(), source.as_path());
    assert!(Arc::ptr_eq(rt.state.song.doc(), &doc));
    assert_eq!((rt.state.track, rt.state.clip, rt.state.anchor), selection);
    assert_eq!(
        (
            rt.state.song.ctl.document_revision(),
            rt.state.song.ctl.undo_stack().undo_len(),
            rt.state.song.ctl.undo_stack().redo_len(),
        ),
        history
    );
    assert!(rt.state.dirty() && crate::forge::pending(&rt.state));
    assert!(
        matches!(&rt.state.prompt, Some(Transition::Open(p)) if p == &other),
        "discard dropped the pending dirty prompt while a Forge draft was pending"
    );

    // Clicking Save ("save-and-continue") must not write to disk while the Forge draft is pending.
    rt.click("save-and-continue");
    rt.frame(0.016);
    assert_eq!(
        fs::read(&source)?,
        source_bytes,
        "save-and-continue wrote to disk while a Forge draft was pending"
    );
    assert_eq!(fs::read(&other)?, other_bytes);
    assert!(rt.state.dirty());
    assert!(matches!(&rt.state.prompt, Some(Transition::Open(p)) if p == &other));
    Ok(())
}

#[test]
fn late_forge_draft_during_save_as_chooser_blocks_write_and_preserves_decision()
-> anyhow::Result<()> {
    let dir = Scratch::new()?;
    let source = Controller::create(&dir.0.join("Song.rizz"))?;
    let other = Controller::create(&dir.0.join("Other.rizz"))?;
    let delayed = dir.0.join("Delayed.rizz");
    let mut s = Studio::new(Score::load(&source, true)?);
    s.paths.local = dir.0.join("profile");
    s.layout = Default::default();
    s.ui_zoom = 1.;
    let instrument = s.song.ctl.add_forge_track("Gold Finch")?;
    s.song.reindex();
    assert!(s.save_in_place());
    let source_bytes = fs::read(&source)?;
    let other_bytes = fs::read(&other)?;

    rename(&mut s, "Unsaved take")?;
    rename(&mut s, "Later")?;
    assert!(s.song.ctl.undo()?);
    let lane = s.song.doc().tracks().len() - 1;
    s.select_track(lane);
    s.switch(crate::Page::Arrange);

    let size = (1280., 800.);
    let mut rt = crate::studio_input(crate::AppSpec::without_init("Studio", size, crate::view), s)
        .headless_runtime(size, Env::new(true, 1.));
    rt.frame(0.);

    let session = rt.state.session_id;
    let doc = rt.state.song.doc().clone();
    let selection = (rt.state.track, rt.state.clip, rt.state.anchor);
    let history = (
        rt.state.song.ctl.document_revision(),
        rt.state.song.ctl.undo_stack().undo_len(),
        rt.state.song.ctl.undo_stack().redo_len(),
    );
    assert!(rt.state.dirty() && history.1 > 0 && history.2 > 0);

    rt.update(|s, tx| s.request(Transition::Open(other.clone()), tx));
    rt.frame(0.016);
    assert!(matches!(&rt.state.prompt, Some(Transition::Open(p)) if p == &other));
    rt.click("save-path-continue");
    rt.frame(0.016);
    rt.click("project-path-select-name");
    rt.frame(0.016);
    rt.paste("Delayed.rizz");
    rt.frame(0.016);
    assert!(rt.state.project_path.active());

    crate::forge::open_first_editor(&mut rt.state);
    crate::forge::stop_audition(&mut rt.state);
    assert!(crate::forge::select_for_editor(
        &mut rt.state,
        instrument,
        "Ballast"
    ));
    assert!(crate::forge::pending(&rt.state));
    assert_eq!(rt.state.song.ctl.document_revision(), history.0);
    rt.frame(0.016);

    rt.click("project-path-confirm");
    rt.frame(0.016);
    assert!(!delayed.exists());
    assert_eq!(fs::read(&source)?, source_bytes);
    assert_eq!(fs::read(&other)?, other_bytes);
    assert_eq!(rt.state.session_id, session);
    assert_eq!(rt.state.song.ctl.source(), source.as_path());
    assert!(Arc::ptr_eq(rt.state.song.doc(), &doc));
    assert_eq!((rt.state.track, rt.state.clip, rt.state.anchor), selection);
    assert_eq!(
        (
            rt.state.song.ctl.document_revision(),
            rt.state.song.ctl.undo_stack().undo_len(),
            rt.state.song.ctl.undo_stack().redo_len(),
        ),
        history
    );
    assert!(rt.state.project_path.active());
    assert!(rt.state.dirty() && crate::forge::pending(&rt.state));
    assert!(matches!(&rt.state.prompt, Some(Transition::Open(p)) if p == &other));

    rt.click("project-path-cancel");
    rt.frame(0.016);
    assert!(!rt.state.project_path.active());
    assert!(matches!(&rt.state.prompt, Some(Transition::Open(p)) if p == &other));
    assert!(crate::forge::pending(&rt.state));
    assert!(!delayed.exists());
    assert_eq!(fs::read(&source)?, source_bytes);
    assert_eq!(fs::read(&other)?, other_bytes);

    Ok(())
}

#[test]
fn late_forge_draft_during_native_save_as_dialog_blocks_write_and_preserves_decision()
-> anyhow::Result<()> {
    let dir = Scratch::new()?;
    let staged = Controller::create(&dir.0.join("Staged.rizz"))?;
    let source = dir.0.join("Rune Backup Song.rizz");
    let other = Controller::create(&dir.0.join("Other.rizz"))?;
    let delayed = dir.0.join("Delayed.rizz");
    let instrument = {
        let mut setup = Studio::new(Score::load(&staged, true)?);
        setup.paths.local = dir.0.join("setup-profile");
        let instrument = setup.song.ctl.add_forge_track("Gold Finch")?;
        setup.song.reindex();
        assert!(setup.save_in_place());
        instrument
    };
    fs::copy(&staged, &source)?;

    let mut s = Studio::new(Score::load(&source, true)?);
    s.paths.local = dir.0.join("profile");
    s.layout = Default::default();
    s.ui_zoom = 1.;
    assert!(s.target.is_none());
    let source_bytes = fs::read(&source)?;
    let other_bytes = fs::read(&other)?;

    rename(&mut s, "Unsaved take")?;
    rename(&mut s, "Later")?;
    assert!(s.song.ctl.undo()?);
    let lane = s.song.doc().tracks().len() - 1;
    s.select_track(lane);
    s.switch(crate::Page::Arrange);

    let size = (1280., 800.);
    let mut rt = crate::studio_input(crate::AppSpec::without_init("Studio", size, crate::view), s)
        .headless_runtime(size, Env::new(true, 1.));
    rt.frame(0.);

    let session = rt.state.session_id;
    let doc = rt.state.song.doc().clone();
    let selection = (rt.state.track, rt.state.clip, rt.state.anchor);
    let history = (
        rt.state.song.ctl.document_revision(),
        rt.state.song.ctl.undo_stack().undo_len(),
        rt.state.song.ctl.undo_stack().redo_len(),
    );
    assert!(rt.state.dirty() && history.1 > 0 && history.2 > 0);

    rt.update(|s, tx| s.request(Transition::Open(other.clone()), tx));
    rt.frame(0.016);
    assert!(matches!(&rt.state.prompt, Some(Transition::Open(p)) if p == &other));
    rt.click("save-and-continue");
    rt.frame(0.016);

    crate::forge::open_first_editor(&mut rt.state);
    crate::forge::stop_audition(&mut rt.state);
    assert!(crate::forge::select_for_editor(
        &mut rt.state,
        instrument,
        "Ballast"
    ));
    assert!(crate::forge::pending(&rt.state));
    assert_eq!(rt.state.song.ctl.document_revision(), history.0);

    answer(&mut rt, &delayed);
    rt.frame(0.016);
    assert!(!delayed.exists());
    assert_eq!(fs::read(&source)?, source_bytes);
    assert_eq!(fs::read(&other)?, other_bytes);
    assert_eq!(rt.state.session_id, session);
    assert_eq!(rt.state.song.ctl.source(), source.as_path());
    assert!(Arc::ptr_eq(rt.state.song.doc(), &doc));
    assert_eq!((rt.state.track, rt.state.clip, rt.state.anchor), selection);
    assert_eq!(
        (
            rt.state.song.ctl.document_revision(),
            rt.state.song.ctl.undo_stack().undo_len(),
            rt.state.song.ctl.undo_stack().redo_len(),
        ),
        history
    );
    assert!(rt.state.dirty() && crate::forge::pending(&rt.state));
    assert!(matches!(&rt.state.prompt, Some(Transition::Open(p)) if p == &other));
    assert!(!rt.state.project_path.active());
    Ok(())
}

#[test]
fn repeated_close_and_quit_while_prompt_open_produce_one_decision_and_one_save()
-> anyhow::Result<()> {
    use rune::{CloseResponse, Key, KeyEvent, Mods, QuitResponse};

    let settle = |rt: &mut Runtime<Studio>| {
        rt.frame(0.016);
        rt.frame(0.016);
    };
    let unsaved_dialogs = |rt: &Runtime<Studio>| {
        rt.elements()
            .into_iter()
            .filter(|e| !e.exiting && e.key.as_deref() == Some("unsaved"))
            .count()
    };
    let backup_count = |dir: &Path| -> anyhow::Result<usize> {
        Ok(fs::read_dir(dir)?
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .filter(|e| e.file_name().to_string_lossy().starts_with("Rune Backup "))
            .count())
    };
    let quit_key = KeyEvent {
        key: Key::Command('q'),
        mods: Mods::CMD
            | if cfg!(target_os = "macos") {
                Mods::LOGO
            } else {
                Mods::CTRL
            },
    };

    // Part 1: Native project with an adopted in-place save target.
    {
        let dir = Scratch::new()?;
        let source = Controller::create(&dir.0.join("Project.rizz"))?;
        let original = fs::read(&source)?;
        let mut s = Studio::new(Score::load(&source, true)?);
        s.paths.local = dir.0.join("profile");
        s.layout = Default::default();
        s.ui_zoom = 1.;
        s.switch(crate::Page::Arrange);
        assert!(s.target.is_some());
        rename(&mut s, "Unsaved take")?;
        let draft = s.song.doc().clone();
        let session = s.session_id;
        let selected_track = s.track;
        let depth = s.song.ctl.undo_stack().undo_len();
        let size = (1280., 800.);
        let mut rt =
            crate::studio_input(crate::AppSpec::without_init("Studio", size, crate::view), s)
                .headless_runtime(size, Env::new(true, 1.));
        rt.window_focus(true);
        settle(&mut rt);

        // Repeated close/quit/Ctrl+Q while the prompt is open produce one modal
        // decision and no premature save.
        rt.update(|s, tx| {
            assert!(matches!(super::close_request(s, tx), CloseResponse::Defer));
        });
        settle(&mut rt);
        assert!(matches!(rt.state.prompt, Some(Transition::Close)));
        assert_eq!(unsaved_dialogs(&rt), 1);

        rt.update(|s, tx| {
            assert!(matches!(super::close_request(s, tx), CloseResponse::Defer));
        });
        settle(&mut rt);
        assert!(matches!(rt.state.prompt, Some(Transition::Close)));
        assert_eq!(unsaved_dialogs(&rt), 1);

        rt.key(quit_key.clone());
        rt.key_up(quit_key.clone());
        settle(&mut rt);
        assert!(matches!(rt.state.prompt, Some(Transition::Close)));
        assert_eq!(unsaved_dialogs(&rt), 1);

        rt.update(|s, tx| {
            assert!(matches!(super::quit_request(s, tx), QuitResponse::Defer));
            assert!(matches!(super::quit_request(s, tx), QuitResponse::Defer));
        });
        settle(&mut rt);
        assert!(matches!(rt.state.prompt, Some(Transition::Quit)));
        assert_eq!(unsaved_dialogs(&rt), 1);
        assert_eq!(backup_count(&dir.0)?, 0);
        assert_eq!(fs::read(&source)?, original);

        // A single Cancel dismisses the one decision completely.
        rt.click("cancel-discard");
        settle(&mut rt);
        assert!(rt.state.prompt.is_none());
        assert_eq!(unsaved_dialogs(&rt), 0);
        assert_eq!(rt.state.session_id, session);
        assert_eq!(rt.state.track, selected_track);
        assert!(Arc::ptr_eq(rt.state.song.doc(), &draft));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        assert!(rt.state.dirty() && !rt.state.allow_close);
        assert_eq!(backup_count(&dir.0)?, 0);
        assert_eq!(fs::read(&source)?, original);

        // Repeat close/quit again, then confirm Save once.
        rt.update(|s, tx| {
            assert!(matches!(super::close_request(s, tx), CloseResponse::Defer));
            assert!(matches!(super::close_request(s, tx), CloseResponse::Defer));
            assert!(matches!(super::quit_request(s, tx), QuitResponse::Defer));
        });
        settle(&mut rt);
        assert!(matches!(rt.state.prompt, Some(Transition::Quit)));
        assert_eq!(unsaved_dialogs(&rt), 1);

        rt.click("save-and-continue");
        settle(&mut rt);
        assert!(rt.state.prompt.is_none());
        assert_eq!(unsaved_dialogs(&rt), 0);
        assert!(rt.state.allow_close && !rt.state.dirty() && rt.state.target.is_some());
        assert_eq!(rt.state.track, selected_track);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        assert_eq!(backup_count(&dir.0)?, 1);
        let saved_bytes = fs::read(&source)?;
        assert_eq!(
            Controller::open_preserving(&source, true)?
                .project()
                .tracks()[0]
                .name(),
            "Unsaved take"
        );

        // A late duplicate save_and_continue or follow-up close/quit after approval
        // must not re-save or create another backup.
        rt.update(|s, tx| {
            save_and_continue(s, tx);
            assert!(matches!(super::close_request(s, tx), CloseResponse::Close));
            assert!(matches!(super::quit_request(s, tx), QuitResponse::Quit));
        });
        settle(&mut rt);
        assert!(rt.state.prompt.is_none() && !rt.state.dirty());
        assert_eq!(backup_count(&dir.0)?, 1);
        assert_eq!(fs::read(&source)?, saved_bytes);
    }

    // Part 2: Unadopted project (Save As path) — repeated close while a native
    // Save As chooser is open retires the stale chooser so only one save lands.
    {
        let dir = Scratch::new()?;
        let source = Controller::create(&dir.0.join("Rune Backup draft.rizz"))?;
        let original = fs::read(&source)?;
        let dest = dir.0.join("Saved once.rizz");
        let mut s = Studio::new(Score::load(&source, true)?);
        s.paths.local = dir.0.join("profile");
        s.layout = Default::default();
        s.ui_zoom = 1.;
        s.switch(crate::Page::Arrange);
        assert!(s.target.is_none());
        rename(&mut s, "Saved once")?;
        let size = (1280., 800.);
        let mut rt =
            crate::studio_input(crate::AppSpec::without_init("Studio", size, crate::view), s)
                .headless_runtime(size, Env::new(true, 1.));
        rt.window_focus(true);
        settle(&mut rt);

        rt.update(|s, tx| {
            assert!(matches!(super::close_request(s, tx), CloseResponse::Defer));
        });
        settle(&mut rt);
        assert_eq!(unsaved_dialogs(&rt), 1);

        rt.click("save-and-continue");
        settle(&mut rt);
        // Repeated close while the Save As dialog is outstanding invalidates the
        // first chooser ticket instead of letting two saves race.
        rt.update(|s, tx| {
            assert!(matches!(super::close_request(s, tx), CloseResponse::Defer));
        });
        settle(&mut rt);
        answer(&mut rt, &dest);
        settle(&mut rt);
        assert!(!dest.exists());
        assert!(rt.state.dirty() && !rt.state.allow_close);
        assert!(matches!(rt.state.prompt, Some(Transition::Close)));
        assert_eq!(unsaved_dialogs(&rt), 1);

        rt.click("save-and-continue");
        settle(&mut rt);
        answer(&mut rt, &dest);
        settle(&mut rt);
        assert!(dest.is_file());
        assert!(!rt.state.dirty() && rt.state.target.is_some());
        assert!(rt.state.prompt.is_none() && rt.state.allow_close);
        assert_eq!(unsaved_dialogs(&rt), 0);
        let dest_bytes = fs::read(&dest)?;
        assert_eq!(fs::read(&source)?, original);
        assert_eq!(
            Controller::open_preserving(&dest, true)?.project().tracks()[0].name(),
            "Saved once"
        );

        rt.update(save_and_continue);
        settle(&mut rt);
        assert_eq!(fs::read(&dest)?, dest_bytes);
    }

    Ok(())
}

#[test]
fn forge_draft_apply_and_cancel_then_retry_replacement_continues_exactly_once() -> anyhow::Result<()>
{
    let settle = |rt: &mut Runtime<Studio>| {
        rt.frame(0.016);
        rt.frame(0.016);
    };
    let history = |s: &Studio| {
        let ctl = &s.song.ctl;
        let stack = ctl.undo_stack();
        (ctl.document_revision(), stack.undo_len(), stack.redo_len())
    };
    let selection = |s: &Studio| (s.track, s.clip, s.anchor);
    let backup_count = |dir: &Path| -> anyhow::Result<usize> {
        Ok(fs::read_dir(dir)?
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .filter(|e| e.file_name().to_string_lossy().starts_with("Rune Backup "))
            .count())
    };
    let patch_of = |s: &Studio, track: rizz_core::TrackId| {
        s.song
            .doc()
            .track(track)
            .unwrap()
            .native_instrument()
            .unwrap()
            .patch_json
            .clone()
    };

    // Cancel branch: draft edit blocks Transition::Open; forge-cancel leaves
    // clean/history unchanged; retry Open replaces once; duplicate continuation is no-op.
    {
        let dir = Scratch::new()?;
        let source = Controller::create(&dir.0.join("Song.rizz"))?;
        let other = Controller::create(&dir.0.join("Other.rizz"))?;
        let mut s = Studio::new(Score::load(&source, true)?);
        s.paths.local = dir.0.join("profile");
        s.layout = Default::default();
        s.ui_zoom = 1.;
        let instrument = s.song.ctl.add_forge_track("Gold Finch")?;
        s.song.reindex();
        assert!(s.save_in_place());
        let source_bytes = fs::read(&source)?;
        let other_bytes = fs::read(&other)?;
        let backups_before = backup_count(&dir.0)?;
        let original_patch = patch_of(&s, instrument);

        let lane = s.song.doc().tracks().len() - 1;
        s.select_track(lane);
        s.switch(crate::Page::Devices);

        let size = (1280., 800.);
        let mut rt =
            crate::studio_input(crate::AppSpec::without_init("Studio", size, crate::view), s)
                .headless_runtime(size, Env::new(true, 1.));
        rt.frame(0.);

        let original_session = rt.state.session_id;
        let original_doc = rt.state.song.doc().clone();
        let original_selection = selection(&rt.state);
        let original_history = history(&rt.state);
        assert!(!rt.state.dirty());

        // Open Forge Play and create an unapplied draft edit on the clean saved project.
        rt.click("forge-play");
        rt.frame(0.016);
        crate::forge::stop_audition(&mut rt.state);
        assert!(crate::forge::select_for_editor(
            &mut rt.state,
            instrument,
            "Ballast"
        ));
        rt.frame(0.016);
        assert!(!rt.state.dirty() && crate::forge::pending(&rt.state));
        assert!(Arc::ptr_eq(rt.state.song.doc(), &original_doc));
        assert_eq!(history(&rt.state), original_history);

        // Transition::Open must be blocked while the Forge draft is pending.
        rt.update(|s, tx| s.request(Transition::Open(other.clone()), tx));
        rt.frame(0.016);
        assert_eq!(rt.state.session_id, original_session);
        assert_eq!(rt.state.song.ctl.source(), source.as_path());
        assert!(Arc::ptr_eq(rt.state.song.doc(), &original_doc));
        assert_eq!(selection(&rt.state), original_selection);
        assert_eq!(history(&rt.state), original_history);
        assert!(!rt.state.dirty() && rt.state.prompt.is_none());
        assert!(rt.state.notice.contains("Forge"), "{}", rt.state.notice);
        assert!(crate::forge::pending(&rt.state));
        assert_eq!(fs::read(&source)?, source_bytes);
        assert_eq!(fs::read(&other)?, other_bytes);
        assert_eq!(backup_count(&dir.0)?, backups_before);

        // Cancelling the Forge draft leaves the clean document and history unchanged.
        rt.click("forge-cancel");
        settle(&mut rt);
        assert!(!crate::forge::pending(&rt.state));
        assert!(rt.find("forge-cancel").is_none());
        assert_eq!(rt.state.session_id, original_session);
        assert_eq!(rt.state.song.ctl.source(), source.as_path());
        assert!(Arc::ptr_eq(rt.state.song.doc(), &original_doc));
        assert_eq!(patch_of(&rt.state, instrument), original_patch);
        assert_eq!(selection(&rt.state), original_selection);
        assert_eq!(history(&rt.state), original_history);
        assert!(!rt.state.dirty() && rt.state.prompt.is_none());
        assert_eq!(fs::read(&source)?, source_bytes);
        assert_eq!(fs::read(&other)?, other_bytes);
        assert_eq!(backup_count(&dir.0)?, backups_before);

        // Retrying Transition::Open replaces the session once.
        rt.update(|s, tx| s.request(Transition::Open(other.clone()), tx));
        settle(&mut rt);
        let replaced_session = rt.state.session_id;
        let replaced_doc = rt.state.song.doc().clone();
        let replaced_selection = selection(&rt.state);
        let replaced_history = history(&rt.state);
        assert_ne!(replaced_session, original_session);
        assert_eq!(rt.state.song.ctl.source(), other.as_path());
        assert!(!Arc::ptr_eq(&replaced_doc, &original_doc));
        assert!(!rt.state.dirty() && rt.state.prompt.is_none());
        assert_eq!(
            (
                rt.state.song.ctl.undo_stack().undo_len(),
                rt.state.song.ctl.undo_stack().redo_len(),
            ),
            (0, 0)
        );
        assert_eq!(fs::read(&source)?, source_bytes);
        assert_eq!(fs::read(&other)?, other_bytes);
        assert_eq!(backup_count(&dir.0)?, backups_before);

        // A duplicate continuation call must be a no-op.
        rt.update(save_and_continue);
        settle(&mut rt);
        assert_eq!(rt.state.session_id, replaced_session);
        assert_eq!(rt.state.song.ctl.source(), other.as_path());
        assert!(Arc::ptr_eq(rt.state.song.doc(), &replaced_doc));
        assert_eq!(selection(&rt.state), replaced_selection);
        assert_eq!(history(&rt.state), replaced_history);
        assert!(!rt.state.dirty() && rt.state.prompt.is_none());
        assert_eq!(fs::read(&source)?, source_bytes);
        assert_eq!(fs::read(&other)?, other_bytes);
        assert_eq!(backup_count(&dir.0)?, backups_before);
    }

    // Apply branch: draft edit blocks Open; apply makes exactly one dirty
    // document edit; retry Open opens dirty prompt; save-and-continue saves
    // once then replaces once; duplicate save/continuation is no-op.
    {
        let dir = Scratch::new()?;
        let source = Controller::create(&dir.0.join("Song.rizz"))?;
        let other = Controller::create(&dir.0.join("Other.rizz"))?;
        let mut s = Studio::new(Score::load(&source, true)?);
        s.paths.local = dir.0.join("profile");
        s.layout = Default::default();
        s.ui_zoom = 1.;
        let instrument = s.song.ctl.add_forge_track("Gold Finch")?;
        s.song.reindex();
        assert!(s.save_in_place());
        let source_bytes = fs::read(&source)?;
        let other_bytes = fs::read(&other)?;
        let backups_before = backup_count(&dir.0)?;
        let original_patch = patch_of(&s, instrument);

        let lane = s.song.doc().tracks().len() - 1;
        s.select_track(lane);
        s.switch(crate::Page::Devices);

        let size = (1280., 800.);
        let mut rt =
            crate::studio_input(crate::AppSpec::without_init("Studio", size, crate::view), s)
                .headless_runtime(size, Env::new(true, 1.));
        rt.frame(0.);

        let original_session = rt.state.session_id;
        let original_doc = rt.state.song.doc().clone();
        let original_selection = selection(&rt.state);
        let original_history = history(&rt.state);
        assert!(!rt.state.dirty());

        // Open Forge Play and create an unapplied draft edit on the clean saved project.
        rt.click("forge-play");
        rt.frame(0.016);
        crate::forge::stop_audition(&mut rt.state);
        assert!(crate::forge::select_for_editor(
            &mut rt.state,
            instrument,
            "Ballast"
        ));
        rt.frame(0.016);
        assert!(!rt.state.dirty() && crate::forge::pending(&rt.state));

        // Transition::Open must be blocked while the Forge draft is pending.
        rt.update(|s, tx| s.request(Transition::Open(other.clone()), tx));
        rt.frame(0.016);
        assert_eq!(rt.state.session_id, original_session);
        assert_eq!(rt.state.song.ctl.source(), source.as_path());
        assert!(Arc::ptr_eq(rt.state.song.doc(), &original_doc));
        assert_eq!(selection(&rt.state), original_selection);
        assert_eq!(history(&rt.state), original_history);
        assert!(!rt.state.dirty() && rt.state.prompt.is_none());
        assert!(rt.state.notice.contains("Forge"), "{}", rt.state.notice);
        assert!(crate::forge::pending(&rt.state));
        assert_eq!(fs::read(&source)?, source_bytes);
        assert_eq!(fs::read(&other)?, other_bytes);
        assert_eq!(backup_count(&dir.0)?, backups_before);

        // Applying the Forge draft commits exactly one dirty document edit.
        rt.click("forge-apply");
        settle(&mut rt);
        assert!(!crate::forge::pending(&rt.state));
        assert!(!rt.state.song.ctl.forge_edit_active());
        assert!(rt.find("forge-apply").is_none());
        assert_eq!(rt.state.session_id, original_session);
        assert_eq!(rt.state.song.ctl.source(), source.as_path());
        let applied_doc = rt.state.song.doc().clone();
        let applied_patch = patch_of(&rt.state, instrument);
        let applied_history = history(&rt.state);
        assert!(!Arc::ptr_eq(&applied_doc, &original_doc));
        assert_ne!(applied_patch, original_patch);
        assert!(rt.state.dirty() && rt.state.prompt.is_none());
        assert_eq!(
            applied_history,
            (original_history.0 + 1, original_history.1 + 1, 0)
        );
        assert_eq!(selection(&rt.state), original_selection);
        assert_eq!(fs::read(&source)?, source_bytes);
        assert_eq!(fs::read(&other)?, other_bytes);
        assert_eq!(backup_count(&dir.0)?, backups_before);

        // Retrying Transition::Open now opens the dirty-project confirmation prompt.
        rt.update(|s, tx| s.request(Transition::Open(other.clone()), tx));
        settle(&mut rt);
        assert!(matches!(&rt.state.prompt, Some(Transition::Open(p)) if p == &other));
        assert!(rt.find("unsaved").is_some());
        assert_eq!(rt.state.session_id, original_session);
        assert_eq!(rt.state.song.ctl.source(), source.as_path());
        assert!(Arc::ptr_eq(rt.state.song.doc(), &applied_doc));
        assert_eq!(selection(&rt.state), original_selection);
        assert_eq!(history(&rt.state), applied_history);
        assert!(rt.state.dirty());
        assert_eq!(fs::read(&source)?, source_bytes);
        assert_eq!(fs::read(&other)?, other_bytes);
        assert_eq!(backup_count(&dir.0)?, backups_before);

        // Clicking save-and-continue saves once to Song.rizz, then replaces once with Other.rizz.
        rt.click("save-and-continue");
        settle(&mut rt);
        let replaced_session = rt.state.session_id;
        let replaced_doc = rt.state.song.doc().clone();
        let replaced_selection = selection(&rt.state);
        let replaced_history = history(&rt.state);
        assert_ne!(replaced_session, original_session);
        assert_eq!(rt.state.song.ctl.source(), other.as_path());
        assert!(!Arc::ptr_eq(&replaced_doc, &applied_doc));
        assert!(!rt.state.dirty() && rt.state.prompt.is_none());
        assert!(rt.find("unsaved").is_none());
        assert_eq!(
            (
                rt.state.song.ctl.undo_stack().undo_len(),
                rt.state.song.ctl.undo_stack().redo_len(),
            ),
            (0, 0)
        );
        let saved_source_bytes = fs::read(&source)?;
        assert_ne!(saved_source_bytes, source_bytes);
        assert_eq!(fs::read(&other)?, other_bytes);
        assert_eq!(backup_count(&dir.0)?, backups_before + 1);
        assert_eq!(
            Controller::open_preserving(&source, true)?
                .project()
                .track(instrument)
                .unwrap()
                .native_instrument()
                .unwrap()
                .patch_json,
            applied_patch
        );

        // A duplicate save/continuation call must be a no-op.
        rt.update(save_and_continue);
        settle(&mut rt);
        assert_eq!(rt.state.session_id, replaced_session);
        assert_eq!(rt.state.song.ctl.source(), other.as_path());
        assert!(Arc::ptr_eq(rt.state.song.doc(), &replaced_doc));
        assert_eq!(selection(&rt.state), replaced_selection);
        assert_eq!(history(&rt.state), replaced_history);
        assert!(!rt.state.dirty() && rt.state.prompt.is_none());
        assert_eq!(fs::read(&source)?, saved_source_bytes);
        assert_eq!(fs::read(&other)?, other_bytes);
        assert_eq!(backup_count(&dir.0)?, backups_before + 1);
    }

    Ok(())
}
