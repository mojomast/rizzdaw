use super::*;
use crate::{manifold, native_part};
use manifold::Host;
use rizzdaw_cli::Staging;
use rizzdaw_rune::controller::manifold::{Source, inspect};
use rune::{AppSpec, Env, Key, KeyEvent, Runtime};
use std::{
    fs,
    sync::Arc,
    time::{Duration, Instant},
};

fn click(rt: &mut Runtime<Studio>, key: &str) {
    assert!(rt.find(key).is_some(), "missing {key}");
    rt.click(key);
    rt.frame(0.016);
}

fn tracks(dir: &Staging) -> anyhow::Result<Runtime<Studio>> {
    let source = Controller::create(&dir.path().join("Strings.rizz"))?;
    let mut s = Studio::new(Score::load(&source, true)?);
    s.paths.local = dir.path().join("config");
    s.switch(Page::Tracks);
    let size = (1920., 1080.);
    let mut rt = AppSpec {
        on_key: Some(crate::studio_key),
        ..AppSpec::without_init("Studio", size, crate::view)
    }
    .with_state(s)
    .on_key_capture(crate::studio_key_capture)
    .modifier_keys()
    .headless_runtime(size, Env::new(true, 1.));
    rt.frame(0.);
    Ok(rt)
}

fn added(dir: &Staging) -> anyhow::Result<Runtime<Studio>> {
    let mut rt = tracks(dir)?;
    click(&mut rt, "track-manifold");
    Ok(rt)
}

fn mounted(dir: &Staging) -> anyhow::Result<Runtime<Studio>> {
    let mut rt = added(dir)?;
    click(&mut rt, "part-12-0");
    Ok(rt)
}

fn key(rt: &mut Runtime<Studio>, key: Key) {
    let mut event = KeyEvent::from(key);
    event.mods.cmd = matches!(event.key, Key::Command(_));
    rt.key(event.clone());
    rt.key_up(event);
    rt.frame(0.016);
}

fn palette(rt: &mut Runtime<Studio>, command: &str) {
    key(rt, Key::Command('k'));
    assert_eq!(rt.presented_focus_key(), Some("command-search"));
    key(rt, Key::Text(command.to_lowercase()));
    assert!(rt.find("command-results").is_some());
    key(rt, Key::Enter);
    assert!(!rt.state.commands.is_open());
}

fn ready(s: &Studio) {
    assert!(!native_part::draft_pending(s));
    #[cfg(feature = "workspace-experimental")]
    {
        assert!(native_part::discovery::eligible(s));
        assert!(!native_part::discovery::busy(s));
    }
}

fn history(s: &Studio) -> (u64, usize, usize) {
    let ctl = &s.song.ctl;
    let stack = ctl.undo_stack();
    (ctl.document_revision(), stack.undo_len(), stack.redo_len())
}

#[test]
fn strings_owner_undo_requires_cancel_on_each_new_branch() -> anyhow::Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut rt = tracks(&dir)?;
    rt.poll = Some(crate::poll);
    let blank = rt.state.song.doc().clone();
    let depth = history(&rt.state).1;
    // Each Add forks the preceding Undo's redo branch at the same track index.
    let routes: [fn(&mut Runtime<Studio>); 3] = [
        |rt| key(rt, Key::Command('z')),
        |rt| click(rt, "Undo"),
        |rt| palette(rt, "Undo"),
    ];
    for undo in routes {
        click(&mut rt, "menu-edit");
        click(&mut rt, "menu-add-strings");
        ready(&rt.state);
        let added = rt.state.song.doc().clone();
        let owner = added.tracks()[rt.state.track].id();
        assert!(blank.track(owner).is_none());
        let before = history(&rt.state);
        assert_eq!((before.1, before.2), (depth + 1, 0));
        click(&mut rt, "part-tone");
        click(&mut rt, "manifold-preset-1");
        assert!(native_part::draft_pending(&rt.state));
        let draft = rt.state.manifold().editor.as_ref().unwrap().draft;
        undo(&mut rt);
        assert!(rt.state.notice.contains("Apply") && rt.state.notice.contains("Cancel"));
        assert!(Arc::ptr_eq(&added, rt.state.song.doc()));
        assert_eq!(history(&rt.state), before);
        assert!(native_part::draft_pending(&rt.state));
        assert_eq!(rt.state.manifold().editor.as_ref().unwrap().draft, draft);
        click(&mut rt, "manifold-btn-Cancel");
        ready(&rt.state);
        assert_eq!(history(&rt.state), before);
        undo(&mut rt);
        assert!(Arc::ptr_eq(&blank, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().redo_len(), 1);
    }
    Ok(())
}

