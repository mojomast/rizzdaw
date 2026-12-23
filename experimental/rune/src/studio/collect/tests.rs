use super::{Studio, start, start_path};
#[cfg(feature = "workspace-experimental")]
use crate::workspace_ui::portability_collect::{PortabilityAction, PortabilityHost};
use crate::{Controller, Score, session, view};
use rune::{Env, Key, KeyEvent, Mods, Runtime};
use std::{
    fs,
    path::{Path, PathBuf},
};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn fixture_sized(width: f32, height: f32) -> anyhow::Result<(Scratch, Runtime<Studio>)> {
    let dir = std::env::temp_dir().join(format!("collect-path-{}", rizz_core::ProjectId::new()));
    fs::create_dir(&dir)?;
    let scratch = Scratch(dir);
    let source = Controller::create(&scratch.0.join("Song.rizz"))?;
    let mut studio = Studio::new(Score::load(&source, true)?);
    studio.paths.local = scratch.0.join("config");
    studio.browser = crate::browser::State::new(&studio.paths.local);
    let mut rt = Runtime::new(studio, view, (width, height), Env::new(true, 1.));
    rt.frame(0.);
    Ok((scratch, rt))
}

fn fixture() -> anyhow::Result<(Scratch, Runtime<Studio>)> {
    fixture_sized(640., 400.)
}

fn settle(rt: &mut Runtime<Studio>) {
    rt.frame(0.016);
    rt.frame(0.016);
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
    rt.key(KeyEvent::from(Key::Text(path.to_str().unwrap().into())));
    rt.frame(0.016);
    rt.key(KeyEvent::from(Key::Enter));
    settle(rt);
}

#[cfg(feature = "workspace-experimental")]
fn element_text(rt: &Runtime<Studio>, key: &str) -> String {
    rt.elements()
        .iter()
        .find(|element| element.key.as_deref() == Some(key) && !element.exiting)
        .and_then(|element| element.text.clone())
        .unwrap_or_default()
}

#[test]
fn manual_collect_retries_invalid_folders_and_copies_unsaved_media() -> anyhow::Result<()> {
    let (scratch, mut rt) = fixture()?;
    let source = rt.state.song.ctl.source().to_owned();
    let original = fs::read(&source)?;
    let audio = scratch.0.join("Beat.wav");
    let bytes = include_bytes!("../../../../../examples/afterglow/break.wav");
    fs::write(&audio, bytes)?;
    let track = rt.state.song.doc().tracks()[0].id();
    rt.state.song.ctl.import_audio(&audio, track, 0)?;
    rt.state.song.reindex();
    let rev = rt.state.song.ctl.document_revision();
    let parent = scratch.0.join("Portable 曲");
    rt.update(start_path);
    settle(&mut rt);
    assert!(rt.file_dialog().is_none());
    #[cfg(feature = "workspace-experimental")]
    {
        assert!(rt.state.collect.reviewing());
        rt.click("wui-collect-choosedest");
        settle(&mut rt);
    }
    for invalid in [Path::new("relative"), &source, &parent] {
        enter(&mut rt, invalid);
        assert!(rt.state.project_path.active());
        assert!(!parent.exists());
    }
    fs::create_dir(&parent)?;
    fs::remove_file(&audio)?;
    enter(&mut rt, &parent);
    assert!(rt.state.project_path.active());
    assert!(rt.state.notice.contains("Collect failed"));
    assert_eq!(fs::read_dir(&parent)?.count(), 0);
    #[cfg(feature = "workspace-experimental")]
    assert!(rt.state.collect.reviewing());
    fs::write(&audio, bytes)?;
    enter(&mut rt, &parent);
    assert!(!rt.state.project_path.active());
    assert!(rt.state.notice.starts_with("Collected copy"));
    assert!(rt.state.notice.contains("Current session stays open"));
    assert!(rt.state.notice.contains("Song.rizz"));
    assert_eq!(rt.state.song.ctl.source(), source);
    assert_eq!(rt.state.song.ctl.document_revision(), rev);
    assert!(rt.state.song.ctl.undo_stack().is_dirty());
    assert_eq!(fs::read(&source)?, original);
    #[cfg(feature = "workspace-experimental")]
    assert!(!rt.state.collect.reviewing());
    fs::remove_file(audio)?;
    let copy = parent.join("Song Collected/Song.rizz");
    let reopened = Controller::open_preserving(&copy, true)?;
    assert_eq!(reopened.project().tracks()[0].clips().len(), 1);
    let media = reopened.project().media().values().next().unwrap();
    let relative = media.path_relative().unwrap();
    assert_eq!(
        fs::read(copy.parent().unwrap().join(relative))?,
        bytes.as_slice()
    );
    Ok(())
}

