use super::*;
use crate::{Controller, Score};
use rizz_core::{BuiltinKind, edit::DeviceTarget};
use rizzdaw_rune::controller::export::{WavDepth, WavRange};
use rune::{Env, Key, KeyEvent, Runtime};
use std::{path::Path, time::Instant};

fn score_key(rt: &mut Runtime<Studio>, key: Key) {
    let event = KeyEvent::from(key);
    rt.key(event.clone());
    rt.key_up(event);
    rt.frame(0.016);
}

#[test]
fn strings_emit_batch_rejects_invalid_tails_without_committing_the_prefix() -> anyhow::Result<()> {
    use ui::Host;

    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = Controller::create(&dir.path().join("Atomic.rizz"))?;
    let mut s = Studio::new(Score::load(&path, true)?);
    s.switch(Page::Tracks);
    add(&mut s);
    s.switch(Page::Notes);
    sync(&mut s);
    let instance = s.manifold().editor.as_ref().unwrap().instance;
    let (track, part) = selected(&s).unwrap();
    let before = s.song.doc().clone();
    let revision = s.song.ctl.document_revision();
    let undo = s.song.ctl.undo_stack().undo_len();
    let redo = s.song.ctl.undo_stack().redo_len();
    let mut expected = part.base();
    expected.decay = if expected.decay == 5.0 { 4.0 } else { 5.0 };
    expected.brightness = if expected.brightness == 0.38 {
        0.62
    } else {
        0.38
    };
    let set = |instance, key, value| ui::Intent::SetParam {
        instance,
        key,
        value,
    };
    let valid = || {
        vec![
            set(instance, "decay", expected.decay),
            set(instance, "brightness", expected.brightness),
        ]
    };
    for tail in [
        set(instance, "unknown", 0.5),
        set(ui::InstanceId(instance.0.wrapping_add(1)), "level", 0.5),
    ] {
        let mut batch = valid();
        batch.push(tail);
        s.emit_batch(batch);
        assert!(std::sync::Arc::ptr_eq(&before, s.song.doc()));
        assert_eq!(s.song.ctl.document_revision(), revision);
        assert_eq!(s.song.ctl.undo_stack().undo_len(), undo);
        assert_eq!(s.song.ctl.undo_stack().redo_len(), redo);
        assert_eq!(selected(&s).unwrap().1.base(), part.base());
    }

    // Reuse the same binding without reopening or refreshing the editor.
    s.emit_batch(valid());
    let (id, edited) = selected(&s).unwrap();
    assert_eq!((id, edited.instance()), (track, part.instance()));
    assert_eq!(edited.base(), expected);
    assert_ne!(s.song.ctl.document_revision(), revision);
    assert_eq!(s.song.ctl.undo_stack().undo_len(), undo + 1);
    assert!(s.song.ctl.undo()?);
    assert_eq!(selected(&s).unwrap().1.base(), part.base());
    Ok(())
}

#[test]
fn another_strings_track_cannot_replace_a_draft_or_inherit_its_apply() -> anyhow::Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = Controller::create(&dir.path().join("Owners.rizz"))?;
    let mut s = Studio::new(Score::load(&path, true)?);
    s.switch(Page::Tracks);
    add(&mut s);
    let first = s.track;
    let (first_id, first_part) = selected(&s).unwrap();
    add(&mut s);
    let second = s.track;
    assert_ne!(first, second);
    let mut rt = Runtime::new(s, crate::view, (1920., 1080.), Env::new(true, 1.));
    rt.frame(0.);
    for key in ["part-tone", "manifold-preset-1"] {
        rt.click(key);
        rt.frame(0.016);
    }
    assert!(draft_pending(&rt.state));
    let binding = rt.state.native.bound;
    let before = rt.state.song.doc().clone();
    rt.update(|s, _| {
        s.switch(Page::Tracks);
        s.select_track(first);
        open_editor(s);
    });
    rt.frame(0.016);
    assert!(draft_pending(&rt.state));
    assert_eq!(rt.state.native.bound, binding);
    assert!(rt.find("manifold-btn-Apply").is_none());
    rt.click("part-tone");
    rt.frame(0.016);
    assert_eq!(rt.state.track, second);
    assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
    rt.click("manifold-btn-Apply");
    rt.frame(0.016);
    assert!(!draft_pending(&rt.state));
    assert_eq!(selected(&rt.state).unwrap().0, before.tracks()[second].id());
    assert!(!std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(
        inspect(rt.state.song.doc(), first_id, true)?,
        Source::Native(first_part)
    );
    Ok(())
}

