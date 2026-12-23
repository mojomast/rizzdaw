//! Pattern and Forge share the real Studio session and controller history.
use super::*;
use crate::{Controller, Score, pattern_panel};
use rune::{Cx, Env, Runtime};
use serde_json::json;

const PREVIEW: &str = "wui-pattern-rhythm-preview";
const COMMIT: &str = "wui-pattern-rhythm-commit";

fn session(folder: &rizzdaw_cli::Staging) -> anyhow::Result<(Studio, Target)> {
    let path = Controller::create(&folder.path().join("Pattern.rizz"))?;
    let mut song = Score::load(&path, true)?;
    let id = song.ctl.add_forge_track("Gold Finch")?;
    song.reindex();
    let mut s = Studio::new(song);
    s.select_track(
        s.song
            .doc()
            .tracks()
            .iter()
            .position(|t| t.id() == id)
            .unwrap(),
    );
    crate::forge::open_first_editor(&mut s);
    crate::forge::stop_audition(&mut s);
    let target = s.forge.editor.as_ref().unwrap().draft.target();
    assert_eq!(target.track, id);
    pattern_panel::sync(&mut s);
    Ok((s, target))
}

fn mounted(folder: &rizzdaw_cli::Staging) -> anyhow::Result<(Runtime<Studio>, Target)> {
    let (s, target) = session(folder)?;
    let mut rt = Runtime::new(
        s,
        |s: &Studio, cx: &mut Cx<Studio>| {
            col()
                .size(960., 800.)
                .child(pattern_panel::view(s, cx, 960., 320.))
                .child(crate::forge::view(s, 960., 480.))
        },
        (960., 800.),
        Env::new(true, 1.),
    );
    rt.frame(0.016);
    Ok((rt, target))
}

fn status(rt: &Runtime<Studio>) -> String {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some("pattern-status"))
        .unwrap()
        .text
        .unwrap()
}

// This fixture mounts just the two editors. Run the same readiness poll as
// visible Compose before interacting with a previously blocked Commit.
fn resume_take(rt: &mut Runtime<Studio>) {
    assert!(rt.find("wui-pattern-rhythm-commit-block-reason").is_some());
    rt.update(|s, _| assert!(pattern_panel::sync(s)));
    rt.frame(0.016);
    assert!(rt.find(COMMIT).is_some());
    assert!(rt.find("wui-pattern-rhythm-commit-label").is_some());
}

#[test]
fn busy_controller_preserves_take_and_rebased_apply_for_retry() -> anyhow::Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let (mut rt, target) = mounted(&folder)?;
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    rt.update(|s, _| edit(s, target, |d| d.set("filter1.cutoff", json!(0.38125))));
    let request = rt
        .state
        .forge
        .editor
        .as_ref()
        .unwrap()
        .draft
        .request()
        .unwrap();
    rt.click(PREVIEW);
    rt.state.song.ctl.begin_gesture("Unrelated control");
    rt.click(COMMIT);
    assert!(status(&rt).contains("Finish pending edits"));
    assert!(Arc::ptr_eq(rt.state.song.doc(), &before));
    assert!(rt.state.song.ctl.undo_stack().in_gesture());
    rt.state.song.ctl.end_gesture();
    // Retry the same displayed take without regenerating it.
    resume_take(&mut rt);
    rt.click(COMMIT);
    assert_eq!(
        rt.state.song.ctl.undo_stack().undo_len(),
        depth + 1,
        "{}",
        status(&rt)
    );
    let midi = rt.state.song.doc().clone();
    rt.state.song.ctl.begin_gesture("Another control");
    rt.click("forge-apply");
    assert!(rt.state.notice.contains("Finish the current edit"));
    assert!(Arc::ptr_eq(rt.state.song.doc(), &midi));
    let e = rt.state.forge.editor.as_ref().unwrap();
    assert!(e.current(&rt.state) && !e.submitted);
    assert_eq!(e.draft.request().as_ref(), Some(&request));
    rt.state.song.ctl.end_gesture();
    rt.click("forge-apply");
    assert!(rt.state.forge.editor.is_none(), "{}", rt.state.notice);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 2);
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(rt.state.song.doc(), &midi));
    Ok(())
}