#[test]
fn strings_apply_is_one_document_edit_and_cancel_preserves_redo() -> anyhow::Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut rt = added(&dir)?;
    rt.poll = Some(crate::poll);
    let added = rt.state.song.doc().clone();
    let owner = added.tracks()[rt.state.track].id();
    let depth = history(&rt.state).1;
    click(&mut rt, "part-tone");
    click(&mut rt, "manifold-preset-1");
    key(&mut rt, Key::Command('z'));
    assert!(native_part::draft_pending(&rt.state));
    assert!(Arc::ptr_eq(&added, rt.state.song.doc()));
    click(&mut rt, "manifold-btn-Apply");
    ready(&rt.state);
    let applied = rt.state.song.doc().clone();
    let (Source::Native(old), Source::Native(new)) = (
        inspect(&added, owner, true)?,
        inspect(&applied, owner, true)?,
    ) else {
        anyhow::bail!("Strings owner missing across Apply");
    };
    assert_eq!(old.instance(), new.instance());
    assert_ne!(old.base(), new.base());
    assert_eq!(history(&rt.state).1, depth + 1);
    key(&mut rt, Key::Command('z'));
    assert!(Arc::ptr_eq(&added, rt.state.song.doc()));
    ready(&rt.state);
    key(&mut rt, Key::Command('y'));
    assert!(Arc::ptr_eq(&applied, rt.state.song.doc()));
    click(&mut rt, "Undo");
    assert!(Arc::ptr_eq(&added, rt.state.song.doc()));
    let undone = history(&rt.state);
    assert_eq!((undone.1, undone.2), (depth, 1));
    click(&mut rt, "part-tone");
    click(&mut rt, "manifold-preset-1");
    assert!(native_part::draft_pending(&rt.state));
    palette(&mut rt, "Redo");
    assert!(rt.state.notice.contains("Cancel") && native_part::draft_pending(&rt.state));
    assert_eq!(history(&rt.state), undone);
    click(&mut rt, "manifold-btn-Cancel");
    assert_eq!(history(&rt.state), undone);
    palette(&mut rt, "Redo");
    assert!(Arc::ptr_eq(&applied, rt.state.song.doc()));
    ready(&rt.state);
    Ok(())
}

#[test]
fn unrelated_tempo_history_preserves_the_applicable_strings_draft() -> anyhow::Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut rt = added(&dir)?;
    rt.poll = Some(crate::poll);
    let original = rt.state.song.doc().clone();
    click(&mut rt, "part-tone");
    click(&mut rt, "manifold-preset-1");
    assert!(native_part::draft_pending(&rt.state));
    rt.update(|s, _| s.run(|ctl| ctl.set_tempo(131.)));
    rt.frame(0.016);
    let changed = rt.state.song.doc().clone();
    assert!(!Arc::ptr_eq(&original, &changed));
    key(&mut rt, Key::Command('z'));
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    key(&mut rt, Key::Command('y'));
    assert!(Arc::ptr_eq(&changed, rt.state.song.doc()));
    assert!(native_part::draft_pending(&rt.state));
    click(&mut rt, "manifold-btn-Apply");
    ready(&rt.state);
    key(&mut rt, Key::Command('z'));
    assert!(Arc::ptr_eq(&changed, rt.state.song.doc()));
    Ok(())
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