#[test]
fn missing_strings_owner_still_offers_explicit_discard() -> anyhow::Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = Controller::create(&dir.path().join("Orphan.rizz"))?;
    let mut s = Studio::new(Score::load(&path, true)?);
    s.switch(Page::Tracks);
    add(&mut s);
    let mut rt = Runtime::new(s, crate::view, (1920., 1080.), Env::new(true, 1.));
    rt.frame(0.);
    for key in ["part-tone", "manifold-preset-1"] {
        rt.click(key);
        rt.frame(0.016);
    }
    assert!(draft_pending(&rt.state));
    // Simulate an owner disappearing outside the Studio history commands.
    rt.update(|s, _| {
        s.run(|ctl| ctl.undo().map(drop));
        s.run(|ctl| ctl.set_tempo(131.));
        reveal_draft(s);
    });
    rt.frame(0.016);
    let before = rt.state.song.doc().clone();
    assert!(draft_pending(&rt.state));
    assert!(rt.find("part-discard-unavailable").is_some());
    rt.click("part-discard-unavailable");
    rt.frame(0.016);
    assert!(!draft_pending(&rt.state));
    assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[test]
fn strings_score_roves_one_stop_and_activates_notes_and_lanes() -> anyhow::Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = Controller::create(&dir.path().join("Steps.rizz"))?;
    let mut s = Studio::new(Score::load(&path, true)?);
    s.switch(Page::Tracks);
    add(&mut s);
    let mut rt = Runtime::new(s, crate::view, (1920., 1080.), Env::new(true, 1.));
    rt.frame(0.016);
    let elements = rt.elements();
    let mut cells = elements.iter().filter(|e| {
        e.role == "gridcell" && e.key.as_deref().is_some_and(|k| k.starts_with("part-"))
    });
    assert_eq!(cells.clone().count(), 240);
    assert!(cells.all(|e| !e.focusable));
    assert!(
        elements
            .iter()
            .any(|e| e.key.as_deref() == Some("part-score") && e.focusable)
    );
    let description = |rt: &Runtime<Studio>, key: &str| {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap()
            .label
            .clone()
            .unwrap()
    };
    assert!(description(&rt, "part-0-0").contains("C5, step 1, empty"));
    let before = rt.state.song.doc().clone();
    rt.update(|_, tx| tx.focus("part-score", true));
    rt.frame(0.016);
    for key in [Key::Left, Key::Up, Key::Right, Key::Down] {
        score_key(&mut rt, key);
    }
    assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
    score_key(&mut rt, Key::Enter);
    let score = selected(&rt.state).unwrap().1;
    assert_eq!(score.notes().len(), 1);
    assert_eq!((score.notes()[0].key, score.notes()[0].start), (71, 240));
    assert!(description(&rt, "part-1-1").contains("B4, step 2, note on"));
    assert_eq!(rt.presented_focus_key(), Some("part-score"));
    score_key(&mut rt, Key::Enter);
    assert!(selected(&rt.state).unwrap().1.notes().is_empty());
    rt.click("part-12-3");
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("part-score"));
    score_key(&mut rt, Key::Down);
    score_key(&mut rt, Key::Enter);
    let score = selected(&rt.state).unwrap().1;
    assert_eq!(score.notes()[0].key, 60);
    assert_eq!(score.lanes().brightness[0].tick, 720);
    assert!(description(&rt, "part-13-3").contains("Brightness, step 4, value 0.12"));
    rt.click("part-tone");
    rt.frame(0.016);
    rt.click("manifold-preset-1");
    rt.frame(0.016);
    assert!(draft_pending(&rt.state));
    rt.click("part-grid");
    rt.frame(0.016);
    rt.update(|_, tx| tx.focus("part-score", true));
    rt.frame(0.016);
    score_key(&mut rt, Key::Enter);
    assert_eq!(selected(&rt.state).unwrap().1, score);
    assert!(draft_pending(&rt.state));
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn strings_split_fits_every_step_and_expands_the_same_score() -> anyhow::Result<()> {
    use crate::{layout::BottomTab, tracks, workspace};
    for (size, rows) in [
        ((1024., 576.), 5),
        ((1280., 720.), 9),
        ((1366., 768.), 10),
        ((1440., 900.), 13),
        ((1920., 1080.), 13),
        ((2560., 1600.), 15),
    ] {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = Controller::create(&dir.path().join("Score.rizz"))?;
        let mut s = Studio::new(Score::load(&path, true)?);
        s.ui_zoom = 1.;
        s.switch(Page::Arrange);
        s.layout.bottom_open = true;
        s.layout.bottom_tab = BottomTab::Editor;
        s.layout.float_editor = false;
        // Exercise the fitted split at the dock's height limit for each window.
        s.layout.set_bottom_tab_height(BottomTab::Editor, 740.);
        workspace::open(&mut s);
        tracks::create(&mut s, tracks::Create::Strings);
        let mut rt = Runtime::new(s, crate::view, size, Env::new(true, 1.));
        rt.frame(0.);
        rt.settle_all();
        let elements = rt.elements();
        let element = |key: &str| {
            elements
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("missing {key} at {size:?}"))
        };
        assert!(element("strings-print").disabled);
        assert_eq!(
            element("strings-print-reason").text.as_deref(),
            Some("Add notes before printing")
        );
        assert!(
            !elements
                .iter()
                .any(|e| e.key.as_deref() == Some("part-print"))
        );
        assert_eq!(
            element("part-score-hint").text.as_deref(),
            Some(if rows < 15 {
                "C4–C5 · Scroll for more"
            } else {
                "C4–C5 · 16 steps"
            })
        );
        for i in 0..15 {
            for j in 0..16 {
                let cell = element(&format!("part-{i}-{j}"));
                if i < rows {
                    assert!(cell.visible[2] >= cell.rect[2] - 0.5, "{i},{j} at {size:?}");
                    assert!(cell.visible[3] >= cell.rect[3] - 0.5, "{i},{j} at {size:?}");
                } else {
                    assert!(cell.visible[3] < 0.5, "partial row {i} at {size:?}");
                }
            }
        }
        let [x, y, w, h] = rt.presented("compose-pane-forge").unwrap().0;
        for key in [
            "part-score-hint",
            "part-score-viewport",
            "part-expand",
            "part-pluck",
            "part-bow",
            "part-0-0",
            "part-0-15",
        ] {
            let [l, t, a, b] = rt
                .presented(key)
                .unwrap_or_else(|| panic!("{key} at {size:?}"))
                .0;
            assert!(
                l >= x && l + a <= (x + w).min(size.0) && t >= y && t + b <= (y + h).min(size.1),
                "{key} {l},{t} {a}×{b} outside {x},{y} {w}×{h} at {size:?}"
            );
        }
        rt.click("part-0-15");
        rt.update(|s, _| {
            workspace_sync(s);
        });
        rt.frame(0.016);
        assert_eq!(selected(&rt.state).unwrap().1.notes().len(), 1);
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("strings-print") && !e.disabled)
        );
        assert!(rt.find("strings-print-reason").is_none());
        assert!(rt.find("part-print").is_none());
        let before = rt.state.song.doc().clone();
        for _ in 0..14 {
            score_key(&mut rt, Key::Down);
        }
        rt.settle_all();
        let last = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("part-14-15"))
            .unwrap();
        assert!(last.visible[3] >= last.rect[3] - 0.5, "Decay at {size:?}");
        rt.click("part-expand");
        rt.frame(0.016);
        assert!(workspace::maximized(&rt.state));
        assert!(workspace::mounted(&rt.state, workspace::Panel::Notes));
        assert!(rt.find("part-score").is_some());
        assert!(rt.find("part-print").is_some());
        assert!(rt.find("part-score-hint").is_none());
        assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
    }
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn compose_piano_roll_edits_the_new_strings_score_without_a_synth_clip() -> anyhow::Result<()> {
    use crate::{layout::BottomTab, tracks, workspace};
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = Controller::create(&dir.path().join("Blank.rizz"))?;
    let mut s = Studio::new(Score::load(&path, true)?);
    s.switch(Page::Arrange);
    s.layout.bottom_open = true;
    s.layout.bottom_tab = BottomTab::Editor;
    s.layout.float_editor = false;
    workspace::open(&mut s);
    tracks::create(&mut s, tracks::Create::Strings);
    assert!(workspace::mounted(&s, workspace::Panel::Strings));
    let (id, initial) = selected(&s).unwrap();
    let depth = s.song.ctl.undo_stack().undo_len();
    s.switch(Page::Notes);
    assert!(workspace::mounted(&s, workspace::Panel::Notes));
    let mut rt = Runtime::new(s, crate::view, (1920., 1080.), Env::new(true, 1.));
    rt.frame(0.016);
    assert!(rt.find("notes-new").is_none());
    assert!(rt.find("part-restore").is_none());
    rt.click("part-keys");
    rt.frame(0.016);
    let key = KeyEvent::from(Key::Text("k".into()));
    rt.update(|s, tx| {
        assert!(crate::studio_key_capture(s, &key, tx));
        assert!(crate::typing::up(s, &key, tx));
    });
    rt.click("part-0-0");
    rt.frame(0.016);
    let (_, part) = selected(&rt.state).unwrap();
    assert_eq!(part.instance(), initial.instance());
    assert_eq!(part.notes().len(), 1, "{}", rt.state.notice);
    assert_eq!(part.notes()[0].key, 72);
    assert!(!part.has_backing());
    assert!(rt.state.song.doc().track(id).unwrap().clips().is_empty());
    assert!(rt.state.song.doc().media().is_empty());
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    rt.click("part-print");
    assert!(rt.state.native.job.is_some(), "{}", rt.state.notice);
    let until = Instant::now() + Duration::from_secs(15);
    while rt.state.native.job.is_some() && Instant::now() < until {
        rt.update(|s, tx| {
            poll(s, tx);
        });
        std::thread::sleep(Duration::from_millis(4));
    }
    rt.frame(0.016);
    assert!(
        selected(&rt.state).unwrap().1.has_backing(),
        "{}",
        rt.state.notice
    );
    assert!(rt.find("part-keys").is_none());
    assert!(rt.find("part-bow").is_none());
    rt.click("part-restore");
    rt.frame(0.016);
    assert!(rt.find("part-keys").is_some());
    assert_eq!(selected(&rt.state).unwrap().1, part);
    Ok(())
}