#[test]
fn stale_scalar_release_cannot_restore_over_newer_edit_or_consume_take() -> anyhow::Result<()> {
    use crate::forge::controls::ScalarCapture;
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let (mut rt, target) = mounted(&folder)?;
    let before = rt.state.song.doc().clone();
    rt.click(PREVIEW);
    rt.update(|s, _| {
        let draft = &s.forge.editor.as_ref().unwrap().draft;
        s.forge.controls.transaction = Some(ScalarCapture::begin(draft, "filter1.cutoff").unwrap());
        edit(s, target, |d| d.set("filter1.cutoff", json!(0.38125)));
    });
    let request = rt
        .state
        .forge
        .editor
        .as_ref()
        .unwrap()
        .draft
        .request()
        .unwrap();
    rt.click(COMMIT);
    assert!(status(&rt).contains("Finish the Forge control"));
    assert!(Arc::ptr_eq(rt.state.song.doc(), &before));
    // Same cancellation path as a captured knob's cancelled pointer-up.
    let transaction = rt.state.forge.controls.transaction.take().unwrap();
    edit(&mut rt.state, target, |d| transaction.finish(d, true));
    assert!(rt.state.notice.contains("Stale Forge scalar"));
    resume_take(&mut rt);
    rt.click(COMMIT);
    assert!(!Arc::ptr_eq(rt.state.song.doc(), &before));
    let e = rt.state.forge.editor.as_ref().unwrap();
    assert!(e.writable(&rt.state, target));
    assert_eq!(e.draft.request().as_ref(), Some(&request));
    Ok(())
}

#[test]
fn binding_refuses_one_revision_real_slot_patch_conflict() -> anyhow::Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let (mut s, target) = session(&folder)?;
    edit(&mut s, target, |d| d.set("filter1.cutoff", json!(0.38125)));
    let request = s.forge.editor.as_ref().unwrap().draft.request().unwrap();
    let binding = prepare_pattern(&s).unwrap().unwrap();
    let original = s.song.doc().clone();
    // A real preset replacement passes the +1 revision, owner, enabled and
    // slot-ID checks. Only comparison of the actual slot catches the swap.
    s.song.ctl.assign_live_preset(target.track, "Ballast")?;
    let changed = s.song.doc().clone();
    let slot = changed
        .track(target.track)
        .unwrap()
        .native_instrument()
        .unwrap();
    assert!(slot.enabled && slot.id == target.slot);
    assert_eq!(s.song.ctl.document_revision(), target.revision + 1);
    assert_ne!(
        Some(slot),
        original.track(target.track).unwrap().native_instrument()
    );
    assert!(!binding.finish(&mut s));
    apply(&mut s, target);
    assert!(Arc::ptr_eq(s.song.doc(), &changed));
    let e = s.forge.editor.as_ref().unwrap();
    assert!(!e.current(&s));
    assert_eq!(e.draft.request().as_ref(), Some(&request));
    Ok(())
}

#[test]
fn compose_escape_and_track_addition_leave_rebased_patch_intact_until_cancel() -> anyhow::Result<()>
{
    use crate::{
        layout::BottomTab,
        tracks::{self, Create},
        workspace, workspace_ui,
    };
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let (mut s, target) = session(&folder)?;
    s.layout = Default::default();
    s.layout.bottom_tab = BottomTab::Editor;
    s.layout.bottom_open = true;
    s.layout.float_editor = false;
    s.layout.bottom_height_editor = 460.;
    s.switch(crate::Page::Arrange);
    workspace::open(&mut s);
    workspace_ui::Host::emit(
        &mut s,
        workspace_ui::Intent::ActivateTab {
            tab: workspace::Panel::Pattern.key().into(),
        },
    );
    assert!(workspace::mounted(&s, workspace::Panel::Pattern));
    edit(&mut s, target, |d| d.set("filter1.cutoff", json!(0.38125)));
    let request = s.forge.editor.as_ref().unwrap().draft.request().unwrap();
    let depth = s.song.ctl.undo_stack().undo_len();
    let mut rt = Runtime::new(s, crate::view, (1920., 1080.), Env::new(true, 1.));
    rt.frame(0.);
    rt.click(PREVIEW);
    rt.click(COMMIT);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    let midi = rt.state.song.doc().clone();
    let selection = (rt.state.track, rt.state.clip);
    rt.state.forge.controls.entry = Some(("filter1.cutoff", Default::default()));
    let escape = rune::KeyEvent::from(rune::Key::Escape);
    rt.key(escape.clone());
    rt.key_up(escape);
    rt.frame(0.016);
    let s = &mut rt.state;
    assert!(s.forge.controls.entry.is_none());
    for kind in [Create::Audio, Create::Forge, Create::Drums, Create::Strings] {
        tracks::create(s, kind);
        assert!(s.notice.contains("Forge"));
        assert!(workspace::mounted(s, workspace::Panel::Pattern));
        assert!(Arc::ptr_eq(s.song.doc(), &midi));
        assert_eq!((s.track, s.clip), selection);
        let e = s.forge.editor.as_ref().unwrap();
        assert!(e.writable(s, target));
        assert_eq!(e.draft.request().as_ref(), Some(&request));
    }
    cancel(s, target);
    assert!(Arc::ptr_eq(s.song.doc(), &midi));
    tracks::create(s, Create::Audio);
    assert_eq!(s.song.doc().tracks().len(), midi.tracks().len() + 1);
    assert_eq!(s.song.ctl.undo_stack().undo_len(), depth + 2);
    assert!(s.song.ctl.undo()?);
    assert!(Arc::ptr_eq(s.song.doc(), &midi));
    Ok(())
}