#[test]
fn strings_close_and_new_resume_after_cancel_and_history_fork() -> anyhow::Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut rt = added(&dir)?;
    let source = rt.state.song.ctl.source().to_owned();
    let original = fs::read(&source)?;
    let next = dir.path().join("Next.rizz");
    let new_project = |rt: &mut Runtime<Studio>| {
        click(rt, "menu-file");
        click(rt, "new-project");
        rt.resolve_file_dialog(Some(next.clone())).unwrap();
        rt.frame(0.016);
        assert!(!next.exists());
    };
    // Exercise the registered callback's decision. Native delivery needs RE2.
    let close = |rt: &mut Runtime<Studio>| {
        rt.update(|s, tx| assert!(matches!(close_request(s, tx), CloseResponse::Defer)));
        rt.frame(0.016);
    };
    let added = rt.state.song.doc().clone();
    let owner = added.tracks()[rt.state.track].id();
    click(&mut rt, "part-tone");
    click(&mut rt, "manifold-preset-1");
    click(&mut rt, "Undo");
    assert!(native_part::draft_pending(&rt.state));
    key(&mut rt, Key::Command('q'));
    assert!(rt.state.prompt.is_none() && !rt.state.allow_close);
    close(&mut rt);
    assert!(rt.state.prompt.is_none() && !rt.state.allow_close);
    new_project(&mut rt);
    assert!(rt.state.prompt.is_none() && native_part::draft_pending(&rt.state));
    assert!(Arc::ptr_eq(&added, rt.state.song.doc()));
    click(&mut rt, "manifold-btn-Cancel");
    click(&mut rt, "Undo");
    assert!(rt.state.song.doc().track(owner).is_none());
    assert!(rt.state.song.ctl.undo_stack().can_redo());
    click(&mut rt, "menu-transport");
    click(&mut rt, "menu-tempo-up");
    assert!(!rt.state.song.ctl.undo_stack().can_redo());
    key(&mut rt, Key::Command('q'));
    assert!(matches!(rt.state.prompt, Some(Transition::Quit)));
    click(&mut rt, "cancel-discard");
    close(&mut rt);
    assert!(matches!(rt.state.prompt, Some(Transition::Close)));
    click(&mut rt, "cancel-discard");
    new_project(&mut rt);
    assert!(matches!(&rt.state.prompt, Some(Transition::New(p, None)) if p == &next));
    click(&mut rt, "cancel-discard");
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
    crate::session::settle_save(&mut rt);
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
    crate::session::settle_save(&mut rt);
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

fn backup_count(dir: &Path) -> anyhow::Result<usize> {
    Ok(fs::read_dir(dir)?
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("Rune Backup ")
        })
        .count())
}

struct BlockedStringsOpen {
    rt: Box<Runtime<Studio>>,
    source: PathBuf,
    other: PathBuf,
    source_bytes: Vec<u8>,
    other_bytes: Vec<u8>,
    backups_before: usize,
    session_before: rizz_core::ProjectId,
    doc_before: Arc<rizz_core::Document>,
    owner: rizz_core::TrackId,
    history_before: (u64, usize, usize),
    selection_before: (usize, usize),
}

fn stage_blocked_strings_open(dir: &Staging) -> anyhow::Result<BlockedStringsOpen> {
    let mut rt = Box::new(mounted(dir)?);
    let source = rt.state.song.ctl.source().to_owned();
    let other = Controller::create(&dir.path().join("Other.rizz"))?;
    let other_bytes = fs::read(&other)?;
    rt.update(Studio::save_current);
    crate::session::settle_save(&mut rt);
    assert!(!rt.state.dirty() && rt.state.target.is_some());

    let session_before = rt.state.session_id;
    let doc_before = rt.state.song.doc().clone();
    let owner = doc_before.tracks()[rt.state.track].id();
    let history_before = history(&rt.state);
    let selection_before = (rt.state.track, rt.state.clip);
    let source_bytes = fs::read(&source)?;
    let backups_before = backup_count(dir.path())?;

    click(&mut rt, "part-tone");
    click(&mut rt, "manifold-preset-1");
    assert!(!rt.state.dirty() && native_part::draft_pending(&rt.state));

    rt.update(|s, tx| s.request(Transition::Open(other.clone()), tx));
    rt.frame(0.016);
    assert!(rt.state.prompt.is_none() && !rt.state.allow_close);
    assert!(native_part::draft_pending(&rt.state));
    assert!(
        rt.state.notice.contains("Strings")
            && rt.state.notice.contains("Apply")
            && rt.state.notice.contains("Cancel"),
        "{}",
        rt.state.notice
    );
    assert_eq!(rt.state.session_id, session_before);
    assert_eq!(rt.state.song.ctl.source(), source.as_path());
    assert!(Arc::ptr_eq(rt.state.song.doc(), &doc_before));
    assert_eq!(history(&rt.state), history_before);
    assert_eq!((rt.state.track, rt.state.clip), selection_before);
    assert!(!rt.state.dirty());
    assert_eq!(fs::read(&source)?, source_bytes);
    assert_eq!(fs::read(&other)?, other_bytes);
    assert_eq!(backup_count(dir.path())?, backups_before);

    Ok(BlockedStringsOpen {
        rt,
        source,
        other,
        source_bytes,
        other_bytes,
        backups_before,
        session_before,
        doc_before,
        owner,
        history_before,
        selection_before,
    })
}