#[test]
fn unrelated_midi_on_strings_offers_explicit_separation_not_restore() -> anyhow::Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = Controller::create(&dir.path().join("Occupied.rizz"))?;
    let mut s = Studio::new(Score::load(&path, true)?);
    let audio = s.song.doc().tracks()[0].id();
    s.switch(Page::Tracks);
    add(&mut s);
    let (id, part) = selected(&s).unwrap();
    // Recreate a legacy generic starter via an ordinary arrangement move.
    s.run(|ctl| {
        let clip = ctl.append_midi(audio)?;
        ctl.move_clip_to(clip, 0, Some(id))
    });
    let mixed = s.song.doc().clone();
    let revision = s.song.ctl.document_revision();
    let lane = s.track;
    let clip = mixed.track(id).unwrap().clips()[0].clone();
    let mut rt = Runtime::new(s, crate::view, (1280., 800.), Env::new(true, 1.));
    rt.frame(0.016);
    assert!(rt.find("part-restore").is_none());
    assert!(std::sync::Arc::ptr_eq(&mixed, rt.state.song.doc()));
    rt.click("part-separate-midi");
    rt.frame(0.016);
    assert_eq!(selected(&rt.state), Some((id, part.clone())));
    assert_eq!(
        rt.state.song.doc().tracks().last().unwrap().clips()[0],
        clip
    );
    let repaired = rt.state.song.doc().clone();
    // Use the Studio shortcut dispatcher, without manually reselecting the
    // instrument or changing the selection after either history step.
    rt.update(|s, tx| {
        assert!(crate::studio_key(s, &KeyEvent::from(Key::Command('z')), tx));
        tx.instant();
    });
    rt.frame(0.016);
    assert!(std::sync::Arc::ptr_eq(&mixed, rt.state.song.doc()));
    assert_eq!(selected(&rt.state), Some((id, part.clone())));
    assert!(rt.find("part-restore").is_none());
    assert!(rt.find("part-separate-midi").is_some());
    // Dispatch the old press after undo restored its exact source Arc.
    separate_midi(&mut rt.state, &mixed, revision, id, part.instance());
    assert!(rt.state.song.ctl.undo_stack().can_redo());
    let (x, y) = rt.find("part-separate-midi").unwrap();
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.update(|s, tx| {
        assert!(crate::studio_key(s, &KeyEvent::from(Key::Command('y')), tx));
        tx.instant();
    });
    rt.frame(0.016);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert!(std::sync::Arc::ptr_eq(&repaired, rt.state.song.doc()));
    assert_eq!(rt.state.track, lane);
    assert_eq!(selected(&rt.state), Some((id, part)));
    assert!(rt.find("part-0-0").is_some());
    assert!(rt.find("part-separate-midi").is_none());
    rt.click("part-0-0");
    rt.frame(0.016);
    assert_eq!(selected(&rt.state).unwrap().1.notes().len(), 1);
    Ok(())
}