#[test]
fn undo_redo_of_pattern_does_not_reauthorize_a_dirty_rebased_draft() -> anyhow::Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let (mut rt, target) = mounted(&folder)?;
    let before = rt.state.song.doc().clone();
    rt.update(|s, _| edit(s, target, |d| d.set("filter1.cutoff", json!(0.38125))));
    rt.click(PREVIEW);
    rt.click(COMMIT);
    let s = &mut rt.state;
    let midi = s.song.doc().clone();
    assert!(!Arc::ptr_eq(&before, &midi));
    let request = s.forge.editor.as_ref().unwrap().draft.request().unwrap();
    for snapshot in [&before, &midi] {
        if Arc::ptr_eq(snapshot, &before) {
            assert!(s.song.ctl.undo()?);
        } else {
            assert!(s.song.ctl.redo()?);
        }
        let depth = s.song.ctl.undo_stack().undo_len();
        assert!(prepare_pattern(s).is_err());
        edit(s, target, |d| d.set("filter1.cutoff", json!(0.7)));
        apply(s, target);
        assert!(Arc::ptr_eq(s.song.doc(), snapshot));
        assert_eq!(s.song.ctl.undo_stack().undo_len(), depth);
        let e = s.forge.editor.as_ref().unwrap();
        assert!(!e.current(s));
        assert_eq!(e.draft.request().as_ref(), Some(&request));
    }
    Ok(())
}

#[test]
fn dirty_patch_survives_starter_and_append_then_applies_as_a_separate_undo_step()
-> anyhow::Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let (mut rt, target) = mounted(&folder)?;
    let initial = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    rt.click(PREVIEW);
    // The patch may change locally *after* preview without changing the MIDI.
    rt.update(|s, _| edit(s, target, |d| d.set("filter1.cutoff", json!(0.38125))));
    let request = rt
        .state
        .forge
        .editor
        .as_ref()
        .unwrap()
        .draft
        .request()
        .unwrap();
    for take in 1..=2 {
        if take == 2 {
            rt.click(PREVIEW);
        }
        rt.click(COMMIT);
        let s = &rt.state;
        assert_eq!(
            s.song.ctl.undo_stack().undo_len(),
            depth + take,
            "{}",
            status(&rt)
        );
        let editor = s.forge.editor.as_ref().unwrap();
        assert!(editor.writable(s, target));
        assert!(!editor.audition.enabled());
        assert_eq!(editor.draft.request().as_ref(), Some(&request));
        let owner = s.song.doc().track(target.track).unwrap();
        assert_eq!(
            owner.native_instrument(),
            initial.track(target.track).unwrap().native_instrument()
        );
        assert_eq!(
            Controller::midi_grid(&owner.clips()[s.clip])?.notes.len(),
            3
        );
    }
    let midi = rt.state.song.doc().clone();
    rt.click("forge-apply");
    let s = &mut rt.state;
    assert!(s.forge.editor.is_none(), "{}", s.notice);
    let owner = s.song.doc().track(target.track).unwrap();
    let patch: serde_json::Value =
        serde_json::from_str(&owner.native_instrument().unwrap().patch_json)?;
    assert_eq!(patch["set"]["filter1.cutoff"], json!(0.38125));
    assert_eq!(owner.clips(), midi.track(target.track).unwrap().clips());
    assert_eq!(s.song.ctl.undo_stack().undo_len(), depth + 3);
    assert!(s.song.ctl.undo()?);
    assert!(Arc::ptr_eq(s.song.doc(), &midi));
    assert!(s.song.ctl.undo()?);
    assert!(s.song.ctl.undo()?);
    assert!(Arc::ptr_eq(s.song.doc(), &initial));
    Ok(())
}