#[test]
fn strings_draft_cancel_then_retry_open_replaces_once() -> anyhow::Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut case = stage_blocked_strings_open(&dir)?;

    click(&mut case.rt, "manifold-btn-Cancel");
    assert!(!native_part::draft_pending(&case.rt.state));
    assert!(!case.rt.state.dirty());
    assert_eq!(case.rt.state.session_id, case.session_before);
    assert_eq!(case.rt.state.song.ctl.source(), case.source.as_path());
    assert!(Arc::ptr_eq(case.rt.state.song.doc(), &case.doc_before));
    assert_eq!(history(&case.rt.state), case.history_before);
    assert_eq!(
        (case.rt.state.track, case.rt.state.clip),
        case.selection_before
    );
    assert_eq!(fs::read(&case.source)?, case.source_bytes);
    assert_eq!(fs::read(&case.other)?, case.other_bytes);
    assert_eq!(backup_count(dir.path())?, case.backups_before);

    case.rt
        .update(|s, tx| s.request(Transition::Open(case.other.clone()), tx));
    case.rt.frame(0.016);
    let session_after = case.rt.state.session_id;
    let doc_after = case.rt.state.song.doc().clone();
    let history_after = history(&case.rt.state);
    let selection_after = (case.rt.state.track, case.rt.state.clip);
    assert_ne!(session_after, case.session_before);
    assert_eq!(case.rt.state.song.ctl.source(), case.other.as_path());
    assert!(
        case.rt.state.prompt.is_none() && !case.rt.state.dirty() && case.rt.state.target.is_some()
    );
    assert!(!Arc::ptr_eq(&doc_after, &case.doc_before));
    assert_eq!((history_after.1, history_after.2), (0, 0));
    assert_eq!(selection_after, (0, 0));
    assert_eq!(fs::read(&case.source)?, case.source_bytes);
    assert_eq!(fs::read(&case.other)?, case.other_bytes);
    assert_eq!(backup_count(dir.path())?, case.backups_before);

    case.rt.update(save_and_continue);
    case.rt.frame(0.016);
    assert_eq!(case.rt.state.session_id, session_after);
    assert_eq!(case.rt.state.song.ctl.source(), case.other.as_path());
    assert!(Arc::ptr_eq(case.rt.state.song.doc(), &doc_after));
    assert_eq!(history(&case.rt.state), history_after);
    assert_eq!((case.rt.state.track, case.rt.state.clip), selection_after);
    assert!(case.rt.state.prompt.is_none() && !case.rt.state.dirty());
    assert_eq!(fs::read(&case.source)?, case.source_bytes);
    assert_eq!(fs::read(&case.other)?, case.other_bytes);
    assert_eq!(backup_count(dir.path())?, case.backups_before);
    Ok(())
}