#[test]
fn strings_retained_grid_press_cannot_delete_another_score_or_fork_redo() -> anyhow::Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = Controller::create(&dir.path().join("Scores.rizz"))?;
    let mut s = Studio::new(Score::load(&path, true)?);
    s.switch(Page::Tracks);
    add(&mut s);
    let bowed = s.track;
    let mut rt = Runtime::new(s, crate::view, (1920., 1080.), Env::new(true, 1.));
    rt.frame(0.016);
    for key in ["part-bow", "part-12-0", "part-14-4"] {
        rt.click(key);
        rt.frame(0.016);
    }
    let (id, score) = selected(&rt.state).unwrap();
    assert_eq!(score.attack(), Attack::Bow);
    assert_eq!(score.notes()[0].key, 60);
    assert_eq!(score.lanes().decay.len(), 1);
    rt.update(|s, tx| {
        s.switch(Page::Tracks);
        add(s);
        tx.instant();
    });
    rt.frame(0.016);
    let (other, empty) = selected(&rt.state).unwrap();
    assert_ne!(id, other);
    assert!(empty.notes().is_empty());
    let old = PartTarget::capture(&rt.state, other, empty.instance());
    let before = rt.state.song.doc().clone();

    // Down on an empty C4 cell. Rebind the same grid coordinates to an
    // occupied C4 before release, without changing the document revision.
    let (x, y) = rt.find("part-12-0").unwrap();
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.update(|s, tx| {
        s.select_track(bowed);
        sync(s);
        tx.instant();
    });
    rt.frame(0.016);
    assert_eq!(rt.find("part-12-0"), Some((x, y)));
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
    // Also exercise callbacks already queued against the previous view.
    toggle(&mut rt.state, old, 0, 60);
    lane(&mut rt.state, old, true, 960);
    choose_attack(&mut rt.state, old, Attack::Pluck);
    assert_eq!(selected(&rt.state), Some((id, score.clone())));
    assert_eq!(rt.state.song.ctl.document_revision(), old.revision);

    let fresh = PartTarget::capture(&rt.state, id, score.instance());
    rt.click("part-12-0");
    rt.frame(0.016);
    assert!(selected(&rt.state).unwrap().1.notes().is_empty());
    rt.update(|s, tx| {
        s.run(|c| c.undo().map(drop));
        tx.instant();
    });
    rt.frame(0.016);
    assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
    toggle(&mut rt.state, fresh, 0, 60);
    assert_eq!(selected(&rt.state), Some((id, score)));
    assert!(rt.state.song.ctl.undo_stack().can_redo());
    Ok(())
}