#[test]
fn unfinished_control_blocks_before_consuming_preview_then_retries_cleanly() -> anyhow::Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let (mut rt, target) = mounted(&folder)?;
    let before = rt.state.song.doc().clone();
    rt.click(PREVIEW);
    rt.state.forge.controls.entry = Some(("filter1.cutoff", Default::default()));
    rt.click(COMMIT);
    assert!(Arc::ptr_eq(rt.state.song.doc(), &before));
    assert!(status(&rt).contains("Finish the Forge control"));
    assert!(rt.state.forge.controls.entry.take().is_some());
    resume_take(&mut rt);
    rt.click(COMMIT);
    assert!(!Arc::ptr_eq(rt.state.song.doc(), &before));
    let e = rt.state.forge.editor.as_ref().unwrap();
    assert!(e.writable(&rt.state, target));
    assert!(!e.dirty());
    Ok(())
}

#[test]
fn another_tracks_take_preserves_the_patch_owner_but_does_not_authorize_later_edits()
-> anyhow::Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let (mut rt, target) = mounted(&folder)?;
    let other = rt.state.song.doc().tracks()[0].id();
    assert_ne!(other, target.track);
    rt.update(|s, _| {
        edit(s, target, |d| d.set("filter1.cutoff", json!(0.38125)));
        s.select_track(0);
        pattern_panel::sync(s);
    });
    let before = rt.state.song.doc().clone();
    rt.click(PREVIEW);
    rt.click(COMMIT);
    let s = &mut rt.state;
    assert_eq!(
        s.song.doc().track(other).unwrap().clips().len(),
        before.track(other).unwrap().clips().len() + 1
    );
    assert!(Arc::ptr_eq(
        s.song.doc().track(target.track).unwrap(),
        before.track(target.track).unwrap()
    ));
    assert!(s.forge.editor.as_ref().unwrap().writable(s, target));
    s.song.ctl.rename_track(other, "Separate edit")?;
    let renamed = s.song.doc().clone();
    apply(s, target);
    assert!(Arc::ptr_eq(s.song.doc(), &renamed));
    let editor = s.forge.editor.as_ref().unwrap();
    assert!(!editor.current(s));
    assert!(editor.dirty());
    Ok(())
}

#[test]
fn replaced_patch_blocks_dirty_commit_even_after_undo_restores_the_snapshot() -> anyhow::Result<()>
{
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let (mut rt, target) = mounted(&folder)?;
    let initial = rt.state.song.doc().clone();
    edit(&mut rt.state, target, |d| {
        d.set("filter1.cutoff", json!(0.38125))
    });
    let request = rt
        .state
        .forge
        .editor
        .as_ref()
        .unwrap()
        .draft
        .request()
        .unwrap();
    rt.state
        .song
        .ctl
        .assign_live_preset(target.track, "Ballast")?;
    for restored in [false, true] {
        if restored {
            assert!(rt.state.song.ctl.undo()?);
            assert!(Arc::ptr_eq(rt.state.song.doc(), &initial));
        }
        rt.update(|s, _| {
            pattern_panel::sync(s);
        });
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        rt.click(PREVIEW);
        rt.frame(0.016);
        assert!(rt.find("wui-pattern-rhythm-commit-block-reason").is_some());
        assert!(rt.find(COMMIT).is_some());
        rt.update(|_, tx| tx.focus(COMMIT, true));
        rt.frame(0.016);
        let enter = rune::KeyEvent::from(rune::Key::Enter);
        rt.key(enter.clone());
        rt.key_up(enter);
        rt.frame(0.016);
        assert!(status(&rt).contains("Forge source changed"));
        apply(&mut rt.state, target);
        assert!(Arc::ptr_eq(rt.state.song.doc(), &before));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        let editor = rt.state.forge.editor.as_ref().unwrap();
        assert!(!editor.current(&rt.state));
        assert_eq!(editor.draft.request().as_ref(), Some(&request));
    }
    Ok(())
}