#[test]
fn strings_draft_apply_then_retry_open_saves_and_replaces_once() -> anyhow::Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut case = stage_blocked_strings_open(&dir)?;

    click(&mut case.rt, "manifold-btn-Apply");
    assert!(!native_part::draft_pending(&case.rt.state));
    assert!(case.rt.state.dirty());
    assert_eq!(case.rt.state.session_id, case.session_before);
    assert_eq!(case.rt.state.song.ctl.source(), case.source.as_path());
    assert_eq!(
        (case.rt.state.track, case.rt.state.clip),
        case.selection_before
    );
    let applied = case.rt.state.song.doc().clone();
    assert!(!Arc::ptr_eq(&applied, &case.doc_before));
    let (Source::Native(old), Source::Native(new)) = (
        inspect(&case.doc_before, case.owner, true)?,
        inspect(&applied, case.owner, true)?,
    ) else {
        anyhow::bail!("Strings owner missing across Apply");
    };
    assert_eq!(old.instance(), new.instance());
    assert_ne!(old.base(), new.base());
    let history_applied = history(&case.rt.state);
    assert_eq!(
        history_applied,
        (case.history_before.0 + 1, case.history_before.1 + 1, 0)
    );
    assert_eq!(fs::read(&case.source)?, case.source_bytes);
    assert_eq!(fs::read(&case.other)?, case.other_bytes);
    assert_eq!(backup_count(dir.path())?, case.backups_before);

    case.rt
        .update(|s, tx| s.request(Transition::Open(case.other.clone()), tx));
    case.rt.frame(0.016);
    assert!(matches!(&case.rt.state.prompt, Some(Transition::Open(p)) if p == &case.other));
    assert_eq!(case.rt.state.session_id, case.session_before);
    assert_eq!(case.rt.state.song.ctl.source(), case.source.as_path());
    assert!(Arc::ptr_eq(case.rt.state.song.doc(), &applied));
    assert_eq!(history(&case.rt.state), history_applied);
    assert_eq!(
        (case.rt.state.track, case.rt.state.clip),
        case.selection_before
    );
    assert!(case.rt.state.dirty());
    assert_eq!(fs::read(&case.source)?, case.source_bytes);
    assert_eq!(fs::read(&case.other)?, case.other_bytes);
    assert_eq!(backup_count(dir.path())?, case.backups_before);

    click(&mut case.rt, "save-and-continue");
    let session_after = case.rt.state.session_id;
    let doc_after = case.rt.state.song.doc().clone();
    let history_after = history(&case.rt.state);
    let selection_after = (case.rt.state.track, case.rt.state.clip);
    assert_ne!(session_after, case.session_before);
    assert_eq!(case.rt.state.song.ctl.source(), case.other.as_path());
    assert!(
        case.rt.state.prompt.is_none() && !case.rt.state.dirty() && case.rt.state.target.is_some()
    );
    assert!(!Arc::ptr_eq(&doc_after, &applied));
    assert_eq!((history_after.1, history_after.2), (0, 0));
    assert_eq!(selection_after, (0, 0));
    assert_eq!(backup_count(dir.path())?, case.backups_before + 1);
    let saved_source_bytes = fs::read(&case.source)?;
    assert_ne!(saved_source_bytes, case.source_bytes);
    assert_eq!(fs::read(&case.other)?, case.other_bytes);
    let reopened = Controller::open_preserving(&case.source, true)?;
    assert_eq!(reopened.project(), &applied);
    let Source::Native(persisted) = inspect(reopened.project(), case.owner, true)? else {
        anyhow::bail!("Strings owner missing in saved project");
    };
    assert_eq!(persisted.instance(), new.instance());
    assert_eq!(persisted.base(), new.base());

    case.rt.update(save_and_continue);
    case.rt.frame(0.016);
    assert_eq!(case.rt.state.session_id, session_after);
    assert_eq!(case.rt.state.song.ctl.source(), case.other.as_path());
    assert!(Arc::ptr_eq(case.rt.state.song.doc(), &doc_after));
    assert_eq!(history(&case.rt.state), history_after);
    assert_eq!((case.rt.state.track, case.rt.state.clip), selection_after);
    assert!(case.rt.state.prompt.is_none() && !case.rt.state.dirty());
    assert_eq!(backup_count(dir.path())?, case.backups_before + 1);
    assert_eq!(fs::read(&case.source)?, saved_source_bytes);
    assert_eq!(fs::read(&case.other)?, case.other_bytes);
    Ok(())
}