#[test]
fn strings_retained_restore_preserves_print_and_redo_after_undo() -> anyhow::Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = Controller::create(&dir.path().join("Restore.rizz"))?;
    let mut s = Studio::new(Score::load(&path, true)?);
    s.switch(Page::Tracks);
    add(&mut s);
    let mut rt = Runtime::new(s, crate::view, (1920., 1080.), Env::new(true, 1.));
    rt.frame(0.016);
    for key in ["part-12-0", "part-13-0", "part-bow"] {
        rt.click(key);
        rt.frame(0.016);
    }
    let (id, score) = selected(&rt.state).unwrap();
    let owner = score.instance();
    rt.click("part-print");
    assert!(rt.state.native.job.is_some(), "{}", rt.state.notice);
    let deadline = Instant::now() + Duration::from_secs(15);
    while rt.state.native.job.is_some() {
        assert!(Instant::now() < deadline, "{}", rt.state.notice);
        rt.update(|s, tx| {
            poll(s, tx);
        });
        std::thread::sleep(Duration::from_millis(4));
    }
    rt.frame(0.016);
    assert!(rt.find("part-restore").is_some(), "{}", rt.state.notice);
    let printed = rt.state.song.doc().clone();
    rt.update(|_, tx| tx.focus("part-score", true));
    rt.frame(0.016);
    score_key(&mut rt, Key::Right);
    score_key(&mut rt, Key::Enter);
    assert_eq!(rt.presented_focus_key(), Some("part-score"));
    assert!(std::sync::Arc::ptr_eq(&printed, rt.state.song.doc()));
    let old = PartTarget::capture(&rt.state, id, owner);
    let index = rt.state.track;
    rt.state.select_track(0);
    old.restore(&mut rt.state, &printed);
    assert!(std::sync::Arc::ptr_eq(&printed, rt.state.song.doc()));
    rt.state.select_track(index);
    rt.click("part-restore");
    rt.frame(0.016);
    assert_eq!(selected(&rt.state), Some((id, score.clone())));
    let restored = rt.state.song.doc().clone();
    rt.update(|s, tx| {
        s.run(|c| c.undo().map(drop));
        tx.instant();
    });
    rt.frame(0.016);
    assert!(rt.find("part-restore").is_some());
    assert!(std::sync::Arc::ptr_eq(&printed, rt.state.song.doc()));
    old.restore(&mut rt.state, &printed);
    assert!(std::sync::Arc::ptr_eq(&printed, rt.state.song.doc()));
    assert!(rt.state.song.ctl.undo_stack().can_redo());
    rt.update(|s, tx| {
        s.run(|c| c.redo().map(drop));
        tx.instant();
    });
    rt.frame(0.016);
    assert!(std::sync::Arc::ptr_eq(&restored, rt.state.song.doc()));
    assert_eq!(selected(&rt.state), Some((id, score)));
    assert!(rt.find("part-restore").is_none());
    Ok(())
}