#[test]
fn picker_cancel_failure_late_reply_and_success_are_distinct() -> anyhow::Result<()> {
    let (scratch, mut rt) = fixture()?;
    let copy = scratch.0.join("Song Collected/Song.rizz");
    rt.update(start);
    settle(&mut rt);
    #[cfg(feature = "workspace-experimental")]
    {
        assert!(rt.state.collect.reviewing());
        rt.click("wui-collect-choosedest");
        settle(&mut rt);
    }
    assert!(rt.file_dialog().is_some());
    rt.resolve_file_dialog(None).unwrap();
    settle(&mut rt);
    assert!(!rt.state.project_path.active());

    // A second native request while one is outstanding produces a real Err.
    rt.update(start);
    settle(&mut rt);
    #[cfg(feature = "workspace-experimental")]
    {
        rt.click("wui-collect-choosedest");
        settle(&mut rt);
    }
    assert!(rt.file_dialog().is_some());
    #[cfg(feature = "workspace-experimental")]
    {
        // Another choose request while the picker is outstanding fails through
        // the same fallback manual path draft as a double picker request.
        rt.click("wui-collect-choosedest");
        settle(&mut rt);
    }
    #[cfg(not(feature = "workspace-experimental"))]
    {
        rt.update(start);
        settle(&mut rt);
    }
    assert!(rt.state.project_path.active());
    rt.resolve_file_dialog(Some(scratch.0.clone())).unwrap();
    settle(&mut rt);
    assert!(!copy.exists());
    rt.key(KeyEvent::from(Key::Escape));
    settle(&mut rt);
    assert!(!rt.state.project_path.active());
    rt.update(start);
    settle(&mut rt);
    #[cfg(feature = "workspace-experimental")]
    {
        rt.click("wui-collect-choosedest");
        settle(&mut rt);
    }
    rt.resolve_file_dialog(Some(scratch.0.clone())).unwrap();
    settle(&mut rt);
    let original = fs::read(&copy)?;
    rt.update(start_path);
    settle(&mut rt);
    #[cfg(feature = "workspace-experimental")]
    {
        rt.click("wui-collect-choosedest");
        settle(&mut rt);
    }
    enter(&mut rt, &scratch.0);
    assert!(rt.state.project_path.active());
    assert!(rt.state.notice.contains("Destination already exists"));
    assert_eq!(fs::read(copy)?, original);
    Ok(())
}

#[test]
fn edit_undo_and_replaced_session_retire_both_collect_routes() -> anyhow::Result<()> {
    let (scratch, mut rt) = fixture()?;
    let folder = scratch.0.join("Song Collected");
    for manual in [false, true] {
        for replace in [false, true] {
            if manual {
                rt.update(start_path);
            } else {
                rt.update(start);
            }
            settle(&mut rt);
            #[cfg(feature = "workspace-experimental")]
            {
                rt.click("wui-collect-choosedest");
                settle(&mut rt);
            }
            rt.state.notice = "Current session".into();
            if replace {
                rt.state.session_id = rizz_core::ProjectId::new();
            } else {
                rt.state.song.ctl.set_tempo(143.)?;
                assert!(rt.state.song.ctl.undo()?);
            }
            if manual {
                enter(&mut rt, &scratch.0);
            } else {
                rt.resolve_file_dialog(Some(scratch.0.clone())).unwrap();
                settle(&mut rt);
            }
            assert!(!rt.state.project_path.active() && !folder.exists());
            if replace {
                assert_eq!(rt.state.notice, "Current session");
            } else {
                assert!(rt.state.notice.contains("retry Collect"));
            }
        }
    }
    Ok(())
}