#[test]
fn strings_bow_presets_keep_notes_lanes_and_saved_attack() -> anyhow::Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = Controller::create(&dir.path().join("Bows.rizz"))?;
    let mut s = Studio::new(Score::load(&path, true)?);
    s.switch(Page::Tracks);
    let mut rt = Runtime::new(s, crate::view, (1920., 1080.), Env::new(true, 1.));
    rt.frame(0.016);
    for key in ["track-manifold", "part-12-0", "part-14-4", "part-tone"] {
        rt.click(key);
        rt.frame(0.016);
    }
    let (id, initial) = selected(&rt.state).unwrap();
    assert_eq!(initial.attack(), Attack::Pluck);
    for (key, pressure) in [("manifold-preset-3", 0.68), ("manifold-preset-4", 0.52)] {
        rt.click(key);
        rt.frame(0.016);
        let rev = rt.state.song.ctl.document_revision();
        rt.click("manifold-btn-Apply");
        rt.frame(0.016);
        let (_, part) = selected(&rt.state).unwrap();
        assert_eq!(rt.state.song.ctl.document_revision(), rev + 1);
        assert_eq!(part.attack(), Attack::Bow);
        assert_eq!(part.base().bow_pressure, pressure);
        assert_eq!(part.notes(), initial.notes());
        assert_eq!(part.lanes(), initial.lanes());
    }
    for (key, attack) in [("part-pluck", Attack::Pluck), ("part-bow", Attack::Bow)] {
        rt.click(key);
        rt.frame(0.016);
        assert_eq!(selected(&rt.state).unwrap().1.attack(), attack);
    }
    let saved = dir.path().join("Bows saved.rizz");
    let ctl = &mut rt.state.song.ctl;
    let job = ctl
        .prepare_manifold_print(id, initial.instance(), 1920)?
        .render_native()?;
    ctl.commit_manifold_print(job)?;
    ctl.save_as(&saved)?;
    drop(rt);
    let reopened = Controller::open(&saved, true)?;
    let Source::Native(part) = inspect(reopened.project(), id, true)? else {
        anyhow::bail!("lost bow")
    };
    assert_eq!(part.attack(), Attack::Bow);
    assert_eq!(part.notes(), initial.notes());
    assert_eq!(part.lanes(), initial.lanes());
    let doc = reopened.project();
    let media = &doc.media()[&doc.track(id).unwrap().clips()[0].media()];
    let pcm = hound::WavReader::open(media.path_absolute())?
        .into_samples::<f32>()
        .collect::<Result<Vec<_>, _>>()?;
    assert!(pcm.iter().all(|x| x.is_finite()));
    assert!(pcm.iter().any(|x| x.abs() > 0.00001), "silent bowed print");
    Ok(())
}

#[test]
fn rune_add_play_apply_print_and_restore() -> anyhow::Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = Controller::create(&dir.path().join("Keys.rizz"))?;
    let mut s = Studio::new(Score::load(&path, true)?);
    s.switch(Page::Tracks);
    let mut rt = Runtime::new(s, crate::view, (1920., 1080.), Env::new(true, 1.));
    rt.frame(0.016);
    rt.click("track-manifold");
    rt.frame(0.016);
    assert!(rt.state.page == Page::Notes, "{}", rt.state.notice);
    let (id, part) = selected(&rt.state).unwrap();
    let key = KeyEvent::from(Key::Text("a".into()));
    rt.update(|s, tx| assert!(crate::studio_key_capture(s, &key, tx)));
    let until = Instant::now() + Duration::from_secs(15);
    while !crate::typing::ready(&rt.state) && Instant::now() < until {
        rt.update(|s, tx| {
            crate::typing::poll(s, tx);
        });
        std::thread::sleep(Duration::from_millis(4));
    }
    assert!(crate::typing::ready(&rt.state), "{}", rt.state.notice);
    rt.update(|s, tx| assert!(crate::typing::up(s, &key, tx)));
    for k in [
        "part-12-0",
        "part-5-4",
        "part-13-0",
        "part-13-4",
        "part-13-4",
        "part-tone",
    ] {
        rt.click(k);
        rt.frame(0.016);
    }
    let (_, edited) = selected(&rt.state).unwrap();
    assert_eq!(edited.notes().len(), 2);
    assert_eq!(edited.lanes().brightness.len(), 2);
    assert_eq!(edited.lanes().brightness[1].value, 0.38);
    assert!(
        rt.find("manifold-panel").is_some(),
        "panel absent: {:?}, revision {}",
        rt.state.native.bound,
        rt.state.song.ctl.document_revision()
    );
    assert!(
        rt.find("manifold-preset-1").is_some(),
        "factory preset absent"
    );
    rt.click("manifold-preset-1");
    rt.frame(0.016);
    let rev = rt.state.song.ctl.document_revision();
    rt.click("manifold-btn-Apply");
    rt.frame(0.016);
    assert_eq!(rt.state.song.ctl.document_revision(), rev + 1);
    let (_, applied) = selected(&rt.state).unwrap();
    assert_ne!(applied.base(), part.base());
    assert_eq!(applied.lanes(), edited.lanes());
    rt.click("part-print");
    let until = Instant::now() + Duration::from_secs(15);
    while rt.state.native.job.is_some() && Instant::now() < until {
        rt.update(|s, tx| {
            poll(s, tx);
        });
        std::thread::sleep(Duration::from_millis(4));
    }
    rt.frame(0.016);
    assert_eq!(
        rt.state.song.doc().track(id).unwrap().clips().len(),
        1,
        "{}",
        rt.state.notice
    );
    rt.click("part-restore");
    rt.frame(0.016);
    assert!(rt.state.song.doc().track(id).unwrap().clips().is_empty());
    assert_eq!(selected(&rt.state).unwrap().1, applied);
    Ok(())
}