#[test]
fn dirty_close_supersedes_picker_and_blocks_new_collect_requests() -> anyhow::Result<()> {
    let (scratch, mut rt) = fixture()?;
    rt.state.song.ctl.set_tempo(143.)?;
    rt.update(start);
    settle(&mut rt);
    #[cfg(feature = "workspace-experimental")]
    {
        rt.click("wui-collect-choosedest");
        settle(&mut rt);
    }
    assert!(rt.file_dialog().is_some());
    rt.update(|s, tx| s.request(session::Transition::Close, tx));
    settle(&mut rt);
    rt.resolve_file_dialog(Some(scratch.0.clone())).unwrap();
    settle(&mut rt);
    rt.update(start);
    rt.update(start_path);
    settle(&mut rt);
    assert!(rt.file_dialog().is_none() && !rt.state.project_path.active());
    assert!(matches!(rt.state.prompt, Some(session::Transition::Close)));
    assert!(rt.state.song.ctl.undo_stack().is_dirty());
    assert!(!scratch.0.join("Song Collected").exists());
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn review_flow_collects_a_relocated_copy_without_replacing_the_session() -> anyhow::Result<()> {
    let (scratch, mut rt) = fixture_sized(1000., 760.)?;
    let bytes = include_bytes!("../../../../../examples/afterglow/break.wav");
    let inside_dir = scratch.0.join("inside");
    fs::create_dir(&inside_dir)?;
    let inside = inside_dir.join("Beat.wav");
    fs::write(&inside, bytes)?;
    let outside = Scratch(
        std::env::temp_dir().join(format!("collect-external-{}", rizz_core::ProjectId::new())),
    );
    fs::create_dir(&outside.0)?;
    let external = outside.0.join("Beat.wav");
    fs::write(&external, bytes)?;
    let track = rt.state.song.doc().tracks()[0].id();
    rt.state.song.ctl.import_audio(&inside, track, 0)?;
    rt.state.song.ctl.import_audio(&external, track, 7680)?;
    rt.state.song.ctl.add_drum_track()?;
    rt.state.song.reindex();
    let source = rt.state.song.ctl.source().to_owned();
    let source_bytes = fs::read(&source)?;
    let inside_bytes = fs::read(&inside)?;
    let external_bytes = fs::read(&external)?;
    let before_doc = rt.state.song.doc().clone();
    let revision = rt.state.song.ctl.document_revision();
    let undo = rt.state.song.ctl.undo_stack().undo_len();
    let inside_id = before_doc
        .media()
        .values()
        .find(|media| media.path_relative() == Some("inside/Beat.wav"))
        .expect("inside media")
        .id();
    let external_id = before_doc
        .media()
        .values()
        .find(|media| media.path_relative().is_none())
        .expect("external media")
        .id();
    let pending_id = before_doc.tracks()[1].clips()[0].media();
    let pending_path = PathBuf::from(before_doc.media()[&pending_id].path_absolute());
    assert!(!pending_path.exists());

    rt.update(start_path);
    settle(&mut rt);
    assert!(rt.state.collect.reviewing());
    let inside_state = element_text(&rt, &format!("wui-collect-item-{inside_id}-state"));
    assert!(inside_state.contains("present"), "state: {inside_state}");
    let inside_path = element_text(&rt, &format!("wui-collect-item-{inside_id}-path"));
    assert!(
        inside_path.contains("original or imported source"),
        "path line: {inside_path}"
    );
    let external_state = element_text(&rt, &format!("wui-collect-item-{external_id}-state"));
    assert!(
        external_state.contains("external on "),
        "state: {external_state}"
    );
    assert!(
        external_state.contains("copy required for portability"),
        "state: {external_state}"
    );
    let pending_state = element_text(&rt, &format!("wui-collect-item-{pending_id}-state"));
    assert!(
        pending_state.contains("pending print"),
        "state: {pending_state}"
    );
    assert!(
        pending_state.contains("not yet on disk"),
        "state: {pending_state}"
    );
    let pending_path_line = element_text(&rt, &format!("wui-collect-item-{pending_id}-path"));
    assert!(
        pending_path_line.contains("generated by drum rack print"),
        "path line: {pending_path_line}"
    );
    let dupes = element_text(&rt, "wui-collect-dupes");
    assert!(
        dupes.contains("duplicate basenames: Beat.wav"),
        "dupes: {dupes}"
    );
    assert!(dupes.contains("never merged"), "dupes: {dupes}");
    let flow = element_text(&rt, "wui-collect-flow");
    assert!(flow.contains("ready"), "flow: {flow}");
    assert!(flow.contains("separate copy"), "flow: {flow}");
    assert!(flow.contains("session stays open"), "flow: {flow}");
    assert!(rt.find("wui-collect-choosedest").is_some());
    assert!(rt.find("wui-collect-publish").is_none());
    assert!(rt.find("wui-collect-copyonly").is_none());
    // Review is read-only: neither the project, its history, nor media changed.
    assert!(std::sync::Arc::ptr_eq(rt.state.song.doc(), &before_doc));
    assert_eq!(rt.state.song.ctl.document_revision(), revision);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), undo);
    assert_eq!(fs::read(&source)?, source_bytes);
    assert_eq!(fs::read(&inside)?, inside_bytes);
    assert_eq!(fs::read(&external)?, external_bytes);
    assert!(!pending_path.exists());
    assert!(!scratch.0.join("Song Collected").exists());

    rt.click("wui-collect-choosedest");
    settle(&mut rt);
    assert!(rt.state.project_path.active());
    enter(&mut rt, &scratch.0);
    assert!(!rt.state.project_path.active());
    assert!(!rt.state.collect.reviewing());
    assert!(rt.state.notice.starts_with("Collected copy"));
    assert!(rt.state.notice.contains("Current session stays open"));
    assert!(rt.state.notice.contains("Song.rizz"));
    assert_eq!(rt.state.song.ctl.source(), source);
    assert_eq!(rt.state.song.ctl.document_revision(), revision);
    assert_eq!(fs::read(&source)?, source_bytes);
    assert_eq!(fs::read(&inside)?, inside_bytes);
    assert_eq!(fs::read(&external)?, external_bytes);
    let copy = scratch.0.join("Song Collected/Song.rizz");
    assert!(copy.is_file());
    let moved = scratch.0.join("Portable 曲");
    fs::rename(copy.parent().unwrap(), &moved)?;
    fs::remove_file(&inside)?;
    fs::remove_file(&external)?;
    let reopened = Controller::open_preserving(&moved.join("Song.rizz"), true)?;
    assert_eq!(reopened.source(), moved.join("Song.rizz").as_path());
    assert_eq!(reopened.project().media().len(), before_doc.media().len());
    for (id, media) in reopened.project().media() {
        assert!(media.path_relative().is_some());
        match rizz_persist::paths::resolve_verified_media(media, Some(reopened.source()))? {
            rizz_persist::paths::MediaLocation::Relative(path) => {
                assert_eq!(
                    rizz_persist::paths::hash_file(&path)?,
                    before_doc.media()[id].content_hash().as_str()
                );
                assert!(path.starts_with(moved.join("Song Media")));
            }
            other => panic!("relocated media did not resolve relatively: {other:?}"),
        }
    }
    assert!(reopened.native_audio(pending_id).is_some());
    // The collected copy is opened separately; the active production stays put.
    assert_eq!(rt.state.song.ctl.source(), source);
    assert!(std::sync::Arc::ptr_eq(rt.state.song.doc(), &before_doc));
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn review_blocks_unavailable_and_changed_media_and_allows_cancel() -> anyhow::Result<()> {
    let (scratch, mut rt) = fixture_sized(1000., 760.)?;
    let bytes = include_bytes!("../../../../../examples/afterglow/break.wav");
    let inside = scratch.0.join("Take.wav");
    fs::write(&inside, bytes)?;
    let track = rt.state.song.doc().tracks()[0].id();
    rt.state.song.ctl.import_audio(&inside, track, 0)?;
    rt.state.song.reindex();
    let source = rt.state.song.ctl.source().to_owned();
    let source_bytes = fs::read(&source)?;
    let doc = rt.state.song.doc().clone();
    let media = doc.media().values().next().unwrap().id();
    let revision = rt.state.song.ctl.document_revision();
    let undo = rt.state.song.ctl.undo_stack().undo_len();

    // Verified present, then cancelled without touching project or source.
    rt.update(start);
    settle(&mut rt);
    assert!(rt.state.collect.reviewing());
    assert!(element_text(&rt, &format!("wui-collect-item-{media}-state")).contains("present"));
    assert!(rt.find("wui-collect-choosedest").is_some());
    rt.key(KeyEvent::from(Key::Escape));
    settle(&mut rt);
    assert!(!rt.state.collect.reviewing());
    assert_eq!(fs::read(&source)?, source_bytes);
    assert_eq!(fs::read(&inside)?, bytes.as_slice());
    assert!(!scratch.0.join("Song Collected").exists());

    // Unavailable media blocks the chooser and collection.
    fs::remove_file(&inside)?;
    rt.update(start_path);
    settle(&mut rt);
    assert!(rt.state.collect.reviewing());
    let state = element_text(&rt, &format!("wui-collect-item-{media}-state"));
    assert!(state.contains("missing —"), "state: {state}");
    let flow = element_text(&rt, "wui-collect-flow");
    assert!(flow.contains("cannot collect"), "flow: {flow}");
    assert!(flow.contains("1 missing"), "flow: {flow}");
    assert!(rt.find("wui-collect-choosedest").is_none());
    let parent = scratch.0.join("out");
    fs::create_dir(&parent)?;
    let mut collected = true;
    rt.update(|s, _| collected = super::collect_into(s, &parent));
    assert!(!collected);
    assert!(rt.state.notice.contains("Collect failed"));
    assert_eq!(fs::read_dir(&parent)?.count(), 0);
    assert_eq!(fs::read(&source)?, source_bytes);

    // Restoring the bytes and refreshing re-verifies them as present.
    fs::write(&inside, bytes)?;
    rt.click("collect-review-refresh");
    settle(&mut rt);
    assert!(element_text(&rt, &format!("wui-collect-item-{media}-state")).contains("present"));
    assert!(rt.find("wui-collect-choosedest").is_some());

    // Changed bytes stay blocked and are explained, never substituted.
    fs::write(&inside, b"changed after import")?;
    rt.click("collect-review-refresh");
    settle(&mut rt);
    let state = element_text(&rt, &format!("wui-collect-item-{media}-state"));
    assert!(state.contains("changed since reference"), "state: {state}");
    assert!(state.contains("content hash differs"), "state: {state}");
    let flow = element_text(&rt, "wui-collect-flow");
    assert!(flow.contains("cannot collect"), "flow: {flow}");
    assert!(flow.contains("1 changed"), "flow: {flow}");
    assert!(rt.find("wui-collect-choosedest").is_none());
    rt.click("collect-review-cancel");
    settle(&mut rt);
    assert!(!rt.state.collect.reviewing());
    assert_eq!(fs::read(&inside)?, b"changed after import".as_slice());
    assert_eq!(fs::read(&source)?, source_bytes);
    assert_eq!(rt.state.song.ctl.document_revision(), revision);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), undo);
    assert!(!scratch.0.join("Song Collected").exists());
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn failed_collect_refreshes_a_stale_review_snapshot() -> anyhow::Result<()> {
    let (scratch, mut rt) = fixture_sized(1000., 760.)?;
    let bytes = include_bytes!("../../../../../examples/afterglow/break.wav");
    let inside = scratch.0.join("Take.wav");
    fs::write(&inside, bytes)?;
    let track = rt.state.song.doc().tracks()[0].id();
    rt.state.song.ctl.import_audio(&inside, track, 0)?;
    rt.state.song.reindex();
    let source = rt.state.song.ctl.source().to_owned();
    let source_bytes = fs::read(&source)?;
    let doc = rt.state.song.doc().clone();
    let media = doc.media().values().next().unwrap().id();
    let revision = rt.state.song.ctl.document_revision();
    let undo = rt.state.song.ctl.undo_stack().undo_len();
    let parent = scratch.0.join("out");
    fs::create_dir(&parent)?;

    rt.update(start_path);
    settle(&mut rt);
    assert!(rt.state.collect.reviewing());
    assert!(element_text(&rt, &format!("wui-collect-item-{media}-state")).contains("present"));
    assert!(rt.find("wui-collect-choosedest").is_some());

    // Change media after the review snapshot without refreshing it. The
    // collect attempt must fail and replace the stale "present" verdict.
    fs::write(&inside, b"changed after review")?;
    let mut collected = true;
    rt.update(|s, _| collected = super::collect_into(s, &parent));
    rt.frame(0.016);
    assert!(!collected);
    assert!(rt.state.notice.starts_with("Collect failed"));
    assert!(rt.state.collect.reviewing());
    let error = element_text(&rt, "collect-review-error");
    assert!(
        error.contains("Last collect attempt failed"),
        "error: {error}"
    );
    assert!(error.contains("content hash mismatch"), "error: {error}");
    let state = element_text(&rt, &format!("wui-collect-item-{media}-state"));
    assert!(state.contains("changed since reference"), "state: {state}");
    assert!(state.contains("content hash differs"), "state: {state}");
    assert!(!state.contains("present"), "state: {state}");
    let flow = element_text(&rt, "wui-collect-flow");
    assert!(flow.contains("cannot collect"), "flow: {flow}");
    assert!(flow.contains("1 changed"), "flow: {flow}");
    assert!(rt.find("wui-collect-choosedest").is_none());
    assert!(rt.find("collect-review-refresh").is_some());
    assert!(rt.find("collect-review-cancel").is_some());
    assert_eq!(fs::read_dir(&parent)?.count(), 0);
    assert_eq!(fs::read(&source)?, source_bytes);
    assert_eq!(fs::read(&inside)?, b"changed after review".as_slice());
    assert!(std::sync::Arc::ptr_eq(rt.state.song.doc(), &doc));
    assert_eq!(rt.state.song.ctl.document_revision(), revision);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), undo);

    // Refresh clears the old attempt notice while honestly keeping the new
    // changed verdict.
    rt.click("collect-review-refresh");
    settle(&mut rt);
    assert_eq!(element_text(&rt, "collect-review-error"), "");
    let state = element_text(&rt, &format!("wui-collect-item-{media}-state"));
    assert!(state.contains("changed since reference"), "state: {state}");
    assert!(rt.find("collect-review-cancel").is_some());
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn stale_review_refuses_chooser_and_requires_refresh() -> anyhow::Result<()> {
    let (_scratch, mut rt) = fixture()?;
    rt.update(start_path);
    settle(&mut rt);
    assert!(rt.state.collect.reviewing());
    assert!(rt.find("wui-collect-choosedest").is_some());
    rt.state.song.ctl.set_tempo(143.)?;
    rt.state.song.reindex();
    rt.invalidate();
    settle(&mut rt);
    let flow = element_text(&rt, "wui-collect-flow");
    assert!(
        flow.contains("project changed since this review"),
        "flow: {flow}"
    );
    assert!(rt.find("wui-collect-choosedest").is_none());

    rt.update(|s, tx| {
        let session = s.session_id.as_uuid().as_u64_pair().0;
        let revision = s.song.ctl.document_revision();
        s.portability_intent_tx(
            PortabilityAction::ChooseDestination {
                key: "collect".into(),
                session,
                revision,
            },
            tx,
        );
    });
    settle(&mut rt);
    assert!(
        rt.state
            .notice
            .contains("Project changed while reviewing media"),
        "notice: {}",
        rt.state.notice
    );
    assert!(rt.file_dialog().is_none() && !rt.state.project_path.active());

    rt.click("collect-review-refresh");
    settle(&mut rt);
    assert!(rt.find("wui-collect-choosedest").is_some());
    rt.update(|_, tx| tx.focus("wui-collect-choosedest", true));
    rt.frame(0.016);
    rt.key(KeyEvent::from(Key::Enter));
    settle(&mut rt);
    assert!(rt.state.project_path.active());
    rt.key(KeyEvent::from(Key::Escape));
    settle(&mut rt);
    assert!(!rt.state.project_path.active());
    assert!(rt.state.collect.reviewing());
    rt.key(KeyEvent::from(Key::Escape));
    settle(&mut rt);
    assert!(!rt.state.collect.reviewing());
    Ok(())
}