fn delivery(
    ctl: &Controller,
    dir: &Path,
) -> anyhow::Result<std::collections::BTreeMap<String, blake3::Hash>> {
    let folder = ctl
        .export_delivery_async_to(dir, WavRange::Song, WavDepth::Float32)?
        .join()
        .unwrap()?;
    let mut hashes = std::collections::BTreeMap::new();
    let mut length = None;
    for file in std::fs::read_dir(folder)? {
        let path = file?.path();
        if !path.extension().is_some_and(|ext| ext == "wav") {
            continue;
        }
        let reader = hound::WavReader::open(&path)?;
        assert_eq!(reader.spec().channels, 2);
        assert_eq!(reader.spec().sample_rate, ctl.render_rate());
        let frames = reader.duration();
        assert_eq!(*length.get_or_insert(frames), frames);
        let mut pcm = blake3::Hasher::new();
        let mut peak = 0f32;
        for sample in reader.into_samples::<f32>() {
            let sample = sample?;
            assert!(sample.is_finite());
            peak = peak.max(sample.abs());
            pcm.update(&sample.to_le_bytes());
        }
        assert!(peak > 0.00001, "silent output: {path:?}");
        hashes.insert(
            path.file_name().unwrap().to_string_lossy().to_string(),
            pcm.finalize(),
        );
    }
    assert_eq!(hashes.len(), 3);
    assert!(hashes.contains_key("Master.wav"));
    eprintln!("mixed delivery frames={length:?} PCM blake3={hashes:?}");
    Ok(hashes)
}

#[test]
fn forge_and_string_group_filter_and_aligned_delivery_survive_reopen() -> anyhow::Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = Controller::create(&dir.path().join("Mixed.rizz"))?;
    let mut ctl = Controller::open(&path, true)?;
    let forge = ctl.add_forge_track("Gold Finch")?;
    let phrase = ctl.project().track(forge).unwrap().clips()[0].clone();
    ctl.add_note(&phrase, 0, 48, 95)?;
    let snap = ctl.project().clone();
    let string = ctl.add_manifold_track(&snap)?;
    let snap = ctl.project().clone();
    let Source::Native(part) = inspect(&snap, string, true)? else {
        anyhow::bail!("missing instrument")
    };
    let instance = part.instance();
    ctl.replace_manifold_notes(
        &snap,
        string,
        instance,
        vec![Note {
            occurrence: 0,
            channel: 1,
            key: 64,
            velocity: 96,
            start: 240,
            duration: 720,
        }],
    )?;
    let group = ctl.add_mix_bus(rizz_engine::mix::Role::Group)?;
    ctl.set_mix_output(string, Some(group))?;
    ctl.insert_builtin(DeviceTarget::Track(string), 0, BuiltinKind::Filter)?;
    let job = ctl
        .prepare_manifold_print(string, instance, 1920)?
        .render_native()?;
    ctl.commit_manifold_print(job)?;
    let before = delivery(&ctl, dir.path())?;
    let saved = dir.path().join("Mixed saved.rizz");
    ctl.save_as(&saved)?;
    drop(ctl);
    let ctl = Controller::open(&saved, true)?;
    assert_eq!(delivery(&ctl, dir.path())?, before);
    let Source::Native(part) = inspect(ctl.project(), string, true)? else {
        anyhow::bail!("lost native part")
    };
    assert_eq!(part.notes()[0].occurrence, 0);
    assert_eq!(
        Controller::midi_grid(&ctl.project().track(forge).unwrap().clips()[0])?.notes[0].key,
        48
    );
    Ok(())
}
