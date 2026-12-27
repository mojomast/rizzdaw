use super::tests::{cell_key, key, studio_runtime};
use super::{BAR, Controller, Studio, batch, current, selected_note_index, viewport, visible_rows};
use rune::{Mods, PhysicalInput, Runtime};
use std::sync::Arc;

fn open_edits(rt: &mut Runtime<Studio>) {
    rt.click(super::EDIT_MODE);
    rt.frame(0.016);
    assert!(rt.state.notes.edits_open);
}

fn selected_pair() -> anyhow::Result<Runtime<Studio>> {
    select_pair_in(studio_runtime()?)
}

fn select_pair_in(mut rt: Runtime<Studio>) -> anyhow::Result<Runtime<Studio>> {
    rt.frame(0.);
    let before = rt.state.song.doc().clone();
    rt.click(&cell_key(&rt.state, 64, 240));
    rt.frame(0.016);
    rt.physical_input(PhysicalInput::Modifiers(Mods {
        shift: true,
        ..Default::default()
    }));
    rt.frame(0.016);
    rt.click(&cell_key(&rt.state, 66, 720));
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    rt.frame(0.016);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_pair_selected(&rt.state);
    Ok(rt)
}

// The two attacks open Lantern call. Check membership against the live clip,
// so a selection still pointing at a previous snapshot cannot pass.
fn assert_pair_selected(s: &Studio) {
    let primary = selected_note_index(s, current(s).unwrap());
    assert_eq!(s.notes.batch.count(), 2);
    assert!((0..2).all(|i| s.notes.batch.contains(primary, i)));
}

fn published(s: &Studio) -> Vec<(u8, i64, i64, u8)> {
    Controller::midi_grid(current(s).unwrap())
        .expect("MIDI clip")
        .notes
        .iter()
        .map(|n| (n.key, n.start, n.duration, n.velocity))
        .collect()
}

#[test]
fn mounted_keyboard_octave_preserves_timing_velocity_and_neighbors_after_reopen()
-> anyhow::Result<()> {
    let example =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/night-market");
    for (key, pitches) in [(rune::Key::Up, [76, 78]), (rune::Key::Down, [52, 54])] {
        let temp = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        for entry in std::fs::read_dir(&example)? {
            let entry = entry?;
            if entry.path().is_file() {
                std::fs::copy(entry.path(), temp.path().join(entry.file_name()))?;
            }
        }
        let song = crate::Score::load(&temp.path().join("Night Market.rizz.json"), true)?;
        let mut rt = select_pair_in(Runtime::new(
            Studio::new(song),
            |s, _: &mut rune::Cx<Studio>| {
                let p = super::Palette::new(s.style, 1100., 620., 1.);
                super::view(s, &p, 1100., 620.)
            },
            (1100., 620.),
            rune::Env::new(true, 1.),
        ))?;
        let id = current(&rt.state).unwrap().id();
        let mut expected = published(&rt.state);
        assert!(expected.len() > 2);
        assert_eq!(expected[..2], [(64, 240, 360, 87), (66, 720, 194, 96)]);
        expected[0].0 = pitches[0];
        expected[1].0 = pitches[1];

        rt.update(|_, tx| tx.focus("notes-grid", true));
        rt.frame(0.016);
        let event = rune::KeyEvent {
            key,
            mods: Mods {
                shift: true,
                alt: true,
                ..Default::default()
            },
        };
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
        assert_eq!(published(&rt.state), expected);

        let saved = temp.path().join("Octave.rizz");
        rt.state.song.ctl.save_as_verified(&saved)?;
        drop(rt);
        let reopened = crate::Score::load(&saved, true)?;
        let clip = reopened.doc().tracks()[0]
            .clips()
            .iter()
            .find(|c| c.id() == id)
            .expect("edited clip");
        let grid = Controller::midi_grid(clip).expect("reopened MIDI");
        let actual: Vec<_> = grid
            .notes
            .iter()
            .map(|n| (n.key, n.start, n.duration, n.velocity))
            .collect();
        assert_eq!(actual, expected);
    }
    Ok(())
}

#[test]
fn inline_velocity_validates_mixed_selection_and_retires_stale_input() -> anyhow::Result<()> {
    use rune::Key;
    let mut rt = select_pair_in(super::tests::studio_runtime_sized(1024., 229.)?)?;
    rt.window_focus(true);
    rt.frame(0.016);
    let before = rt.state.song.doc().clone();
    let original = published(&rt.state);
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    assert!(rt.elements().iter().any(|e| {
        !e.exiting
            && e.key.as_deref() == Some("notes-set-velocity")
            && e.label
                .as_deref()
                .is_some_and(|label| label.contains("mixed") && label.contains("2 selected"))
    }));
    for invalid in ["0", "128", "50%", "1.5"] {
        rt.click("notes-set-velocity");
        rt.settle_all();
        rt.paste(invalid);
        key(&mut rt, Key::Enter);
        assert_eq!(rt.presented_focus_key(), Some("notes-velocity-entry"));
        assert!(rt.state.notice.contains("1–127"));
        key(&mut rt, Key::Escape);
        rt.settle_all();
        assert_pair_selected(&rt.state);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    }
    rt.click("notes-set-velocity");
    rt.settle_all();
    rt.paste("1");
    rt.frame(0.016);
    assert_eq!(published(&rt.state), original);
    key(&mut rt, Key::Enter);
    let mut expected = original;
    expected[0].3 = 1;
    expected[1].3 = 1;
    assert_eq!(published(&rt.state), expected);
    assert_pair_selected(&rt.state);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    rt.click("notes-set-velocity");
    rt.settle_all();
    rt.paste("100");
    rt.frame(0.016);
    rt.state.song.ctl.set_loop(Some((123, 2345)), false)?;
    let changed = rt.state.song.doc().clone();
    key(&mut rt, Key::Enter);
    rt.settle_all();
    assert!(rt.find("notes-velocity-entry").is_none());
    assert!(Arc::ptr_eq(&changed, rt.state.song.doc()));
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn mounted_transform_tools_preview_reset_cancel_and_publish_only_selected_velocity()
-> anyhow::Result<()> {
    let mut rt = selected_pair()?;
    let original = published(&rt.state);
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    rt.click("notes-transforms");
    rt.settle_all();
    assert!(rt.find("wui-ntb-selection-keyscale").is_some());
    for unsupported in ["expression", "humanize", "groove-swing", "chord-inversion"] {
        assert!(
            rt.find(&format!("wui-ntb-selection-{unsupported}-entry"))
                .is_none()
        );
    }
    rt.click("wui-ntb-selection-velocity-entry");
    rt.settle_all();
    rt.paste("101");
    rt.frame(0.016);
    for text in ["before: velocity 87–96", "after: velocity 101"] {
        assert!(
            rt.elements()
                .iter()
                .any(|e| !e.exiting && e.text.as_deref() == Some(text))
        );
    }
    rt.click("wui-ntb-selection-velocity-reset");
    rt.settle_all();
    assert!(rt.find("notes-transform-value").is_none());
    assert!(rt.find("wui-ntb-selection-after").is_none());
    rt.click("wui-ntb-selection-cancel");
    rt.settle_all();
    assert!(rt.find("notes-transform-panel").is_none());
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    rt.click("notes-transforms");
    rt.settle_all();
    rt.click("wui-ntb-selection-velocity-entry");
    rt.settle_all();
    rt.paste("101");
    rt.frame(0.016);
    key(&mut rt, rune::Key::Enter);
    let next = published(&rt.state);
    assert_eq!(next[..2], [(64, 240, 360, 101), (66, 720, 194, 101)]);
    assert_eq!(next[2..], original[2..]);
    assert_pair_selected(&rt.state);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn compact_tools_reject_invalid_entry_and_escape_without_publishing() -> anyhow::Result<()> {
    let mut rt = super::tests::studio_runtime_sized(740., 220.)?;
    rt.frame(0.);
    rt.click(&cell_key(&rt.state, 64, 240));
    rt.frame(0.016);
    let before = rt.state.song.doc().clone();
    rt.click("notes-transforms");
    rt.settle_all();
    rt.click("wui-ntb-selection-velocity-entry");
    rt.settle_all();
    rt.paste("128");
    key(&mut rt, rune::Key::Enter);
    assert!(rt.find("notes-transform-value").is_some());
    assert!(rt.find("wui-ntb-selection-after").is_none());
    key(&mut rt, rune::Key::Escape);
    rt.settle_all();
    assert!(rt.find("notes-transform-panel").is_none());
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn mounted_transform_keyboard_gate_and_snap_share_real_plans_and_retire_stale_entries()
-> anyhow::Result<()> {
    let mut rt = selected_pair()?;
    rt.click(super::GRID_OPTIONS);
    rt.frame(0.016);
    rt.click("notes-grid-320");
    rt.frame(0.016);
    let before = rt.state.song.doc().clone();
    rt.update(|s, tx| {
        s.notes.toolbar_cursor = Some("notes-snap-100".into());
        tx.focus("notes-toolbar", true);
    });
    rt.frame(0.016);
    key(&mut rt, rune::Key::Right);
    assert_eq!(
        rt.state.notes.toolbar_cursor.as_deref(),
        Some("notes-transforms")
    );
    key(&mut rt, rune::Key::Enter);
    rt.settle_all();
    key(&mut rt, rune::Key::Home);
    key(&mut rt, rune::Key::Down);
    key(&mut rt, rune::Key::Down);
    key(&mut rt, rune::Key::Enter);
    rt.settle_all();
    rt.paste("50%");
    rt.frame(0.016);
    assert!(rt.find("wui-ntb-selection-after").is_some());
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    key(&mut rt, rune::Key::Enter);
    assert_eq!(
        published(&rt.state)[..2],
        [(64, 240, 180, 87), (66, 720, 97, 96)]
    );
    assert_pair_selected(&rt.state);
    rt.click("notes-transforms");
    rt.settle_all();
    rt.click("wui-ntb-selection-quantize-strength-entry");
    rt.settle_all();
    rt.paste("25%");
    rt.frame(0.016);
    assert!(rt.find("wui-ntb-selection-after").is_some());
    key(&mut rt, rune::Key::Enter);
    assert_eq!(
        published(&rt.state)[..2],
        [(64, 260, 180, 87), (66, 700, 97, 96)]
    );
    assert_pair_selected(&rt.state);
    rt.click("notes-transforms");
    rt.settle_all();
    rt.click("wui-ntb-selection-gate-articulation-entry");
    rt.settle_all();
    rt.paste("10");
    rt.frame(0.016);
    rt.state.song.ctl.set_loop(Some((123, 2345)), false)?;
    let changed = rt.state.song.doc().clone();
    key(&mut rt, rune::Key::Enter);
    assert!(rt.find("notes-transform-panel").is_none());
    assert!(Arc::ptr_eq(&changed, rt.state.song.doc()));
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn workspace_interrupt_retires_pointer_edits_even_if_the_same_grid_stays_mounted()
-> anyhow::Result<()> {
    let mut rt = selected_pair()?;
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let cell = |pitch, tick| rt.find(&cell_key(&rt.state, pitch, tick)).unwrap();
    let hit = cell(64, 240);
    let empty = cell(60, 240);
    let later = cell(64, 720);
    let (_, y) = rt.find("notes-velocity-lane").unwrap();
    let lane = (hit.0, y);
    // The document, clip identity and coordinates stay valid. Neither a
    // source check nor Rune's automatic cancellation on unmount can help.
    for (from, to, shift) in [
        (hit, later, false),              // move
        (hit, later, true),               // resize
        (empty, later, false),            // draw
        (empty, later, true),             // marquee, only the first note
        (lane, (later.0, y + 9.), false), // paint
        (lane, (hit.0, y - 10.), true),   // relative trim
        (empty, empty, false),            // stationary add via on_press
        (hit, hit, true),                 // stationary toggle via on_press
    ] {
        rt.physical_input(PhysicalInput::Modifiers(Mods {
            shift,
            ..Default::default()
        }));
        rt.frame(0.016);
        rt.pointer_down(from.0, from.1);
        rt.frame(0.016);
        rt.pointer_move(to.0, to.1);
        rt.frame(0.016);
        let notes = &rt.state.notes;
        if from == lane {
            assert_eq!(notes.stroke.as_ref().unwrap().trim.is_some(), shift);
        } else if from == empty {
            assert_eq!(notes.create.as_ref().unwrap().marquee_to.is_some(), shift);
        } else {
            assert_eq!(notes.drag.as_ref().unwrap().group.len(), 2);
        }
        rt.update(|s, tx| {
            super::interrupt_workspace(s);
            tx.instant();
        });
        rt.frame(0.016);
        let notes = &rt.state.notes;
        assert!(notes.drag.is_none() && notes.stroke.is_none() && notes.create.is_none());
        rt.pointer_up(to.0, to.1);
        rt.frame(0.016);
        assert_pair_selected(&rt.state);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    }
    // A fresh press at the very same address must work immediately.
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    rt.frame(0.016);
    rt.click(&cell_key(&rt.state, 60, 240));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    assert_eq!(published(&rt.state).last().unwrap().0, 60);
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn late_up_from_previous_host_cannot_commit_or_take_the_new_hosts_drag() -> anyhow::Result<()> {
    let mut old = selected_pair()?;
    let mut new = studio_runtime()?;
    let before = old.state.song.doc().clone();
    let depth = old.state.song.ctl.undo_stack().undo_len();
    let from = old.find(&cell_key(&old.state, 64, 240)).unwrap();
    let to = old.find(&cell_key(&old.state, 64, 480)).unwrap();
    old.pointer_down(from.0, from.1);
    old.frame(0.016);
    assert!(old.state.notes.drag.is_some());
    super::interrupt_workspace(&mut old.state);

    // Two independent pointer captures, one Studio. Both presses target
    // exactly the same Arc, note index and viewport in different hosts.
    std::mem::swap(&mut old.state, &mut new.state);
    new.frame(0.);
    new.pointer_down(from.0, from.1);
    new.frame(0.016);
    assert!(new.state.notes.drag.is_some());
    std::mem::swap(&mut old.state, &mut new.state);
    old.pointer_up(to.0, to.1);
    old.frame(0.016);
    assert!(Arc::ptr_eq(&before, old.state.song.doc()));
    assert!(old.state.notes.drag.is_some());
    std::mem::swap(&mut old.state, &mut new.state);
    new.pointer_up(to.0, to.1);
    new.frame(0.016);
    assert_eq!(published(&new.state)[0].1, 480);
    assert_eq!(new.state.song.ctl.undo_stack().undo_len(), depth + 1);
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn workspace_tab_round_trip_keeps_a_pinned_expression_until_explicit_submit() -> anyhow::Result<()>
{
    pinned_expression_round_trip(false)
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn workspace_overflow_keeps_a_pinned_expression_until_explicit_submit() -> anyhow::Result<()> {
    pinned_expression_round_trip(true)
}

#[cfg(feature = "workspace-experimental")]
fn pinned_expression_round_trip(overflow: bool) -> anyhow::Result<()> {
    use crate::workspace_ui::Host;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/night-market/Night Market.rizz.json");
    let mut s = Studio::new(crate::Score::load(&path, true)?);
    s.switch(crate::Page::Arrange);
    s.layout = Default::default();
    crate::workspace::open(&mut s);
    let mut rt = select_pair_in(Runtime::new(
        s,
        crate::view,
        (1920., 1080.),
        rune::Env::new(true, 1.),
    ))?;
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    rt.click("notes-ramp-velocity");
    rt.paste("110 40 out");
    rt.frame(0.016);
    // Tab focus can blur the entry before the workspace handles activation.
    rt.click("wui-tab-automation");
    rt.settle_all();
    rt.frame(0.016);
    assert!(rt.state.automation_visible());
    assert!(rt.find("notes-editor").is_none());
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    assert_pair_selected(&rt.state);
    let wide = rt.state.workspace_ui().strip_width;
    assert!(
        wide > 0. && rt.find("wui-tab-notes").is_some(),
        "wide strip {wide}"
    );
    if overflow {
        rt.set_viewport((720., 840.), 1.);
        rt.settle_all();
        rt.frame(0.016);
        rt.frame(0.016);
        let narrow = rt.state.workspace_ui().strip_width;
        assert!(narrow > 0. && narrow < wide, "strip {wide} → {narrow}");
        assert!(rt.find("wui-tab-automation").is_some());
        assert!(rt.find("wui-tab-notes").is_none(), "narrow strip {narrow}");
        rt.click("wui-overflow");
        rt.settle_all();
        rt.frame(0.016);
        rt.click("wui-of-notes");
        rt.settle_all();
        rt.frame(0.016);
        assert_eq!(rt.presented_focus_key(), Some("wui-tab-notes"));
        rt.set_viewport((1920., 1080.), 1.);
    } else {
        rt.click("wui-tab-notes");
    }
    rt.settle_all();
    rt.frame(0.016);
    rt.frame(0.016);
    assert!(!rt.state.automation_visible());
    assert!(rt.find("wui-overflow-list").is_none());
    assert!(rt.find("wui-tab-notes").is_some());
    assert!(rt.find("notes-editor").is_some());
    assert!(rt.find("notes-shape-entry").is_some());
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_pair_selected(&rt.state);
    rt.click("notes-shape-entry");
    key(&mut rt, rune::Key::Enter);
    let notes = published(&rt.state);
    assert_eq!((notes[0].3, notes[1].3), (110, 40));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn workspace_interrupt_retires_only_the_stale_drafts_own_notice() -> anyhow::Result<()> {
    let mut rt = selected_pair()?;
    let source = current(&rt.state).unwrap().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    rt.click("notes-scale-velocity");
    rt.paste("80%");
    rt.frame(0.016);
    let hint = rt.state.notice.clone();
    assert!(!hint.is_empty());
    super::interrupt_workspace(&mut rt.state);
    assert_eq!(rt.state.notice, hint);
    rt.state.song.ctl.set_loop(Some((123, 2345)), false)?;
    assert!(Arc::ptr_eq(&source, current(&rt.state).unwrap()));
    super::interrupt_workspace(&mut rt.state);
    assert!(rt.state.notice.is_empty());
    assert_pair_selected(&rt.state);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn split_velocity_trim_previews_selection_and_commits_once_on_release() -> anyhow::Result<()> {
    let mut rt = select_pair_in(super::tests::studio_runtime_sized(760., 260.)?)?;
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let mut expected = published(&rt.state);
    let rect = |key: &str| {
        rt.elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .unwrap()
            .rect
    };
    let [left, top, width, height] = rect("notes-velocity-lane");
    let grid = rect("notes-grid");
    assert!(grid[1] + grid[3] <= top && height >= 30.);
    assert!(top + height < rect("notes-new-velocity-1")[1]);
    let x = left + width * 0.5;
    let y = top + height * 0.75;
    rt.physical_input(PhysicalInput::Modifiers(Mods {
        shift: true,
        ..Default::default()
    }));
    rt.frame(0.016);
    // Start away from both attacks and release Shift mid-drag. Return from
    // saturation: the preview must still use the original pair's dynamics.
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.pointer_move(x, top);
    rt.frame(0.016);
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    rt.pointer_move(x, y - height * 20. / 127.);
    rt.frame(0.016);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    assert!(rt.elements().iter().any(
        |e| e.key.as_deref() == Some("roll-velocity-value") && e.text.as_deref() == Some("+20")
    ));
    rt.pointer_up(x, y - height * 10. / 127.);
    rt.frame(0.016);
    expected[0].3 = 97;
    expected[1].3 = 106;
    assert_eq!(published(&rt.state), expected);
    assert_pair_selected(&rt.state);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn split_velocity_buttons_target_selected_notes_not_step_entry() -> anyhow::Result<()> {
    let mut rt = select_pair_in(super::tests::studio_runtime_sized(760., 300.)?)?;
    let mut expected = published(&rt.state);
    open_edits(&mut rt);
    rt.click("notes-velocity--1");
    rt.frame(0.016);
    expected[0].3 = 86;
    expected[1].3 = 95;
    assert_eq!(published(&rt.state), expected);
    assert_pair_selected(&rt.state);
    assert_eq!(rt.state.notes.new_velocity, None);
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn compact_velocity_shapes_preview_cancel_commit_and_undo() -> anyhow::Result<()> {
    let mut rt = select_pair_in(super::tests::studio_runtime_sized(760., 260.)?)?;
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let grid = Controller::midi_grid(current(&rt.state).unwrap())?;
    let mut expected = published(&rt.state);
    rt.click("notes-scale-velocity");
    rt.frame(0.016);
    assert!(rt.find("notes-shape-entry").is_some());
    rt.paste("50%");
    rt.frame(0.016);
    let draft = super::length::velocity_preview(&rt.state, &grid.notes).unwrap();
    assert_eq!(&draft[..3], &[44, 48, 107]);
    let model = super::length::scale_preview(&rt.state, &grid.notes, &draft).unwrap();
    assert_eq!(model.original.count, 2);
    assert_eq!(model.original.lowest, "E4");
    assert_eq!(model.original.highest, "F#4");
    assert_eq!(model.original.duration_beats, 674. / 960.);
    assert_eq!(model.result.duration_beats, model.original.duration_beats);
    assert_eq!(model.original.mean_velocity, Some(91.5));
    // Mean of the actual rounded note values, not 50% of the original mean.
    assert_eq!(model.result.mean_velocity, Some(46.));
    assert_eq!(model.collisions, 0);
    assert!(rt.elements().iter().any(|e| !e.exiting
        && e.key.as_deref() == Some("roll-shape-hint")
        && e.text.as_deref() == Some("Avg 91.5 → 46.0")));
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    key(&mut rt, rune::Key::Escape);
    assert!(rt.find("notes-shape-entry").is_none());
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);

    key(&mut rt, rune::Key::Text("v".into()));
    rt.paste("50");
    rt.frame(0.016);
    key(&mut rt, rune::Key::Enter);
    expected[0].3 = 44;
    expected[1].3 = 48;
    assert_eq!(published(&rt.state), expected);
    assert_pair_selected(&rt.state);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    let scaled = rt.state.song.doc().clone();

    rt.click("notes-ramp-velocity");
    rt.frame(0.016);
    rt.paste("111 40 out");
    rt.frame(0.016);
    assert!(Arc::ptr_eq(&scaled, rt.state.song.doc()));
    key(&mut rt, rune::Key::Enter);
    expected[0].3 = 111;
    expected[1].3 = 40;
    assert_eq!(published(&rt.state), expected);
    assert_pair_selected(&rt.state);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 2);
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&scaled, rt.state.song.doc()));
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn velocity_scale_comparison_uses_clamped_results_and_retires_with_selection() -> anyhow::Result<()>
{
    let mut rt = selected_pair()?;
    let before = rt.state.song.doc().clone();
    let grid = Controller::midi_grid(current(&rt.state).unwrap())?;
    rt.click("notes-scale-velocity");
    rt.frame(0.016);
    rt.paste("400%");
    rt.frame(0.016);
    let levels = super::length::velocity_preview(&rt.state, &grid.notes).unwrap();
    let model = super::length::scale_preview(&rt.state, &grid.notes, &levels).unwrap();
    assert_eq!(model.result.mean_velocity, Some(127.));
    assert_eq!(model.revision, rt.state.song.ctl.document_revision());
    assert!(rt.elements().iter().any(|e| !e.exiting
        && e.key.as_deref() == Some("roll-shape-hint")
        && e.text.as_deref() == Some("Avg 91.5 → 127.0")));
    rt.state.notes.batch.clear();
    assert!(super::length::scale_preview(&rt.state, &grid.notes, &levels).is_none());
    key(&mut rt, rune::Key::Enter);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn velocity_entry_refuses_a_new_revision_even_with_original_clip_and_selection()
-> anyhow::Result<()> {
    let mut rt = selected_pair()?;
    let source = current(&rt.state).unwrap().clone();
    let grid = Controller::midi_grid(&source)?;
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    key(&mut rt, rune::Key::Text("v".into()));
    rt.paste("100%");
    rt.frame(0.016);
    key(&mut rt, rune::Key::Enter);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    key(&mut rt, rune::Key::Text("m".into()));
    rt.paste("10 120 in");
    rt.frame(0.016);
    assert!(super::length::velocity_preview(&rt.state, &grid.notes).is_some());
    rt.state.song.ctl.set_loop(Some((123, 2345)), false)?;
    let changed = rt.state.song.doc().clone();
    assert!(Arc::ptr_eq(&source, current(&rt.state).unwrap()));
    assert_pair_selected(&rt.state);
    assert!(super::length::velocity_preview(&rt.state, &grid.notes).is_none());
    key(&mut rt, rune::Key::Enter);
    assert!(Arc::ptr_eq(&changed, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn harmony_follows_selection_in_both_summary_slots_without_a_write() -> anyhow::Result<()> {
    for (width, height) in [(760., 260.), (1100., 620.)] {
        let mut rt = super::tests::studio_runtime_sized(width, height)?;
        let source = current(&rt.state).unwrap().clone();
        // Add a G and a high C to the fixture's E4. The inversion must
        // include the offscreen C even when it isn't the primary attack.
        rt.state
            .song
            .ctl
            .insert_notes(&source, 240, &[67, 96], 240, 80)?;
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        rt.frame(0.);
        rt.click(&cell_key(&rt.state, 64, 240));
        rt.update(|s, tx| {
            batch::gather(s);
            tx.instant();
        });
        rt.frame(0.016);
        let elements = rt.elements();
        let live = |id: &str| {
            elements
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(id))
                .unwrap()
        };
        let label = live("notes-harmony");
        assert!(label.text.as_deref().unwrap().starts_with("C/E"));
        assert!(!label.focusable);
        assert!(label.rect[0] >= 0. && label.rect[0] + label.rect[2] <= width);
        let grid = live("notes-grid");
        assert!(grid.label.as_deref().unwrap().contains("3 selected: C/E"));
        let tree = rt.accessibility_tree();
        let detail = tree
            .nodes
            .iter()
            .find(|(_, node)| node.author_id() == Some("notes-grid"))
            .and_then(|(_, node)| node.description())
            .expect("written harmony in the grid description");
        assert!(detail.contains("C major triad (C/E)") && detail.contains("Bass E4"));
        assert!(
            label.rect[1] + label.rect[3] <= grid.rect[1]
                || label.rect[1] >= grid.rect[1] + grid.rect[3]
        );
        rt.click(&cell_key(&rt.state, 66, 720));
        rt.settle_all();
        assert!(rt.find("notes-harmony").is_none());
        assert_eq!(batch::indices(&rt.state, current(&rt.state).unwrap()), [1]);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    }
    Ok(())
}

#[test]
fn notes_gather_keeps_primary_and_doubles_through_group_velocity_and_undo() -> anyhow::Result<()> {
    let mut rt = studio_runtime()?;
    let n = published(&rt.state).len();
    // Exact duplicate pitch, offscreen voice, held note and one tick late.
    for (start, pitch, length) in [
        (240, 64, 111),
        (240, 120, 240),
        (239, 59, 300),
        (241, 60, 120),
    ] {
        let source = current(&rt.state).unwrap().clone();
        rt.state
            .song
            .ctl
            .insert_note(&source, start, pitch, length, 60)?;
    }
    rt.frame(0.);
    rt.update(|s, tx| {
        super::select(s, 1);
        let source = current(s).unwrap().clone();
        batch::toggle(s, &source, n);
        tx.focus("notes-grid", true);
    });
    rt.frame(0.016);
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let position = rt.state.position;
    let event = rune::KeyEvent {
        key: rune::Key::Command('u'),
        mods: Mods {
            ctrl: true,
            cmd: true,
            shift: true,
            ..Default::default()
        },
    };
    rt.key(event.clone());
    rt.key_up(event);
    rt.frame(0.016);
    let gathered = |s: &Studio| {
        let clip = current(s).unwrap();
        assert_eq!(selected_note_index(s, clip), Some(n));
        assert_eq!(batch::indices(s, clip), [0, n, n + 1]);
    };
    gathered(&rt.state);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.position, position);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    let mut expected = published(&rt.state);
    expected[0].3 = 97;
    expected[n].3 = 70;
    expected[n + 1].3 = 70;
    open_edits(&mut rt);
    rt.click("notes-velocity-10");
    rt.frame(0.016);
    gathered(&rt.state);
    assert_eq!(published(&rt.state), expected);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert!(batch::indices(&rt.state, current(&rt.state).unwrap()).is_empty());
    Ok(())
}

#[test]
fn notes_rehearsal_gap_scrolls_without_changing_primary_cursor_or_transport() -> anyhow::Result<()>
{
    let mut rt = selected_pair()?;
    let source = current(&rt.state).unwrap().clone();
    let cursor = Some((source.id(), 4320));
    let position = rt.state.position;
    for (a, b, expected) in [
        (15601, 16274, "attack · project frame 390000"),
        (15600, 15960, "attack · project frame 402000"),
        (15600, 16273, "release · project frame 406850"),
        (15600, 16274, "covers every played note"),
    ] {
        rt.state.song.ctl.set_loop(Some((a, b)), false)?;
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        rt.update(|s, tx| {
            s.notes.window = Some(super::Viewport {
                clip: source.id(),
                bar: 3,
                inset: 0,
                low: 0,
                zoom: 1,
            });
            s.notes.step_cursor = cursor;
            tx.focus("notes-grid", true);
        });
        rt.frame(0.016);
        let event = rune::KeyEvent {
            key: rune::Key::Home,
            mods: Mods {
                ctrl: true,
                cmd: true,
                shift: true,
                ..Default::default()
            },
        };
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
        assert!(rt.state.notice.contains(expected), "{}", rt.state.notice);
        let view = rt.state.notes.window.unwrap();
        if expected.starts_with("covers") {
            assert_eq!((view.bar, view.low), (3, 0));
        } else {
            assert_eq!(view.bar, 0);
            let pitch = if a == 15601 { 64 } else { 66 };
            assert!((view.low..view.low + visible_rows(&rt.state)).contains(&pitch));
        }
        assert_pair_selected(&rt.state);
        assert_eq!(selected_note_index(&rt.state, &source), Some(1));
        assert_eq!(rt.state.position, position);
        assert_eq!(rt.state.notes.step_cursor, cursor);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    }
    Ok(())
}

#[test]
fn notes_rehearsal_compares_both_edges_again_after_undo() -> anyhow::Result<()> {
    let mut rt = selected_pair()?;
    let initial = rt.state.position;
    rt.state.song.ctl.set_loop(Some((15601, 16276)), false)?;
    rt.update(|_, tx| tx.focus("notes-grid", true));
    rt.frame(0.016);
    let inspect = |rt: &mut Runtime<Studio>| {
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        let event = rune::KeyEvent {
            key: rune::Key::Command('p'),
            mods: Mods {
                ctrl: true,
                cmd: true,
                shift: true,
                ..Default::default()
            },
        };
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
        assert_pair_selected(&rt.state);
        assert_eq!(rt.state.position, initial);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        rt.state.notice.clone()
    };
    let disabled = inspect(&mut rt);
    assert!(
        disabled.starts_with("Loop off · head miss 25 · tail spare 50 frames"),
        "{disabled}"
    );
    key(&mut rt, rune::Key::Text("l".into()));
    assert_eq!(
        inspect(&mut rt),
        "Loop exact · 2 play · 0 hidden · 0 shortened"
    );
    assert!(rt.state.song.ctl.undo()?);
    rt.frame(0.016);
    assert_eq!(inspect(&mut rt), disabled);
    Ok(())
}

#[test]
fn notes_loop_uses_played_group_edges_and_preserves_step_recipe() -> anyhow::Result<()> {
    use rizz_core::Ticks;
    let mut rt = selected_pair()?;
    let source = current(&rt.state).unwrap().clone();
    let cursor = Some((source.id(), 3840));
    rt.update(|s, tx| {
        s.notes.step_cursor = cursor;
        s.notes.step_octave = -1;
        tx.focus("notes-grid", true);
    });
    rt.frame(0.016);
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let position = rt.state.position;
    assert_eq!(selected_note_index(&rt.state, &source), Some(1));
    for _ in 0..2 {
        key(&mut rt, rune::Key::Text("l".into()));
        assert!(rt.state.song.doc().loop_enabled());
        assert_eq!(
            rt.state.song.doc().loop_range(),
            Some((Ticks(15600), Ticks(16274)))
        );
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        assert!(Arc::ptr_eq(&source, current(&rt.state).unwrap()));
        assert_pair_selected(&rt.state);
        assert_eq!(rt.state.notes.step_cursor, cursor);
        assert_eq!(rt.state.notes.step_octave, -1);
        assert_eq!(rt.state.position, position);
    }
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[test]
fn notes_loop_end_anchor_keeps_pickup_selection_and_cursor() -> anyhow::Result<()> {
    use rizz_core::Ticks;
    let mut rt = selected_pair()?;
    let cursor = Some((current(&rt.state).unwrap().id(), 4800));
    let notes = published(&rt.state);
    let position = rt.state.position;
    for (focus, enabled) in [("notes-toolbar", true), ("notes-grid", false)] {
        rt.state.song.ctl.set_loop(Some((15601, 16275)), enabled)?;
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        rt.update(|s, tx| {
            s.notes.step_cursor = cursor;
            tx.focus(focus, true);
        });
        rt.frame(0.016);
        for (key, start) in [(rune::Key::PageDown, 15938), (rune::Key::PageUp, 15601)] {
            let event = rune::KeyEvent {
                key,
                mods: Mods {
                    shift: true,
                    ..Default::default()
                },
            };
            rt.key(event.clone());
            rt.key_up(event);
            rt.frame(0.016);
            assert_eq!(
                rt.state.song.doc().loop_range(),
                Some((Ticks(start), Ticks(16275)))
            );
            assert_eq!(rt.state.song.doc().loop_enabled(), enabled);
            assert_eq!(rt.state.position, position);
            assert_eq!(rt.state.notes.step_cursor, cursor);
            assert_eq!(published(&rt.state), notes);
            assert_pair_selected(&rt.state);
        }
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 2);
        assert!(rt.state.song.ctl.undo()?);
        assert_eq!(
            rt.state.song.doc().loop_range(),
            Some((Ticks(15938), Ticks(16275)))
        );
    }
    Ok(())
}

#[test]
fn notes_loop_scale_round_trips_exactly_and_keeps_redo_after_odd_refusal() -> anyhow::Result<()> {
    use rizz_core::Ticks;
    let mut rt = selected_pair()?;
    rt.state.song.ctl.set_loop(Some((15601, 16275)), false)?;
    let original = rt.state.song.doc().clone();
    let position = rt.state.position;
    let notes = published(&rt.state);
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    rt.update(|_, tx| tx.focus("notes-grid", true));
    rt.frame(0.016);
    let scale = |rt: &mut Runtime<Studio>, key| {
        let event = rune::KeyEvent {
            key,
            mods: Mods {
                ctrl: true,
                cmd: true,
                shift: true,
                ..Default::default()
            },
        };
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
    };
    scale(&mut rt, rune::Key::Down);
    let half = rt.state.song.doc().clone();
    assert_eq!(half.loop_range(), Some((Ticks(15601), Ticks(15938))));
    assert!(!half.loop_enabled());
    scale(&mut rt, rune::Key::Up);
    let full = rt.state.song.doc().clone();
    assert_eq!(full.loop_range(), original.loop_range());
    assert!(!full.loop_enabled());
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 2);
    assert_eq!(published(&rt.state), notes);
    assert_pair_selected(&rt.state);
    assert_eq!(rt.state.position, position);
    assert!(rt.state.song.ctl.undo()?);
    scale(&mut rt, rune::Key::Down);
    assert!(rt.state.notice.contains("337 ticks"));
    assert!(Arc::ptr_eq(&half, rt.state.song.doc()));
    assert!(rt.state.song.ctl.redo()?);
    assert!(Arc::ptr_eq(&full, rt.state.song.doc()));
    Ok(())
}

#[test]
fn notes_loop_shift_moves_only_the_stored_pass_from_grid_and_toolbar() -> anyhow::Result<()> {
    use rizz_core::Ticks;
    let mut rt = selected_pair()?;
    let source = current(&rt.state).unwrap().clone();
    let position = rt.state.position;
    let cursor = Some((source.id(), 4800));
    for (focus, direction, enabled, start, end) in [
        ("notes-grid", rune::Key::Right, false, 16274, 16948),
        ("notes-toolbar", rune::Key::Left, true, 14926, 15600),
    ] {
        rt.state.song.ctl.set_loop(Some((15600, 16274)), enabled)?;
        let doc = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        rt.update(|s, tx| {
            s.notes.step_cursor = cursor;
            tx.focus(focus, true);
        });
        rt.frame(0.016);
        let event = rune::KeyEvent {
            key: direction,
            mods: Mods {
                ctrl: true,
                cmd: true,
                shift: true,
                ..Default::default()
            },
        };
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
        assert_eq!(
            rt.state.song.doc().loop_range(),
            Some((Ticks(start), Ticks(end))),
            "{}",
            rt.state.notice
        );
        assert_eq!(rt.state.song.doc().loop_enabled(), enabled);
        assert!(rt.state.notice.contains("674 ticks"));
        assert_eq!(rt.state.position, position);
        assert_eq!(rt.state.notes.step_cursor, cursor);
        assert!(Arc::ptr_eq(current(&rt.state).unwrap(), &source));
        assert_pair_selected(&rt.state);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
    }
    Ok(())
}

#[test]
fn notes_loop_extend_keeps_outer_margins_and_enablement_in_one_edit() -> anyhow::Result<()> {
    use rizz_core::Ticks;
    let mut rt = selected_pair()?;
    let source = current(&rt.state).unwrap().clone();
    let position = rt.state.position;
    let cursor = Some((source.id(), 4800));
    let extend = |rt: &mut Runtime<Studio>| {
        let event = rune::KeyEvent {
            key: rune::Key::End,
            mods: Mods {
                ctrl: true,
                cmd: true,
                shift: true,
                ..Default::default()
            },
        };
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
    };
    rt.state.song.ctl.set_loop(None, false)?;
    rt.update(|s, tx| {
        s.notes.step_cursor = cursor;
        tx.focus("notes-grid", true);
    });
    rt.frame(0.016);
    let empty = rt.state.song.doc().clone();
    extend(&mut rt);
    assert!(rt.state.notice.contains("No stored loop"));
    assert!(Arc::ptr_eq(&empty, rt.state.song.doc()));
    for (a, b, enabled, start, end) in [
        (15601, 17000, false, 15600, 17000),
        (15000, 16273, true, 15000, 16274),
        (15800, 15900, false, 15600, 16274),
        (17000, 18000, true, 15600, 18000),
    ] {
        rt.state.song.ctl.set_loop(Some((a, b)), enabled)?;
        rt.frame(0.016);
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        extend(&mut rt);
        assert_eq!(
            rt.state.song.doc().loop_range(),
            Some((Ticks(start), Ticks(end)))
        );
        assert_eq!(rt.state.song.doc().loop_enabled(), enabled);
        let expanded = rt.state.song.doc().clone();
        extend(&mut rt);
        assert!(rt.state.notice.contains("already covers"));
        assert!(Arc::ptr_eq(&expanded, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        assert_eq!(rt.state.position, position);
        assert_eq!(rt.state.notes.step_cursor, cursor);
        assert_eq!(selected_note_index(&rt.state, &source), Some(1));
        assert_pair_selected(&rt.state);
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    }
    Ok(())
}

#[test]
fn notes_rehearsal_window_distinguishes_attacks_sustains_and_absent_bounds() -> anyhow::Result<()> {
    let mut rt = selected_pair()?;
    let source = current(&rt.state).unwrap().clone();
    let position = rt.state.position;
    rt.state.song.ctl.set_loop(None, false)?;
    rt.update(|_, tx| tx.focus("notes-grid", true));
    rt.frame(0.016);
    let choose = |rt: &mut Runtime<Studio>, key| {
        let doc = rt.state.song.doc().clone();
        let event = rune::KeyEvent {
            key,
            mods: Mods {
                ctrl: true,
                cmd: true,
                shift: true,
                ..Default::default()
            },
        };
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
        assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
        assert_eq!(rt.state.position, position);
        batch::indices(&rt.state, &source)
    };
    assert_eq!(choose(&mut rt, rune::Key::PageUp), [0, 1]);
    assert!(rt.state.notice.contains("Set a rehearsal loop"));
    rt.state.song.ctl.set_loop(Some((15600, 16274)), false)?;
    assert_eq!(choose(&mut rt, rune::Key::PageUp), [0, 1]);
    assert_eq!(selected_note_index(&rt.state, &source), Some(1));
    // First note releases at 15960. Second attacks at 16080.
    rt.state.song.ctl.set_loop(Some((15959, 16080)), false)?;
    assert!(choose(&mut rt, rune::Key::PageUp).is_empty());
    assert_eq!(choose(&mut rt, rune::Key::PageDown), [0]);
    rt.state.song.ctl.set_loop(Some((15960, 16081)), true)?;
    assert_eq!(choose(&mut rt, rune::Key::PageDown), [1]);
    assert_eq!(choose(&mut rt, rune::Key::PageUp), [1]);
    Ok(())
}

#[test]
fn notes_loop_slipped_selection_reports_partial_and_refuses_hidden_only() -> anyhow::Result<()> {
    use rizz_core::{Ticks, edit::TrimEdge};
    let mut rt = studio_runtime()?;
    let clip = current(&rt.state).unwrap().clone();
    rt.state
        .song
        .ctl
        .trim_clip(clip.id(), TrimEdge::End, 300 - clip.length().get())?;
    rt.state.song.ctl.slip_clip(clip.id(), 360)?;
    rt.state.song.ctl.set_loop(Some((120, 480)), false)?;
    rt.frame(0.);
    rt.update(|s, tx| {
        super::select(s, 1);
        tx.focus("notes-grid", true);
    });
    rt.frame(0.016);
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    key(&mut rt, rune::Key::Text("l".into()));
    assert!(rt.state.notice.contains("outside the played clip"));
    super::loop_selection(&mut rt.state, true);
    assert!(rt.state.notice.contains("outside the played clip"));
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    rt.update(|s, _| {
        let source = current(s).unwrap().clone();
        batch::toggle(s, &source, 0);
    });
    rt.frame(0.016);
    super::loop_selection(&mut rt.state, true);
    assert_eq!(
        rt.state.song.doc().loop_range(),
        Some((Ticks(120), Ticks(15600)))
    );
    assert!(!rt.state.song.doc().loop_enabled());
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    key(&mut rt, rune::Key::Text("l".into()));
    // Source [360,660) intersects [240,600) only. The attack at 720
    // must not stretch the loop to the full placement.
    assert!(rt.state.notice.contains("1/2 notes played · 1 shortened"));
    assert_eq!(
        super::compare_rehearsal(&rt.state)?,
        "Loop exact · 1 play · 1 hidden · 1 shortened"
    );
    assert_eq!(
        rt.state.song.doc().loop_range(),
        Some((Ticks(15360), Ticks(15600)))
    );
    assert!(rt.state.song.doc().loop_enabled());
    assert!(batch::select_loop(&mut rt.state, true)?.starts_with("0 attacks"));
    assert!(batch::select_loop(&mut rt.state, false)?.starts_with("1 sounding"));
    assert_eq!(batch::indices(&rt.state, current(&rt.state).unwrap()), [0]);
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[test]
fn scale_key_keeps_group_and_chromatic_input_after_draft_blur() -> anyhow::Result<()> {
    use super::Scale;
    let mut rt = select_pair_in(super::tests::studio_runtime_sized(1280., 620.)?)?;
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let original = published(&rt.state);
    let key_of = |s: &Studio| {
        let grid = Controller::midi_grid(current(s).unwrap()).unwrap();
        (grid.root, grid.scale)
    };
    assert_eq!(key_of(&rt.state), (6, Scale::Minor));
    open_edits(&mut rt);
    rt.click("notes-length");
    rt.frame(0.016);
    rt.paste("78");
    rt.frame(0.016);
    rt.click("notes-scale");
    rt.frame(0.016);
    assert!(rt.find("notes-length-entry").is_none());
    assert_eq!(key_of(&rt.state), (6, Scale::Dorian));
    assert_pair_selected(&rt.state);
    rt.update(|s, tx| {
        s.notes.toolbar_cursor = Some("notes-scale-root".into());
        tx.focus("notes-toolbar", true);
    });
    rt.frame(0.016);
    key(&mut rt, rune::Key::Enter);
    assert_eq!(key_of(&rt.state), (7, Scale::Dorian));
    assert_pair_selected(&rt.state);
    assert_eq!(published(&rt.state), original);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 2);
    // C sharp is outside G Dorian. Highlighting never snaps the click.
    rt.click(&cell_key(&rt.state, 61, 0));
    rt.frame(0.016);
    assert_eq!(published(&rt.state).last(), Some(&(61, 0, 240, 96)));
    Ok(())
}

#[test]
fn onset_range_selects_archived_attacks_without_moving_transport_or_writing() -> anyhow::Result<()>
{
    let mut rt = selected_pair()?;
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let position = rt.state.position;
    let open = |rt: &mut Runtime<Studio>| {
        rt.update(|_, tx| tx.focus("notes-grid", true));
        rt.frame(0.016);
        let event = rune::KeyEvent {
            key: rune::Key::Command('g'),
            mods: Mods {
                ctrl: true,
                cmd: true,
                shift: true,
                ..Default::default()
            },
        };
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
        assert!(rt.find("notes-onsets-entry").is_some());
    };
    let submit = |rt: &mut Runtime<Studio>, text: &str| {
        key(rt, rune::Key::Command('a'));
        rt.paste(text);
        rt.frame(0.016);
        key(rt, rune::Key::Enter);
    };
    open(&mut rt);
    for bad in ["0", "0 0", "720 240", "-2 960", "1 15361", "1 2 3", "0 9.5"] {
        submit(&mut rt, bad);
        assert_pair_selected(&rt.state);
        assert!(rt.find("notes-onsets-entry").is_some());
    }
    submit(&mut rt, "7920 11520");
    let source = current(&rt.state).unwrap();
    assert_eq!(
        batch::indices(&rt.state, source),
        [9, 10, 11, 12, 13, 14, 15]
    );
    assert_eq!(selected_note_index(&rt.state, source), Some(9));
    open(&mut rt);
    submit(&mut rt, "241 720"); // held first note; next attack is at the exclusive end
    assert!(batch::indices(&rt.state, current(&rt.state).unwrap()).is_empty());
    assert_eq!(rt.state.position, position);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    open(&mut rt);
    rt.update(|s, _| {
        s.song.ctl.set_pan(before.tracks()[0].id(), 0.25).unwrap();
        assert!(s.song.ctl.undo().unwrap());
    });
    rt.settle_all();
    rt.frame(0.016);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert!(rt.find("notes-onsets-entry").is_none());
    Ok(())
}

#[test]
fn ratchet_note_uneven_gates_keep_last_release_and_one_undo() -> anyhow::Result<()> {
    let mut rt = studio_runtime()?;
    rt.frame(0.);
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let mut expected = published(&rt.state);
    assert_eq!(expected[1], (66, 720, 194, 96));
    expected[1] = (66, 720, 65, 96);
    expected.extend([(66, 785, 65, 96), (66, 850, 64, 96)]);
    rt.click(&cell_key(&rt.state, 66, 720));
    rt.update(|_, tx| tx.focus("notes-grid", true));
    rt.frame(0.016);
    key(&mut rt, rune::Key::Text("i".into()));
    assert!(rt.find("notes-ratchet-entry").is_some());
    for bad in ["0", "1", "195", "2.5", "3 1", "18446744073709551615"] {
        key(&mut rt, rune::Key::Command('a'));
        rt.paste(bad);
        rt.frame(0.016);
        assert!(rt.find("roll-repeat-ghost-0").is_none());
        key(&mut rt, rune::Key::Enter);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    }
    key(&mut rt, rune::Key::Command('a'));
    rt.paste("3");
    rt.frame(0.016);
    for i in 0..3 {
        assert!(rt.find(&format!("roll-repeat-ghost-{i}")).is_some());
    }
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    key(&mut rt, rune::Key::Enter);
    assert_eq!(published(&rt.state), expected);
    assert_eq!(
        selected_note_index(&rt.state, current(&rt.state).unwrap()),
        Some(1)
    );
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[test]
fn ratchet_note_gate_keeps_attacks_and_previews_actual_releases() -> anyhow::Result<()> {
    let mut rt = studio_runtime()?;
    rt.frame(0.);
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let mut expected = published(&rt.state);
    assert_eq!(expected[0], (64, 240, 360, 87));
    expected[0].2 = 60;
    expected.extend([(64, 360, 60, 87), (64, 480, 60, 87)]);
    rt.click(&cell_key(&rt.state, 64, 240));
    rt.update(|_, tx| tx.focus("notes-grid", true));
    rt.frame(0.016);
    key(&mut rt, rune::Key::Text("i".into()));
    for bad in [
        "3 0", "3 0/2", "3 3/0", "3 5/4", "3 1/7", "7 1/2", "3 1/2 x", "3 1/2/3",
    ] {
        key(&mut rt, rune::Key::Command('a'));
        rt.paste(bad);
        rt.frame(0.016);
        assert!(rt.find("roll-repeat-ghost-0").is_none(), "{bad}");
        key(&mut rt, rune::Key::Enter);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()), "{bad}");
        assert!(rt.find("notes-ratchet-entry").is_some());
    }
    key(&mut rt, rune::Key::Command('a'));
    rt.paste("3 1/2");
    rt.frame(0.016);
    assert!(rt.elements().iter().any(|e| !e.exiting
        && matches!(
            e.text.as_deref(),
            Some("First release 300 · last release 540" | "Off 300 → 540")
        )));
    assert!(rt.find("roll-repeat-ghost-2").is_some());
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    key(&mut rt, rune::Key::Enter);
    assert_eq!(published(&rt.state), expected);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[test]
fn ratchet_note_preflight_protects_slips_capacity_and_stationary_releases() -> anyhow::Result<()> {
    let rt = studio_runtime()?;
    let mut grid = Controller::midi_grid(current(&rt.state).unwrap())?;
    let note = grid.notes[1];
    grid.notes = vec![note];
    // A shorter gate cannot license rewriting an archived note that
    // straddles either cut. A residual tick must also divide exactly.
    assert!(grid.gated_ratchet_plan(0, 721..914, 2, (1, 97)).is_err());
    assert!(grid.gated_ratchet_plan(0, 720..913, 2, (1, 97)).is_err());
    assert!(grid.gated_ratchet_plan(0, 720..914, 3, (1, 2)).is_err());
    let strikes = grid.gated_ratchet_plan(0, 720..914, 2, (1, 97))?;
    assert_eq!(
        strikes
            .iter()
            .map(|s| (s.start, s.duration))
            .collect::<Vec<_>>(),
        [(720, 1), (817, 1)]
    );
    assert!(grid.ratchet_plan(0, 721..914, 3).is_err());
    assert!(grid.ratchet_plan(0, 720..913, 3).is_err());
    assert!(grid.ratchet_plan(0, 720..914, usize::MAX).is_err());
    grid.notes.push(super::MidiNote {
        start: 780,
        duration: 6,
        ..note
    });
    assert!(grid.ratchet_plan(0, 720..914, 3).is_err());
    grid.notes[1].duration = 5;
    assert_eq!(grid.ratchet_plan(0, 720..914, 3)?.len(), 3);
    grid.notes[1].start = 719;
    assert!(grid.ratchet_plan(0, 720..914, 3).is_err());
    grid.notes[1].key = 65;
    grid.notes.resize(4095, super::MidiNote { key: 65, ..note });
    assert!(grid.ratchet_plan(0, 720..914, 3).is_err());
    assert_eq!(grid.ratchet_plan(0, 720..914, 2)?.len(), 2);
    Ok(())
}

#[test]
fn repeat_notes_velocity_preview_rejects_one_outlier_before_writing() -> anyhow::Result<()> {
    let mut rt = selected_pair()?;
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let mut expected = published(&rt.state);
    expected.extend([
        (64, 1200, 360, 82),
        (66, 1680, 194, 91),
        (64, 2160, 360, 77),
        (66, 2640, 194, 86),
    ]);
    rt.update(|_, tx| tx.focus("notes-grid", true));
    rt.frame(0.016);
    key(&mut rt, rune::Key::Text("r".into()));
    // The first copy fits. In copy two only the louder note reaches 128
    // on the way up, or only the softer note falls below 1 on the way down.
    for text in ["2 1 +16", "2 1 -44"] {
        key(&mut rt, rune::Key::Command('a'));
        rt.paste(text);
        rt.frame(0.016);
        assert!(rt.find("roll-repeat-ghost-0").is_none());
        key(&mut rt, rune::Key::Enter);
        assert!(rt.state.notice.contains("Repeat 2"));
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    }
    key(&mut rt, rune::Key::Command('a'));
    rt.paste("2 1 -5");
    rt.frame(0.016);
    let header = rt
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some("notes-preview-header"))
        .unwrap();
    assert!(
        header.rect[2] >= 160.,
        "velocity ranges must fit: {:?}",
        header.rect
    );
    assert!(rt.elements().iter().any(|e| !e.exiting
        && matches!(
            e.text.as_deref(),
            Some("Vel 82–91 → 77–86" | "First velocity 82–91 · last 77–86")
        )));
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    key(&mut rt, rune::Key::Enter);
    assert_eq!(published(&rt.state), expected);
    assert_pair_selected(&rt.state);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[test]
fn repeat_notes_previews_only_writable_groups_and_expires_on_undo() -> anyhow::Result<()> {
    let mut rt = selected_pair()?;
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let mut expected = published(&rt.state);
    expected.extend([
        (64, 1200, 360, 87),
        (66, 1680, 194, 96),
        (64, 2160, 360, 87),
        (66, 2640, 194, 96),
    ]);
    let open = |rt: &mut Runtime<Studio>| {
        rt.update(|_, tx| tx.focus("notes-grid", true));
        rt.frame(0.016);
        key(rt, rune::Key::Text("r".into()));
        assert!(rt.find("notes-repeat-entry").is_some());
    };
    open(&mut rt);
    // Interval 1.75 meets an existing F# at 2400, after a clear E.
    for bad in ["1 1.75", "2 0.001", "0 1", "2 9", "1 9223372036854775807.5"] {
        key(&mut rt, rune::Key::Command('a'));
        rt.paste(bad);
        rt.frame(0.016);
        assert!(rt.find("roll-repeat-ghost-0").is_none());
        key(&mut rt, rune::Key::Enter);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    }
    assert!(!rt.state.notice.is_empty());
    key(&mut rt, rune::Key::Command('a'));
    rt.paste("2 1");
    rt.frame(0.016);
    assert!(rt.state.notice.is_empty());
    for i in 0..4 {
        assert!(rt.find(&format!("roll-repeat-ghost-{i}")).is_some());
    }
    rt.update(|s, _| s.song.ctl.begin_gesture("Pending gain"));
    rt.frame(0.016);
    assert!(rt.find("roll-repeat-ghost-0").is_none());
    key(&mut rt, rune::Key::Enter);
    assert!(rt.state.notice.contains("pending"));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    rt.update(|s, _| s.song.ctl.end_gesture());
    rt.frame(0.016);
    key(&mut rt, rune::Key::Escape);
    open(&mut rt);
    rt.paste("2 1");
    rt.frame(0.016);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    key(&mut rt, rune::Key::Enter);
    assert_eq!(published(&rt.state), expected);
    assert_pair_selected(&rt.state);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));

    let mut rt = selected_pair()?;
    let original = rt.state.song.doc().clone();
    open(&mut rt);
    rt.paste("1 1.25");
    rt.frame(0.016);
    assert!(rt.find("roll-repeat-ghost-1").is_some());
    let clip = current(&rt.state).unwrap().clone();
    rt.state.song.ctl.insert_note(&clip, 0, 41, 12, 100)?;
    assert!(rt.state.song.ctl.undo()?);
    key(&mut rt, rune::Key::Enter);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().redo_len(), 1);
    Ok(())
}

#[test]
fn split_notes_at_step_keeps_both_halves_and_stationary_selection() -> anyhow::Result<()> {
    let mut rt = selected_pair()?;
    let original = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let mut expected = published(&rt.state);
    let count = expected.len();
    expected[0].2 = 240;
    expected.push((64, 480, 120, 87));
    let cursor = Some((current(&rt.state).unwrap().id(), 480));
    rt.state.notes.step_cursor = cursor;
    rt.update(|_, tx| tx.focus("notes-grid", true));
    rt.frame(0.016);
    for _ in 0..2 {
        let event = rune::KeyEvent {
            key: rune::Key::Command('b'),
            mods: Mods {
                ctrl: true,
                cmd: true,
                shift: true,
                ..Default::default()
            },
        };
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
        assert_eq!(published(&rt.state), expected);
        let source = current(&rt.state).unwrap();
        assert_eq!(batch::indices(&rt.state, source), [0, 1, count]);
        assert_eq!(selected_note_index(&rt.state, source), Some(1));
        assert_eq!(rt.state.notes.step_cursor, cursor);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    }
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    Ok(())
}

#[test]
fn staccato_period_previews_each_release_and_rebinds_the_selection_once() -> anyhow::Result<()> {
    let mut rt = selected_pair()?;
    let original = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let grid = Controller::midi_grid(current(&rt.state).unwrap())?;
    let mut expected = published(&rt.state);
    rt.update(|_, tx| tx.focus("notes-grid", true));
    rt.frame(0.016);
    key(&mut rt, rune::Key::Text(".".into()));
    assert!(rt.find("notes-staccato-entry").is_some());
    assert!(rt.find("roll-repeat-ghost-0").is_some());
    let preview = super::length::preview(&rt.state, &grid).unwrap();
    assert_eq!((preview[0].duration, preview[1].duration), (180, 97));
    for bad in ["0", "100%", "50.5", "-2", "1%%"] {
        key(&mut rt, rune::Key::Command('a'));
        rt.paste(bad);
        rt.frame(0.016);
        assert!(super::length::preview(&rt.state, &grid).is_none());
        key(&mut rt, rune::Key::Enter);
        assert!(rt.find("notes-staccato-entry").is_some());
        assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    }
    key(&mut rt, rune::Key::Command('a'));
    rt.paste("25%");
    rt.frame(0.016);
    let preview = super::length::preview(&rt.state, &grid).unwrap();
    assert_eq!(
        super::length::preview_caption(&rt.state, &preview)
            .unwrap()
            .0,
        "25% · 48–90t"
    );
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    key(&mut rt, rune::Key::Enter);
    expected[0].2 = 90;
    expected[1].2 = 48;
    assert_eq!(published(&rt.state), expected);
    assert_pair_selected(&rt.state);
    assert_eq!(
        selected_note_index(&rt.state, current(&rt.state).unwrap()),
        Some(1)
    );
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    assert!(rt.state.song.ctl.undo()? && Arc::ptr_eq(&original, rt.state.song.doc()));
    Ok(())
}

#[test]
fn staccato_button_cancels_and_rejects_stale_selection_or_revision() -> anyhow::Result<()> {
    let mut rt = select_pair_in(super::tests::studio_runtime_sized(1440., 620.)?)?;
    open_edits(&mut rt);
    let original = rt.state.song.doc().clone();
    let clip = current(&rt.state).unwrap().clone();
    let open = |rt: &mut Runtime<Studio>| {
        rt.click("notes-staccato");
        rt.frame(0.016);
        assert!(rt.find("notes-staccato-entry").is_some());
    };
    open(&mut rt);
    key(&mut rt, rune::Key::Escape);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    open(&mut rt);
    rt.state.notes.batch.clear(); // Primary remains, but its partner was deselected.
    key(&mut rt, rune::Key::Enter);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    open(&mut rt);
    rt.state.song.ctl.insert_note(&clip, 0, 41, 12, 100)?;
    assert!(rt.state.song.ctl.undo()?);
    key(&mut rt, rune::Key::Enter);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().redo_len(), 1);
    Ok(())
}

#[test]
fn legato_shortcut_joins_selected_releases_in_one_undo() -> anyhow::Result<()> {
    let mut rt = selected_pair()?;
    let original = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let mut expected = published(&rt.state);
    // Night Market: E4 at 240 recurs at 7920, F#4 at 720 recurs at 2400.
    expected[0].2 = 7680;
    expected[1].2 = 1680;
    rt.update(|_, tx| tx.focus("notes-grid", true));
    rt.frame(0.016);
    for _ in 0..2 {
        let shortcut = rune::KeyEvent {
            key: rune::Key::Command('l'),
            mods: Mods {
                ctrl: true,
                cmd: true,
                shift: true,
                ..Default::default()
            },
        };
        rt.key(shortcut.clone());
        rt.key_up(shortcut);
        rt.frame(0.016);
        assert_eq!(published(&rt.state), expected);
        assert_pair_selected(&rt.state);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    }
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    Ok(())
}

#[test]
fn notes_accent_counts_attacks_once_and_refuses_a_late_overflow() -> anyhow::Result<()> {
    let mut rt = studio_runtime()?;
    let n = published(&rt.state).len();
    // Append a double of step two before a voice belonging to step one.
    for (start, pitch, velocity) in [(720, 66, 117), (240, 60, 40), (721, 67, 88)] {
        let source = current(&rt.state).unwrap().clone();
        rt.state
            .song
            .ctl
            .insert_note(&source, start, pitch, 120, velocity)?;
    }
    rt.frame(0.);
    rt.update(|s, tx| {
        super::select(s, 0);
        let source = current(s).unwrap().clone();
        for i in [n + 2, 1, n + 1, n] {
            batch::toggle(s, &source, i);
        }
        tx.focus("notes-grid", true);
    });
    rt.frame(0.016);
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let mut expected = published(&rt.state);
    let grid = Controller::midi_grid(current(&rt.state).unwrap())?;
    let group = [n + 2, 1, n + 1, 0, n];
    assert_eq!(grid.accent_plan(&group, 3, -87)?, [(n + 2, 1)]);
    assert_eq!(
        grid.accent_plan(&group, 1, -39)?,
        [(0, 48), (n + 1, 1), (1, 57), (n, 78), (n + 2, 49)]
    );
    assert!(grid.accent_plan(&[0, 0], 1, 1).is_err());
    assert!(grid.accent_plan(&group, 1, i16::MIN).is_err());
    let open = |rt: &mut Runtime<Studio>| {
        let event = rune::KeyEvent {
            key: rune::Key::Command('h'),
            mods: Mods {
                ctrl: true,
                cmd: true,
                shift: true,
                ..Default::default()
            },
        };
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
        assert!(
            rt.find("notes-accent-entry").is_some(),
            "{}",
            rt.state.notice
        );
    };
    open(&mut rt);
    for bad in [
        "0 +5",
        "1 0",
        "4 +1",
        "2 +11",
        "2 -96",
        "2 32767",
        "2 1.5",
        "2 +1 extra",
    ] {
        key(&mut rt, rune::Key::Command('a'));
        rt.paste(bad);
        rt.frame(0.016);
        assert!(super::length::preview(&rt.state, &grid).is_none());
        key(&mut rt, rune::Key::Enter);
        assert!(rt.find("notes-accent-entry").is_some());
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    }
    key(&mut rt, rune::Key::Escape);
    open(&mut rt);
    rt.paste("2 +10");
    rt.frame(0.016);
    let preview = super::length::preview(&rt.state, &grid).unwrap();
    assert_eq!(
        preview.iter().map(|n| n.velocity).collect::<Vec<_>>(),
        [106, 127]
    );
    assert_eq!(
        super::length::preview_caption(&rt.state, &preview)
            .unwrap()
            .0,
        "2 · Vel 106–127"
    );
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    key(&mut rt, rune::Key::Enter);
    expected[1].3 = 106;
    expected[n].3 = 127;
    assert_eq!(published(&rt.state), expected);
    let clip = current(&rt.state).unwrap();
    assert_eq!(batch::indices(&rt.state, clip), [0, 1, n, n + 1, n + 2]);
    assert_eq!(selected_note_index(&rt.state, clip), Some(n));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[test]
fn strum_chord_keeps_doubles_and_releases_or_refuses_every_voice() -> anyhow::Result<()> {
    let mut rt = studio_runtime()?;
    let n = published(&rt.state).len();
    // The low voice is appended last; both E4s must rank by recipe index.
    for (at, pitch, duration) in [(240, 64, 120), (240, 60, 360), (0, 64, 180)] {
        let source = current(&rt.state).unwrap().clone();
        rt.state
            .song
            .ctl
            .insert_note(&source, at, pitch, duration, 80)?;
    }
    rt.frame(0.);
    rt.update(|s, tx| {
        super::select(s, n);
        batch::gather(s);
        tx.focus("notes-grid", true);
    });
    rt.frame(0.016);
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let mut expected = published(&rt.state);
    let event = rune::KeyEvent {
        key: rune::Key::Command('r'),
        mods: Mods {
            ctrl: true,
            cmd: true,
            shift: true,
            ..Default::default()
        },
    };
    rt.key(event.clone());
    rt.key_up(event);
    rt.frame(0.016);
    assert!(rt.find("notes-strum-entry").is_some());
    for bad in ["0", "1.5", "60", "-31", "-121", "9223372036854775807"] {
        key(&mut rt, rune::Key::Command('a'));
        rt.paste(bad);
        rt.frame(0.016);
        assert!(rt.find("roll-repeat-ghost-0").is_none());
        key(&mut rt, rune::Key::Enter);
        assert!(rt.find("notes-strum-entry").is_some());
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    }
    key(&mut rt, rune::Key::Command('a'));
    rt.paste("-30");
    rt.frame(0.016);
    let grid = Controller::midi_grid(current(&rt.state).unwrap())?;
    let preview = super::length::preview(&rt.state, &grid).unwrap();
    assert_eq!(
        super::length::preview_caption(&rt.state, &preview)
            .unwrap()
            .0,
        "180 → 240"
    );
    assert_eq!(
        preview.iter().map(|n| n.start).collect::<Vec<_>>(),
        [210, 180, 240]
    );
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    key(&mut rt, rune::Key::Enter);
    expected[0] = (64, 210, 390, 87);
    expected[n] = (64, 180, 180, 80);
    assert_eq!(published(&rt.state), expected);
    let source = current(&rt.state).unwrap();
    assert_eq!(batch::indices(&rt.state, source), [0, n, n + 1]);
    assert_eq!(selected_note_index(&rt.state, source), Some(n));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    let positive = grid.strum_plan(&[n, n + 1, 0], 180..600, 30)?;
    assert_eq!(
        positive
            .iter()
            .map(|n| (n.start, n.duration))
            .collect::<Vec<_>>(),
        [(300, 60), (240, 360), (270, 330)]
    );
    assert!(grid.strum_plan(&[n, n + 1, 0], 181..600, -30).is_err());
    assert!(grid.strum_plan(&[n, n + 1, 0], 180..599, 30).is_err());
    assert!(grid.strum_plan(&[n, n + 2], 0..600, 30).is_err());
    Ok(())
}

#[test]
fn phrase_end_preview_aligns_last_release_without_snapping_pickup() -> anyhow::Result<()> {
    let mut rt = selected_pair()?;
    let source = current(&rt.state).unwrap().clone();
    let original = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let mut expected = published(&rt.state);
    // Written [240,914) -> [766,1440), even though Snap is 240 ticks.
    expected[0].1 = 766;
    expected[1].1 = 1246;
    let arm = |rt: &mut Runtime<Studio>| {
        rt.update(|s, tx| {
            s.notes.step_cursor = Some((source.id(), 1440));
            tx.focus("notes-grid", true);
        });
        rt.frame(0.016);
        let event = rune::KeyEvent {
            key: rune::Key::Command('f'),
            mods: Mods {
                ctrl: true,
                cmd: true,
                shift: true,
                ..Default::default()
            },
        };
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
        assert!(rt.find("notes-apply-move").is_some(), "{}", rt.state.notice);
        assert!(rt.state.notice.contains("+526 ticks · last release 1440"));
        assert!(rt.find("roll-repeat-ghost-1").is_some());
        assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    };
    arm(&mut rt);
    key(&mut rt, rune::Key::Escape);
    assert_pair_selected(&rt.state);
    arm(&mut rt);
    rt.update(|s, _| s.notes.step_cursor = Some((source.id(), 1200)));
    rt.frame(0.016);
    assert!(rt.find("notes-apply-move").is_none());
    arm(&mut rt);
    key(&mut rt, rune::Key::Enter);
    assert_eq!(published(&rt.state), expected);
    assert_pair_selected(&rt.state);
    assert_eq!(
        selected_note_index(&rt.state, current(&rt.state).unwrap()),
        Some(1)
    );
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    Ok(())
}

#[test]
fn phrase_end_uses_longest_hold_and_accepts_exclusive_right_edge() -> anyhow::Result<()> {
    let rt = studio_runtime()?;
    let mut grid = Controller::midi_grid(current(&rt.state).unwrap())?;
    let template = grid.notes[0];
    let note = |start, duration| super::MidiNote {
        start,
        duration,
        ..template
    };
    grid.notes = vec![
        note(700, 80),
        note(500, 400),
        note(700, 80),
        note(300, 150),
        note(1300, 100),
    ];
    let group = &[2, 1, 0];
    let (at, moved) = grid.phrase_end_plan(group, 400..1300, 1300)?;
    assert_eq!(at, 900);
    assert_eq!(moved, [note(1100, 80), note(900, 400), note(1100, 80)]);
    // [450,850) abuts a stationary hold; one tick earlier overlaps it.
    assert_eq!(grid.phrase_end_plan(group, 400..1300, 850)?.0, 450);
    for end in [i64::MIN, 400, 799, 849, 900, 1301, i64::MAX] {
        assert!(
            grid.phrase_end_plan(group, 400..1300, end).is_err(),
            "{end}"
        );
    }
    assert!(grid.phrase_end_plan(group, 501..1300, 1300).is_err());
    assert!(grid.phrase_end_plan(group, 400..899, 850).is_err());
    assert!(grid.phrase_end_plan(&[1, 1], 400..1300, 1300).is_err());
    Ok(())
}

#[test]
fn notes_loop_copy_earlier_previews_and_preserves_original_selection() -> anyhow::Result<()> {
    let mut rt = selected_pair()?;
    let source = current(&rt.state).unwrap().clone();
    batch::edit_selection(&mut rt.state, &source, |ctl, indices| {
        ctl.move_phrase_to(&source, indices, 914)
    });
    assert_pair_selected(&rt.state);
    rt.state.song.ctl.set_loop(Some((16274, 16948)), false)?;
    let position = rt.state.position;
    let original = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let mut expected = published(&rt.state);
    expected.extend([(64, 240, 360, 87), (66, 720, 194, 96)]);
    for confirm in [false, true] {
        rt.update(|_, tx| tx.focus("notes-grid", true));
        rt.frame(0.016);
        let event = rune::KeyEvent {
            key: rune::Key::Command('W'),
            mods: Mods {
                ctrl: true,
                cmd: true,
                shift: true,
                ..Default::default()
            },
        };
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
        assert!(
            rt.find("notes-apply-loop-copy").is_some(),
            "{}",
            rt.state.notice
        );
        assert!(rt.find("roll-repeat-ghost-1").is_some());
        assert!(rt.state.notice.contains("-674 ticks"));
        assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
        key(
            &mut rt,
            if confirm {
                rune::Key::Enter
            } else {
                rune::Key::Escape
            },
        );
        assert_pair_selected(&rt.state);
    }
    assert_eq!(published(&rt.state), expected);
    assert_eq!(rt.state.position, position);
    assert!(!rt.state.song.doc().loop_enabled());
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    Ok(())
}

#[test]
fn notes_loop_copy_previews_irregular_pass_and_expires_on_undo() -> anyhow::Result<()> {
    let mut rt = selected_pair()?;
    rt.state.song.ctl.set_loop(Some((15600, 16274)), false)?;
    let original = rt.state.song.doc().clone();
    let position = rt.state.position;
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let mut expected = published(&rt.state);
    expected.extend([(64, 914, 360, 87), (66, 1394, 194, 96)]);
    let preview = |rt: &mut Runtime<Studio>| {
        rt.update(|_, tx| tx.focus("notes-grid", true));
        rt.frame(0.016);
        let event = rune::KeyEvent {
            key: rune::Key::Command('d'),
            mods: Mods {
                ctrl: true,
                cmd: true,
                shift: true,
                ..Default::default()
            },
        };
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
        assert!(
            rt.find("notes-apply-loop-copy").is_some(),
            "{}",
            rt.state.notice
        );
        assert!(rt.find("roll-repeat-ghost-1").is_some());
        assert!(rt.state.notice.contains("+674 ticks"));
        assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    };
    preview(&mut rt);
    key(&mut rt, rune::Key::Escape);
    assert_pair_selected(&rt.state);
    preview(&mut rt);
    rt.state.song.ctl.shift_loop_pass(true)?;
    assert!(rt.state.song.ctl.undo()?);
    rt.settle_all();
    rt.frame(0.016);
    assert!(rt.find("notes-apply-loop-copy").is_none());
    preview(&mut rt);
    key(&mut rt, rune::Key::Enter);
    assert_eq!(published(&rt.state), expected);
    assert_pair_selected(&rt.state);
    assert_eq!(rt.state.position, position);
    assert!(!rt.state.song.doc().loop_enabled());
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    Ok(())
}

#[test]
fn phrase_move_preview_cancel_and_commit_preserve_offsets_and_selection() -> anyhow::Result<()> {
    let mut rt = selected_pair()?;
    let original = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let id = current(&rt.state).unwrap().id();
    let mut expected = published(&rt.state);
    expected[0].1 = 960;
    expected[1].1 = 1440;
    let arm = |rt: &mut Runtime<Studio>| {
        rt.update(|s, tx| {
            s.notes.step_cursor = Some((id, 960));
            tx.focus("notes-grid", true);
        });
        rt.frame(0.016);
        let event = rune::KeyEvent {
            key: rune::Key::Command('m'),
            mods: Mods {
                ctrl: true,
                cmd: true,
                shift: true,
                ..Default::default()
            },
        };
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
        assert!(rt.find("notes-apply-move").is_some(), "{}", rt.state.notice);
        assert!(rt.state.notice.contains("+720 ticks"));
        assert!(rt.find("roll-repeat-ghost-1").is_some());
        assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    };
    arm(&mut rt);
    key(&mut rt, rune::Key::Escape);
    assert_pair_selected(&rt.state);
    arm(&mut rt);
    rt.update(|s, _| s.notes.step_cursor = Some((id, 1200)));
    rt.settle_all();
    rt.frame(0.016);
    assert!(rt.find("notes-apply-move").is_none());
    arm(&mut rt);
    key(&mut rt, rune::Key::Enter);
    assert_eq!(published(&rt.state), expected);
    assert_pair_selected(&rt.state);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    Ok(())
}

#[test]
fn phrase_move_rejects_crossing_holds_and_preserves_internal_doubles() -> anyhow::Result<()> {
    let rt = studio_runtime()?;
    let mut grid = Controller::midi_grid(current(&rt.state).unwrap())?;
    let template = grid.notes[0];
    let note = |start, duration| super::MidiNote {
        start,
        duration,
        ..template
    };
    grid.notes = vec![
        note(1000, 50),
        note(1000, 70),
        note(920, 80),
        note(0, 500),
        note(650, 100),
    ];
    let moved = grid.phrase_move_plan(&[0, 2, 1], 300..1600, 500)?;
    assert_eq!(moved, [note(580, 50), note(500, 80), note(580, 70)]);
    for target in [299, 499, 501, 650, 920, 1451, i64::MAX] {
        assert!(
            grid.phrase_move_plan(&[0, 2, 1], 300..1600, target)
                .is_err(),
            "{target}"
        );
    }
    assert!(grid.phrase_move_plan(&[0, 2, 1], 921..1600, 1200).is_err());
    assert!(grid.phrase_move_plan(&[0, 0], 300..1600, 1200).is_err());
    Ok(())
}

#[test]
fn duration_pickup_refuses_unsupported_primary_without_using_other_voices() -> anyhow::Result<()> {
    let mut rt = selected_pair()?;
    let original = rt.state.song.doc().clone();
    let id = current(&rt.state).unwrap().id();
    rt.state.notes.step_cursor = Some((id, 12_000));
    rt.state.notes.step_duration = Some(320);
    rt.state.notes.gate = super::Gate::Half;
    rt.update(|_, tx| tx.focus("notes-grid", true));
    rt.frame(0.016);
    key(&mut rt, rune::Key::Text("q".into()));
    assert!(rt.state.notice.contains("194 ticks"), "{}", rt.state.notice);
    assert_pair_selected(&rt.state);
    assert_eq!(rt.state.notes.step_cursor, Some((id, 12_000)));
    assert_eq!(rt.state.notes.step_duration, Some(320));
    assert_eq!(rt.state.notes.gate.fraction(), (1, 2));
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    Ok(())
}

#[test]
fn step_pick_uses_primary_and_preserves_phrase_and_cursor() -> anyhow::Result<()> {
    let mut rt = selected_pair()?;
    let original = rt.state.song.doc().clone();
    let id = current(&rt.state).unwrap().id();
    rt.state.notes.step_cursor = Some((id, 12_000));
    rt.state.notes.step_duration = Some(240);
    rt.state.notes.step_octave = -1;
    rt.update(|_, tx| tx.focus("notes-grid", true));
    rt.frame(0.016);
    key(&mut rt, rune::Key::Text("p".into()));
    assert_pair_selected(&rt.state);
    assert_eq!(rt.state.notes.step_cursor, Some((id, 12_000)));
    assert_eq!(rt.state.notes.step_duration, Some(240));
    assert_eq!(rt.state.notes.step_octave, 0);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    rt.click(super::STEP_MODE);
    rt.frame(0.016);
    rt.click("notes-step-insert");
    rt.frame(0.016);
    assert_eq!(published(&rt.state).last(), Some(&(66, 12_000, 240, 96)));
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    Ok(())
}

#[test]
fn exact_length_group_uses_tightest_release_and_one_undo() -> anyhow::Result<()> {
    let mut rt = selected_pair()?;
    open_edits(&mut rt);
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let mut expected = published(&rt.state);
    rt.click("notes-length");
    rt.frame(0.016);
    assert!(rt.find("notes-length-entry").is_some());
    // 15360 - 720 = 14640: the first note could fit a longer value.
    for bad in ["14641", "0", "-2", "12.5", "99999999999999999999"] {
        key(&mut rt, rune::Key::Command('a'));
        rt.paste(bad);
        rt.frame(0.016);
        key(&mut rt, rune::Key::Enter);
        assert!(rt.state.notice.contains("1..=14640"), "{}", rt.state.notice);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    }
    key(&mut rt, rune::Key::Command('a'));
    rt.paste("377");
    rt.frame(0.016);
    key(&mut rt, rune::Key::Enter);
    expected[0].2 = 377;
    expected[1].2 = 377;
    assert_eq!(published(&rt.state), expected);
    assert_pair_selected(&rt.state);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[test]
fn exact_length_blur_retires_only_its_own_notice() -> anyhow::Result<()> {
    let mut rt = selected_pair()?;
    open_edits(&mut rt);
    let before = rt.state.song.doc().clone();
    for other_notice in [false, true] {
        rt.click("notes-length");
        rt.frame(0.016);
        assert!(rt.state.notice.contains("Enter to apply"));
        if other_notice {
            rt.state.notice = "Export finished".into();
        }
        rt.click(&cell_key(&rt.state, 64, 240));
        rt.frame(0.016);
        assert!(rt.find("notes-length-entry").is_none());
        assert_eq!(
            rt.state.notice,
            if other_notice { "Export finished" } else { "" }
        );
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    }
    Ok(())
}

#[test]
fn exact_length_draft_rejects_intervening_undo_and_escape() -> anyhow::Result<()> {
    let mut rt = selected_pair()?;
    open_edits(&mut rt);
    let before = rt.state.song.doc().clone();
    rt.click("notes-length");
    rt.frame(0.016);
    rt.paste("48");
    rt.frame(0.016);
    key(&mut rt, rune::Key::Escape);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    rt.click("notes-length");
    rt.frame(0.016);
    rt.paste("140");
    rt.frame(0.016);
    let clip = current(&rt.state).unwrap().clone();
    rt.state.song.ctl.insert_note(&clip, 0, 41, 12, 100)?;
    assert!(rt.state.song.ctl.undo()?);
    key(&mut rt, rune::Key::Enter);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().redo_len(), 1);
    Ok(())
}

#[test]
fn explicit_paste_across_keeps_clip_local_selection_and_one_undo() -> anyhow::Result<()> {
    let mut rt = selected_pair()?;
    key(&mut rt, rune::Key::Command('c'));
    let original = rt.state.song.doc().clone();
    let source = current(&rt.state).unwrap().clone();
    let index = rt.state.track;
    let next = original.tracks()[index]
        .clips()
        .iter()
        .find(|c| c.start() == source.end())
        .unwrap();
    let first = published(&rt.state).len();
    let second = Controller::midi_grid(next)?.notes.len();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    batch::anchor(&mut rt.state, &source, 14_880);
    rt.update(|_, tx| tx.focus("notes-grid", true));
    rt.frame(0.016);
    let banner = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some("notes-paste-preview"))
        .unwrap();
    assert!(banner.rect[2] >= 440., "compact preview: {:?}", banner.rect);
    assert!(
        banner
            .text
            .as_deref()
            .unwrap()
            .contains("project tick 15360")
    );
    assert!(
        batch::preview_caption(&rt.state)
            .unwrap()
            .contains("1/2 · +1")
    );
    let review = rune::KeyEvent {
        key: rune::Key::Right,
        mods: Mods {
            shift: true,
            ..Default::default()
        },
    };
    rt.key(review.clone());
    rt.key_up(review);
    rt.frame(0.016);
    assert!(
        batch::preview_caption(&rt.state)
            .unwrap()
            .contains("2/2 · +1 · clip starts at project tick 30720")
    );
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    key(&mut rt, rune::Key::Command('v'));
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    let event = rune::KeyEvent {
        key: rune::Key::Command('v'),
        mods: Mods {
            cmd: true,
            ctrl: true,
            shift: true,
            ..Default::default()
        },
    };
    rt.key(event.clone());
    rt.key_up(event);
    rt.frame(0.016);
    assert_eq!(
        rt.state.song.ctl.undo_stack().undo_len(),
        depth + 1,
        "{}",
        rt.state.notice
    );
    assert_eq!(published(&rt.state)[first], (64, 14_880, 360, 87));
    let destination = rt.state.song.doc().tracks()[index].clip(next.id()).unwrap();
    let note = Controller::midi_grid(destination)?.notes[second];
    assert_eq!(
        (note.key, note.start, note.duration, note.velocity),
        (66, 0, 194, 96)
    );
    assert_eq!(
        batch::indices(&rt.state, current(&rt.state).unwrap()),
        [first]
    );
    assert!(batch::preview_caption(&rt.state).is_none());
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    Ok(())
}

#[test]
fn paste_preview_expires_after_undo_to_the_same_snapshot() -> anyhow::Result<()> {
    let mut rt = selected_pair()?;
    key(&mut rt, rune::Key::Command('c'));
    let source = current(&rt.state).unwrap().clone();
    let original = rt.state.song.doc().clone();
    batch::anchor(&mut rt.state, &source, 15_120);
    assert!(
        batch::preview_caption(&rt.state)
            .unwrap()
            .contains("crosses a clip boundary")
    );
    // This placement fits locally. Plain paste must not silently reuse it
    // after undo, nor fall back to the beginning of the viewport.
    batch::anchor(&mut rt.state, &source, 12_000);
    rt.update(|_, tx| tx.focus("notes-grid", true));
    rt.frame(0.016);
    assert!(
        batch::preview_caption(&rt.state)
            .unwrap()
            .contains("1/1 · +2")
    );
    rt.state.song.ctl.insert_note(&source, 0, 40, 30, 80)?;
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    assert!(batch::preview_caption(&rt.state).is_none());
    key(&mut rt, rune::Key::Command('v'));
    assert!(rt.state.notice.contains("expired"));
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    batch::paste_across(&mut rt.state);
    assert!(rt.state.notice.contains("expired"));
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().redo_len(), 1);
    Ok(())
}

#[test]
fn notes_escape_dismisses_draft_before_leaving_standalone_roll() -> anyhow::Result<()> {
    use rune::{AppSpec, Env, Key};
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/night-market/Night Market.rizz.json");
    let mut studio = Studio::new(crate::Score::load(&path, true)?);
    studio.switch(crate::Page::Notes);
    let size = (1920., 1080.);
    let mut rt = AppSpec {
        on_key: Some(crate::studio_key),
        ..AppSpec::without_init("Studio", size, crate::view)
    }
    .with_state(studio)
    .on_key_capture(crate::studio_key_capture)
    .headless_runtime(size, Env::new(true, 1.));
    rt.frame(0.);
    rt.click(&cell_key(&rt.state, 64, 240));
    rt.frame(0.016);
    rt.update(|_, tx| tx.focus("notes-grid", true));
    rt.frame(0.016);
    let original = rt.state.song.doc().clone();
    let revision = rt.state.song.ctl.document_revision();
    let primary = selected_note_index(&rt.state, current(&rt.state).unwrap());
    assert!(primary.is_some());
    for (shortcut, field) in [("i", "notes-ratchet-entry"), ("r", "notes-repeat-entry")] {
        key(&mut rt, Key::Text(shortcut.into()));
        rt.frame(0.016);
        rt.update(|_, tx| assert!(tx.focus_within(field)));
        rt.paste("zsxawd");
        rt.frame(0.016);
        key(&mut rt, Key::Enter);
        assert!(rt.find(field).is_some());
        key(&mut rt, Key::Escape);
        rt.frame(0.016);
        assert!(rt.state.page == crate::Page::Notes);
        assert!(rt.find(field).is_none());
        rt.update(|_, tx| assert!(tx.focus_within("notes-grid") && tx.focus_visible()));
        assert_eq!(
            selected_note_index(&rt.state, current(&rt.state).unwrap()),
            primary
        );
        assert_eq!(rt.state.song.ctl.document_revision(), revision);
        assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    }
    key(&mut rt, Key::Escape);
    assert!(rt.state.page == crate::Page::Arrange);
    Ok(())
}

#[test]
fn open_roll_select_all_and_transpose_without_a_grid_click() -> anyhow::Result<()> {
    use rune::{AppSpec, Env, Key, KeyEvent};
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/night-market/Night Market.rizz.json");
    let mut studio = Studio::new(crate::Score::load(&path, true)?);
    studio.layout.bottom_open = true;
    studio.layout.bottom_tab = crate::layout::BottomTab::Editor;
    let size = (1920., 1080.);
    let mut rt = AppSpec {
        on_key: Some(crate::studio_key),
        ..AppSpec::without_init("Studio", size, crate::view)
    }
    .with_state(studio)
    .on_key_capture(crate::studio_key_capture)
    .headless_runtime(size, Env::new(true, 1.));
    rt.frame(0.);
    rt.update(|_, tx| assert!(tx.focus_within("arrangement")));
    let send = |rt: &mut Runtime<Studio>, key: Key, mods| {
        let event = KeyEvent { key, mods };
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
    };
    let ctrl = Mods {
        ctrl: true,
        cmd: true,
        ..Default::default()
    };
    let shift = Mods {
        shift: true,
        ..Default::default()
    };
    send(&mut rt, Key::Command('5'), ctrl);
    rt.update(|_, tx| assert!(tx.focus_within("notes-grid")));
    let original = rt.state.song.doc().clone();
    let mut transposed = published(&rt.state);
    assert!(transposed.len() > 1);
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    send(&mut rt, Key::Command('a'), ctrl);
    send(
        &mut rt,
        Key::Command('t'),
        Mods {
            shift: true,
            ..ctrl
        },
    );
    assert!(rt.state.notice.contains("0 trimmed selected"));
    for (action, mods) in [
        (Key::Delete, Mods::default()),
        (Key::Backspace, Mods::default()),
        (Key::Command('x'), ctrl),
        (Key::Command('d'), ctrl),
    ] {
        send(&mut rt, action, mods);
        assert_eq!(rt.state.notice, "Select notes first");
        assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    }
    for note in &mut transposed {
        note.0 += 1;
    }
    send(&mut rt, Key::Command('a'), ctrl);
    assert_eq!(
        batch::indices(&rt.state, current(&rt.state).unwrap()).len(),
        transposed.len()
    );
    send(&mut rt, Key::Up, shift);
    assert_eq!(published(&rt.state), transposed);
    assert_eq!(
        batch::indices(&rt.state, current(&rt.state).unwrap()).len(),
        transposed.len()
    );

    // A rebuild must respect focus explicitly moved to another control.
    rt.update(|_, tx| tx.focus("notes-toolbar", true));
    rt.frame(0.016);
    key(&mut rt, Key::Right);
    rt.update(|_, tx| assert!(tx.focus_within("notes-toolbar")));
    let edited = rt.state.song.doc().clone();
    send(&mut rt, Key::Command('k'), ctrl);
    key(&mut rt, Key::Text("a".into()));
    send(&mut rt, Key::Command('a'), ctrl);
    send(&mut rt, Key::Down, shift);
    rt.update(|_, tx| assert!(tx.text_focused()));
    assert!(Arc::ptr_eq(&edited, rt.state.song.doc()));
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    Ok(())
}

#[test]
fn change_grid_then_soft_and_full_snap_keep_only_selected_attacks() -> anyhow::Result<()> {
    let mut rt = selected_pair()?;
    let original = published(&rt.state);
    rt.click(super::GRID_OPTIONS);
    rt.frame(0.016);
    rt.click("notes-grid-320");
    rt.frame(0.016);
    assert_eq!(published(&rt.state), original, "changing grid moved notes");
    assert_pair_selected(&rt.state);
    let unsnapped = rt.state.song.doc().clone();
    rt.click("notes-snap-50");
    rt.frame(0.016);
    let notes = published(&rt.state);
    assert_eq!(notes[..2], [(64, 280, 360, 87), (66, 680, 194, 96)]);
    assert_eq!(notes[2..], original[2..]);
    assert_pair_selected(&rt.state);
    let half = rt.state.song.doc().clone();
    rt.update(|_, tx| tx.focus("notes-toolbar", true));
    rt.frame(0.016);
    key(&mut rt, rune::Key::Right);
    assert_eq!(
        rt.state.notes.toolbar_cursor.as_deref(),
        Some("notes-snap-100")
    );
    key(&mut rt, rune::Key::Enter);
    let notes = published(&rt.state);
    assert_eq!(notes[..2], [(64, 320, 360, 87), (66, 640, 194, 96)]);
    assert_eq!(notes[2..], original[2..]);
    assert_pair_selected(&rt.state);
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&half, rt.state.song.doc()));
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&unsnapped, rt.state.song.doc()));
    Ok(())
}

#[test]
fn octave_shortcut_respects_text_loop_and_locked_pair_ownership() -> anyhow::Result<()> {
    use rune::{Key, KeyEvent};
    let mut rt = select_pair_in(super::tests::studio_runtime_sized(1600., 620.)?)?;
    rt.state.song.ctl.set_loop(Some((15601, 16275)), false)?;
    rt.frame(0.016);
    rt.click("notes-scale-lock");
    rt.frame(0.016);
    assert!(rt.state.notes.lock);
    let original = rt.state.song.doc().clone();
    let notes = published(&rt.state);
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let send = |rt: &mut Runtime<Studio>, key, mods| {
        let event = KeyEvent { key, mods };
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
    };
    let octave = Mods {
        shift: true,
        alt: true,
        ..Default::default()
    };
    open_edits(&mut rt);
    rt.click("notes-length");
    rt.frame(0.016);
    rt.update(|_, tx| assert!(tx.text_focused()));
    send(&mut rt, Key::Up, octave);
    rt.update(|_, tx| assert!(tx.text_focused()));
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    key(&mut rt, Key::Escape);
    rt.update(|_, tx| tx.focus("notes-grid", true));
    rt.frame(0.016);
    let primary = Mods {
        ctrl: true,
        cmd: true,
        shift: true,
        ..Default::default()
    };
    send(
        &mut rt,
        Key::Up,
        Mods {
            alt: true,
            ..primary
        },
    );
    send(&mut rt, Key::PageDown, octave);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    send(&mut rt, Key::Down, primary);
    assert_eq!(
        rt.state.song.doc().loop_range(),
        Some((rizz_core::Ticks(15601), rizz_core::Ticks(15938)))
    );
    assert_eq!(published(&rt.state), notes);
    let pass = rt.state.song.doc().loop_range();
    rt.update(|_, tx| tx.focus("notes-toolbar", true));
    rt.frame(0.016);
    send(&mut rt, Key::Up, octave);
    let mut shifted = notes.clone();
    shifted[0].0 = 76;
    shifted[1].0 = 78;
    assert_eq!(published(&rt.state), shifted);
    assert_pair_selected(&rt.state);
    rt.update(|_, tx| tx.focus("notes-grid", true));
    rt.frame(0.016);
    send(&mut rt, Key::Down, octave);
    assert_eq!(published(&rt.state), notes);
    assert_eq!(rt.state.song.doc().loop_range(), pass);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 3);
    assert_pair_selected(&rt.state);
    Ok(())
}

#[test]
fn mounted_shift_pitch_stops_the_whole_pair_at_both_midi_limits() -> anyhow::Result<()> {
    for (outer, inner, direction, octave, expected) in [
        (
            126,
            124,
            rune::Key::Up,
            false,
            [(127, 240, 360, 87), (125, 720, 194, 96)],
        ),
        (
            1,
            3,
            rune::Key::Down,
            false,
            [(0, 240, 360, 87), (2, 720, 194, 96)],
        ),
        (
            115,
            103,
            rune::Key::Up,
            true,
            [(127, 240, 360, 87), (115, 720, 194, 96)],
        ),
        (
            12,
            24,
            rune::Key::Down,
            true,
            [(0, 240, 360, 87), (12, 720, 194, 96)],
        ),
    ] {
        let mut rt = if octave {
            super::tests::studio_runtime_sized(740., 620.)?
        } else {
            studio_runtime()?
        };
        for (index, tick, pitch) in [(0, 240, outer), (1, 720, inner)] {
            let clip = current(&rt.state).unwrap().clone();
            rt.state.song.ctl.move_note(&clip, index, tick, pitch)?;
        }
        let clip_id = current(&rt.state).unwrap().id();
        rt.state.notes.window = octave.then_some(super::Viewport {
            clip: clip_id,
            bar: 0,
            inset: 0,
            low: if outer == 115 { 92 } else { 0 },
            zoom: 4,
        });
        rt.frame(0.016);
        let before = rt.state.song.doc().clone();
        let original = published(&rt.state);
        assert!(original.len() > 2);
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        let shift = Mods {
            shift: true,
            ..Default::default()
        };
        rt.click(&cell_key(&rt.state, outer, 240));
        rt.frame(0.016);
        rt.physical_input(PhysicalInput::Modifiers(shift));
        rt.frame(0.016);
        rt.click(&cell_key(&rt.state, inner, 720));
        rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
        rt.update(|_, tx| tx.focus("notes-grid", true));
        rt.frame(0.016);
        assert_pair_selected(&rt.state);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));

        if octave {
            assert!(rt.find("notes-edit-6").is_none() && rt.find("notes-edit-7").is_none());
        }
        let step = rune::KeyEvent {
            key: direction,
            mods: Mods {
                alt: octave,
                ..shift
            },
        };
        rt.key(step.clone());
        rt.key_up(step.clone());
        rt.frame(0.016);
        let edge = rt.state.song.doc().clone();
        assert_eq!(current(&rt.state).unwrap().id(), clip_id);
        let notes = published(&rt.state);
        assert_eq!(notes[..2], expected);
        assert_eq!(notes[2..], original[2..]);
        assert_pair_selected(&rt.state);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);

        // The primary can still move. Only the other note blocks this step.
        assert_eq!(
            selected_note_index(&rt.state, current(&rt.state).unwrap()),
            Some(1)
        );
        rt.update(|_, tx| tx.focus("notes-grid", true));
        rt.frame(0.016);
        rt.key(step.clone());
        rt.key_up(step);
        rt.frame(0.016);
        assert!(
            rt.state
                .notice
                .contains("Transpose would exceed MIDI pitch range"),
            "blocked octave={octave} must be musician-visible, got {:?}",
            rt.state.notice
        );
        assert!(Arc::ptr_eq(&edge, rt.state.song.doc()));
        assert_eq!(published(&rt.state), notes);
        assert_pair_selected(&rt.state);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(published(&rt.state), original);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    }
    Ok(())
}

#[test]
fn pitch_boundary_toolbar_disables_only_the_blocked_group_direction() -> anyhow::Result<()> {
    for (outer, inner, blocked, open) in [
        (127, 125, "notes-edit-5", "notes-edit-4"),
        (0, 2, "notes-edit-4", "notes-edit-5"),
        (127, 115, "notes-edit-7", "notes-edit-6"),
        (0, 12, "notes-edit-6", "notes-edit-7"),
    ] {
        let mut rt = super::tests::studio_runtime_sized(1600., 620.)?;
        for (index, tick, pitch) in [(0, 240, outer), (1, 720, inner)] {
            let clip = current(&rt.state).unwrap().clone();
            rt.state.song.ctl.move_note(&clip, index, tick, pitch)?;
        }
        let clip = current(&rt.state).unwrap().clone();
        rt.update(|s, _| {
            super::select(s, 0);
            batch::toggle(s, &clip, 1);
        });
        rt.frame(0.016);
        assert_pair_selected(&rt.state);
        open_edits(&mut rt);
        let items = super::toolbar_model(&rt.state);
        for (id, enabled) in [(blocked, false), (open, true)] {
            assert!(
                items.iter().any(|(key, on)| key == id && *on == enabled),
                "{id} enabled={enabled} outer={outer} inner={inner}"
            );
            let elements = rt.elements();
            let element = elements
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(id))
                .unwrap_or_else(|| panic!("{id} mounted"));
            assert_eq!(element.disabled, !enabled, "{id}");
        }

        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        rt.click(blocked);
        rt.frame(0.016);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()), "{blocked}");
        assert_eq!(
            rt.state.song.ctl.undo_stack().undo_len(),
            depth,
            "{blocked}"
        );
        assert_pair_selected(&rt.state);
    }
    Ok(())
}

#[test]
fn note_group_toolbar_edits_keep_the_pair_until_remove_and_undo() -> anyhow::Result<()> {
    let mut rt = selected_pair()?;
    open_edits(&mut rt);
    let original = published(&rt.state);
    // No re-selection between clicks. Lengthen before shortening: the second
    // attack is shorter than one grid step and must retain its own length.
    for (control, pair) in [
        ("notes-edit-5", [(65, 240, 360, 87), (67, 720, 194, 96)]),
        ("notes-edit-5", [(66, 240, 360, 87), (68, 720, 194, 96)]),
        ("notes-edit-4", [(65, 240, 360, 87), (67, 720, 194, 96)]),
        ("notes-edit-1", [(65, 480, 360, 87), (67, 960, 194, 96)]),
        ("notes-edit-3", [(65, 480, 600, 87), (67, 960, 434, 96)]),
        ("notes-edit-0", [(65, 240, 600, 87), (67, 720, 434, 96)]),
        ("notes-edit-2", [(65, 240, 360, 87), (67, 720, 194, 96)]),
        (
            "notes-velocity-10",
            [(65, 240, 360, 97), (67, 720, 194, 106)],
        ),
    ] {
        rt.click(control);
        rt.frame(0.016);
        let notes = published(&rt.state);
        assert_eq!(notes[..2], pair, "{control}: {}", rt.state.notice);
        assert_eq!(notes[2..], original[2..], "{control} changed other notes");
        assert_pair_selected(&rt.state);
    }

    let edited = rt.state.song.doc().clone();
    rt.click("notes-remove");
    rt.frame(0.016);
    assert_eq!(published(&rt.state), original[2..]);
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&edited, rt.state.song.doc()));
    Ok(())
}

#[test]
fn trimmed_pair_refuses_a_partial_drag_and_keeps_pitch_and_velocity_controls() -> anyhow::Result<()>
{
    let mut rt = studio_runtime()?;
    let clip = current(&rt.state).unwrap().clone();
    // The second note ends at 720 + 194. Only the first could move one
    // grid column later without losing part of the original performance.
    rt.state.song.ctl.trim_clip(
        clip.id(),
        rizz_core::edit::TrimEdge::End,
        914 - clip.length().get(),
    )?;
    rt.frame(0.);
    rt.click(&cell_key(&rt.state, 64, 240));
    rt.frame(0.016);
    rt.physical_input(PhysicalInput::Modifiers(Mods {
        shift: true,
        ..Default::default()
    }));
    rt.frame(0.016);
    rt.click(&cell_key(&rt.state, 66, 720));
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    rt.frame(0.016);
    assert_pair_selected(&rt.state);
    open_edits(&mut rt);
    let items = super::toolbar_model(&rt.state);
    for (id, enabled) in [
        ("notes-edit-1", false),
        ("notes-edit-3", false),
        ("notes-edit-5", true),
        ("notes-velocity-10", true),
    ] {
        assert!(
            items.iter().any(|(key, on)| key == id && *on == enabled),
            "{id}"
        );
    }
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let from = rt.find(&cell_key(&rt.state, 64, 240)).unwrap();
    let to = rt.find(&cell_key(&rt.state, 64, 480)).unwrap();
    rt.pointer_down(from.0, from.1);
    rt.frame(0.016);
    rt.pointer_move(to.0, to.1);
    rt.frame(0.016);
    rt.pointer_up(to.0, to.1);
    rt.frame(0.016);
    assert!(
        rt.state.notice.contains("outside the playable clip"),
        "{}",
        rt.state.notice
    );
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_pair_selected(&rt.state);
    rt.click("notes-velocity-10");
    rt.frame(0.016);
    assert_eq!(
        published(&rt.state)[..2],
        [(64, 240, 360, 97), (66, 720, 194, 106)]
    );
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[test]
fn note_group_drag_first_attack_one_step_commits_once_on_release() -> anyhow::Result<()> {
    let mut rt = selected_pair()?;
    let before = rt.state.song.doc().clone();
    let original = published(&rt.state);
    let from = rt.find(&cell_key(&rt.state, 64, 240)).unwrap();
    let to = rt.find(&cell_key(&rt.state, 64, 480)).unwrap();
    rt.pointer_down(from.0, from.1);
    rt.frame(0.016);
    rt.pointer_move(to.0, to.1);
    rt.frame(0.016);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    rt.pointer_up(to.0, to.1);
    rt.frame(0.016);

    let notes = published(&rt.state);
    assert_eq!(notes[..2], [(64, 480, 360, 87), (66, 960, 194, 96)]);
    assert_eq!(notes[2..], original[2..]);
    assert_pair_selected(&rt.state);
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[test]
fn full_width_group_drag_and_shift_resize_each_undo_once() -> anyhow::Result<()> {
    let mut rt = selected_pair()?;
    let original = published(&rt.state);
    // Forty steps exceeds the former one-bar gesture limit. Then stretch
    // from the same attack, keeping both notes' different lengths intact.
    for (shift, from, to, pair) in [
        (
            false,
            240,
            9840,
            [(64, 9840, 360, 87), (66, 10320, 194, 96)],
        ),
        (
            true,
            9840,
            10320,
            [(64, 9840, 840, 87), (66, 10320, 674, 96)],
        ),
    ] {
        let before = rt.state.song.doc().clone();
        rt.physical_input(PhysicalInput::Modifiers(Mods {
            shift,
            ..Default::default()
        }));
        rt.frame(0.016);
        let (x, y) = rt.find(&cell_key(&rt.state, 64, from)).unwrap();
        let (end_x, _) = rt.find(&cell_key(&rt.state, 64, to)).unwrap();
        rt.pointer_down(x, y);
        rt.frame(0.016);
        rt.pointer_move(end_x, y);
        rt.frame(0.016);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.pointer_up(end_x, y);
        rt.frame(0.016);
        let edited = published(&rt.state);
        assert_eq!(edited[..2], pair);
        assert_eq!(edited[2..], original[2..]);
        assert_pair_selected(&rt.state);
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert!(rt.state.song.ctl.redo()?);
        // This harness mutates history outside an input handler; invalidate the
        // mounted view before measuring the post-redo hit targets.
        rt.update(|_, tx| tx.instant());
        rt.frame(0.016);
        assert_pair_selected(&rt.state);
    }
    Ok(())
}

#[test]
fn viewport_marquee_scroll_paste_snap_and_drag_offscreen_group() -> anyhow::Result<()> {
    let mut rt = studio_runtime()?;
    rt.frame(0.);
    let window = |s: &Studio| {
        let clip = current(s).unwrap();
        let grid = Controller::midi_grid(clip).unwrap();
        let vp = viewport(s, clip, &grid);
        (vp.bar, vp.zoom, vp.low)
    };
    let shift = |rt: &mut Runtime<Studio>, shift| {
        rt.physical_input(PhysicalInput::Modifiers(Mods {
            shift,
            ..Default::default()
        }));
        rt.frame(0.016);
    };
    let click = |rt: &mut Runtime<Studio>, name: &str| {
        rt.click(name);
        rt.frame(0.016);
    };
    assert_eq!(window(&rt.state), (0, 4, 60));
    assert_eq!(visible_rows(&rt.state), 36);
    // A phrase across the first bar line in the second and third octaves.
    // The existing lower notes inside this time range must be excluded.
    for (pitch, tick) in [(72, 3600), (94, 6240)] {
        rt.click(&cell_key(&rt.state, pitch, tick));
        rt.frame(0.016);
    }
    let original = published(&rt.state);
    let n = original.len();
    assert_eq!(
        original[n - 2..],
        [(72, 3600, 240, 96), (94, 6240, 240, 96)]
    );
    let before = rt.state.song.doc().clone();
    let from = rt.find(&cell_key(&rt.state, 72, 3360)).unwrap();
    let to = rt.find(&cell_key(&rt.state, 95, 6480)).unwrap();
    shift(&mut rt, true);
    rt.pointer_down(from.0, from.1);
    rt.frame(0.016);
    rt.pointer_move(to.0, to.1);
    rt.frame(0.016);
    rt.pointer_up(to.0, to.1);
    shift(&mut rt, false);
    for name in [
        "notes-zoom-in",
        "notes-next-bar",
        "notes-next-bar",
        "notes-up",
        "notes-up",
    ] {
        click(&mut rt, name);
    }
    assert_eq!(window(&rt.state), (2, 2, 84));
    assert_eq!(
        batch::indices(&rt.state, current(&rt.state).unwrap()),
        [n - 2, n - 1]
    );
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    key(&mut rt, rune::Key::Command('c'));
    shift(&mut rt, true);
    rt.click(&cell_key(&rt.state, 100, 8400));
    shift(&mut rt, false);
    key(&mut rt, rune::Key::Command('v'));
    assert_eq!(
        window(&rt.state),
        (2, 2, 72),
        "minimal reveal preserves zoom"
    );
    assert_eq!(
        published(&rt.state)[n..],
        [(72, 8400, 240, 96), (94, 11040, 240, 96)]
    );
    let pasted = rt.state.song.doc().clone();
    click(&mut rt, "notes-up");
    click(&mut rt, "notes-zoom-in");
    click(&mut rt, super::GRID_OPTIONS);
    click(&mut rt, "notes-grid-320");
    let unsnapped = rt.state.song.doc().clone();
    click(&mut rt, "notes-snap-50");
    assert_eq!(
        published(&rt.state)[n..],
        [(72, 8360, 240, 96), (94, 11120, 240, 96)]
    );
    let halfway = rt.state.song.doc().clone();
    click(&mut rt, "notes-snap-100");
    assert_eq!(
        published(&rt.state)[n..],
        [(72, 8320, 240, 96), (94, 11200, 240, 96)]
    );
    assert_eq!(window(&rt.state), (2, 1, 84));
    let snapped = rt.state.song.doc().clone();

    // Drag the visible secondary from the final column into the next bar.
    // Revealing the old primary instead would jump down an octave and back.
    let (x, y) = rt.find(&cell_key(&rt.state, 94, 11200)).unwrap();
    let (prev_x, _) = rt.find(&cell_key(&rt.state, 94, 10880)).unwrap();
    // Just beyond the last column, still inside the window's right margin.
    let end_x = x + (x - prev_x) * 0.6;
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.pointer_move(end_x, y);
    rt.frame(0.016);
    assert!(Arc::ptr_eq(&snapped, rt.state.song.doc()));
    rt.pointer_up(end_x, y);
    rt.frame(0.016);
    let moved = published(&rt.state);
    assert_eq!(moved[..n], original);
    assert_eq!(moved[n..], [(72, 8640, 240, 96), (94, 11520, 240, 96)]);
    assert_eq!(window(&rt.state), (3, 1, 84));
    let clip = current(&rt.state).unwrap();
    assert_eq!(selected_note_index(&rt.state, clip), Some(n + 1));
    assert_eq!(batch::indices(&rt.state, clip), [n, n + 1]);
    for expected in [snapped, halfway, unsnapped, pasted, before] {
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&expected, rt.state.song.doc()));
    }
    Ok(())
}

#[test]
fn late_chord_selection_stays_visible_across_zoom_and_grid_change() -> anyhow::Result<()> {
    let folder =
        std::env::temp_dir().join(format!("rune-late-chord-{}", rizz_core::ProjectId::new()));
    std::fs::create_dir(&folder)?;
    let path = folder.join("Late Chord.rizz");
    crate::Controller::create(&path)?;
    let mut s = Studio::new(crate::Score::load(&path, true)?);
    let track = s.song.doc().tracks()[0].id();
    let id = s.song.ctl.append_midi_bars(track, 16)?;
    let clip = s.song.doc().tracks()[0].clip(id).unwrap().clone();
    s.song.ctl.insert_note(&clip, 0, 60, 240, 90)?;
    let clip = s.song.doc().tracks()[0].clip(id).unwrap().clone();
    let tick = 13 * BAR + 37;
    let snapped = 13 * BAR;
    s.song
        .ctl
        .insert_notes(&clip, tick, &[60, 64, 67], 240, 96)?;
    let index = s.song.doc().tracks()[0]
        .clips()
        .iter()
        .position(|clip| clip.id() == id)
        .expect("inserted clip");
    s.select_clip(0, index);
    s.switch(crate::Page::Notes);
    let mut rt = Runtime::new(s, crate::view, (1100., 620.), rune::Env::new(true, 1.));
    rt.frame(0.);
    for _ in 0..10 {
        rt.click("notes-next-bar");
        rt.frame(0.016);
    }
    let cell = |rt: &Runtime<Studio>, key| {
        let clip = current(&rt.state).expect("selected MIDI clip");
        let grid = Controller::midi_grid(clip).expect("MIDI grid");
        let vp = viewport(&rt.state, clip, &grid);
        super::note_cell_key(clip.id(), key, tick, vp.start(), grid.step)
    };
    rt.click(&cell(&rt, 67));
    rt.frame(0.016);
    let ctrl = Mods {
        ctrl: true,
        cmd: true,
        shift: true,
        ..Default::default()
    };
    let gather = rune::KeyEvent {
        key: rune::Key::Command('u'),
        mods: ctrl,
    };
    rt.key(gather.clone());
    rt.key_up(gather);
    rt.frame(0.016);
    assert_eq!(rt.state.notes.batch.count(), 3, "{}", rt.state.notice);
    for key in [60, 64, 67] {
        assert!(rt.find(&cell(&rt, key)).is_some(), "key {key} before zoom");
    }

    rt.click("notes-zoom-in");
    rt.frame(0.016);
    for key in [60, 64, 67] {
        assert!(rt.find(&cell(&rt, key)).is_some(), "key {key} after zoom");
    }
    let grid_rect = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("notes-grid"))
        .expect("notes grid")
        .rect;
    rt.wheel_event(
        rune::WheelEvent::new(0., 120.)
            .at(
                grid_rect[0] + grid_rect[2] / 2.,
                grid_rect[1] + grid_rect[3] / 2.,
            )
            .mods(Mods {
                alt: true,
                ..Default::default()
            }),
    );
    rt.frame(0.016);
    for key in [60, 64, 67] {
        assert!(
            rt.find(&cell(&rt, key)).is_some(),
            "key {key} after pitch zoom"
        );
    }

    // A pointer-anchored zoom can legitimately leave a step-aligned inset.
    // Aligning that inset to a coarser grid must never push a visible chord
    // out through the right edge.
    rt.update(|s, _| {
        s.notes.window = Some(super::Viewport {
            clip: id,
            bar: 9,
            inset: 240,
            low: 60,
            zoom: 4,
        });
    });
    rt.frame(0.016);
    for key in [60, 64, 67] {
        assert!(rt.find(&cell(&rt, key)).is_some(), "key {key} before grid");
    }
    rt.click(super::GRID_OPTIONS);
    rt.frame(0.016);
    rt.click("notes-grid-960");
    rt.frame(0.016);
    assert_eq!(rt.state.notes.batch.count(), 3);
    for key in [60, 64, 67] {
        assert!(rt.find(&cell(&rt, key)).is_some(), "key {key} after grid");
    }

    // Snap and transpose act on the gathered chord only. The independent
    // first-bar note keeps its exact attack, length and velocity throughout.
    rt.click("notes-snap-100");
    rt.frame(0.016);
    let quantized = vec![
        (60, 0, 240, 90),
        (60, snapped, 240, 96),
        (64, snapped, 240, 96),
        (67, snapped, 240, 96),
    ];
    assert_eq!(published(&rt.state), quantized);
    assert_eq!(rt.state.notes.batch.count(), 3);
    let shift_up = rune::KeyEvent {
        key: rune::Key::Up,
        mods: Mods {
            shift: true,
            ..Default::default()
        },
    };
    rt.key(shift_up.clone());
    rt.key_up(shift_up);
    rt.frame(0.016);
    let transposed = vec![
        (60, 0, 240, 90),
        (61, snapped, 240, 96),
        (65, snapped, 240, 96),
        (68, snapped, 240, 96),
    ];
    assert_eq!(published(&rt.state), transposed);
    assert_eq!(rt.state.notes.batch.count(), 3);

    let reopened = crate::Controller::open(rt.state.song.ctl.save_copy()?, true)?;
    let clip = reopened.project().tracks()[0]
        .clips()
        .iter()
        .find(|clip| clip.id() == id)
        .expect("reopened clip");
    let reopened_notes: Vec<_> = Controller::midi_grid(clip)?
        .notes
        .iter()
        .map(|n| (n.key, n.start, n.duration, n.velocity))
        .collect();
    assert_eq!(reopened_notes, transposed, "cold reopen");

    rt.state.undo();
    assert_eq!(published(&rt.state), quantized, "one undo");
    rt.state.redo();
    assert_eq!(published(&rt.state), transposed, "redo");
    Ok(())
}

#[test]
fn zoom_falls_back_to_primary_when_no_aligned_window_fits_the_group() -> anyhow::Result<()> {
    let folder = std::env::temp_dir().join(format!(
        "rune-unfittable-group-{}",
        rizz_core::ProjectId::new()
    ));
    std::fs::create_dir(&folder)?;
    let path = folder.join("Unfittable Group.rizz");
    crate::Controller::create(&path)?;
    let mut s = Studio::new(crate::Score::load(&path, true)?);
    let track = s.song.doc().tracks()[0].id();
    let id = s.song.ctl.append_midi_bars(track, 8)?;
    let clip = s.song.doc().tracks()[0].clip(id).unwrap().clone();
    s.song.ctl.insert_note(&clip, 239, 60, 240, 90)?;
    let clip = s.song.doc().tracks()[0].clip(id).unwrap().clone();
    s.song.ctl.insert_note(&clip, 4078, 64, 240, 96)?;
    let index = s.song.doc().tracks()[0]
        .clips()
        .iter()
        .position(|clip| clip.id() == id)
        .expect("inserted clip");
    s.select_clip(0, index);
    s.switch(crate::Page::Notes);
    let mut rt = Runtime::new(s, crate::view, (1100., 620.), rune::Env::new(true, 1.));
    rt.frame(0.);

    let attack_visible = |rt: &Runtime<Studio>, key, cell_tick, attack| {
        let cell = cell_key(&rt.state, key, cell_tick);
        let action = format!("Attack tick {attack}");
        rt.elements().into_iter().any(|e| {
            !e.exiting
                && e.key.as_deref() == Some(cell.as_str())
                && e.label
                    .as_deref()
                    .is_some_and(|label| label.contains(&action))
        })
    };
    assert!(attack_visible(&rt, 60, 0, 239));
    assert!(attack_visible(&rt, 64, 3840, 4078));

    // Select the later note first, then Shift-click the earlier one. Toggle
    // order makes the earlier note primary while keeping both in the group.
    rt.click(&cell_key(&rt.state, 64, 3840));
    rt.frame(0.016);
    rt.physical_input(PhysicalInput::Modifiers(Mods {
        shift: true,
        ..Default::default()
    }));
    rt.frame(0.016);
    rt.click(&cell_key(&rt.state, 60, 0));
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    rt.frame(0.016);
    assert_eq!(rt.state.notes.batch.count(), 2);
    let clip = current(&rt.state).expect("selected clip");
    assert_eq!(selected_note_index(&rt.state, clip), Some(0));

    rt.click("notes-zoom-in");
    rt.settle_all();
    assert!(attack_visible(&rt, 60, 0, 239), "two-bar zoom");
    assert!(attack_visible(&rt, 64, 3840, 4078), "two-bar zoom");
    rt.click("notes-zoom-in");
    rt.settle_all();
    assert!(
        attack_visible(&rt, 60, 0, 239),
        "one-bar zoom must keep the primary visible when both cannot fit"
    );
    Ok(())
}

#[test]
fn transform_entries_keep_octave_and_other_transform_shortcuts_local() -> anyhow::Result<()> {
    use rune::{Key, KeyEvent};
    let mut rt = selected_pair()?;
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let invert = KeyEvent {
        key: Key::Command('i'),
        mods: Mods {
            ctrl: true,
            cmd: true,
            shift: true,
            ..Default::default()
        },
    };
    let octave = KeyEvent {
        key: Key::Up,
        mods: Mods {
            alt: true,
            shift: true,
            ..Default::default()
        },
    };
    let send = |rt: &mut Runtime<Studio>, event: KeyEvent| {
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
    };
    rt.update(|_, tx| tx.focus("notes-grid", true));
    rt.frame(0.016);
    send(&mut rt, invert.clone());
    rt.update(|_, tx| assert!(tx.text_focused()));
    send(&mut rt, octave.clone());
    key(&mut rt, Key::Text("x".into()));
    assert!(rt.find("notes-invert-entry").is_some());
    assert!(rt.find("notes-retrograde-entry").is_none());
    key(&mut rt, Key::Escape);
    key(&mut rt, Key::Text("x".into()));
    rt.update(|_, tx| assert!(tx.text_focused()));
    send(&mut rt, invert);
    send(&mut rt, octave.clone());
    assert!(rt.find("notes-retrograde-entry").is_some());
    assert!(rt.find("notes-invert-entry").is_none());
    key(&mut rt, Key::Escape);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);

    // Escape returns ownership to the grid, including the octave chord.
    send(&mut rt, octave);
    let notes = published(&rt.state);
    assert_eq!((notes[0].0, notes[1].0), (76, 78));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    assert_pair_selected(&rt.state);
    Ok(())
}

#[test]
fn invert_shortcut_previews_commits_recovers_on_double_apply_and_restores_selection()
-> anyhow::Result<()> {
    let mut rt = selected_pair()?;
    let original = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let grid = Controller::midi_grid(current(&rt.state).unwrap())?;
    let before = published(&rt.state);
    // selected_pair selects indices [0, 1] with primary = 1 (F#4 = 66) and partner = 0 (E4 = 64).
    assert_eq!(
        selected_note_index(&rt.state, current(&rt.state).unwrap()),
        Some(1)
    );
    let shortcut = rune::KeyEvent {
        key: rune::Key::Command('i'),
        mods: Mods {
            ctrl: true,
            cmd: true,
            shift: true,
            ..Default::default()
        },
    };
    rt.update(|_, tx| tx.focus("notes-grid", true));
    rt.frame(0.016);
    rt.key(shortcut.clone());
    rt.key_up(shortcut.clone());
    rt.frame(0.016);

    // Entry opens with primary pitch disclosed as both pitch name and MIDI number.
    assert!(rt.find("notes-invert-entry").is_some());
    assert!(rt.state.notice.contains("F#4 (66)"), "{}", rt.state.notice);
    assert!(rt.find("roll-repeat-ghost-0").is_some());
    assert!(rt.find("roll-repeat-ghost-1").is_some());
    let default_preview = super::length::preview(&rt.state, &grid).unwrap();
    // About pivot 66: 64 -> 68, 66 -> 66.
    assert_eq!((default_preview[0].key, default_preview[1].key), (68, 66));

    // While text is focused, piano/transport/clip/note shortcuts must not fire.
    let playing_before = rt.state.playing;
    let position_before = rt.state.position;
    let clip_before = current(&rt.state).unwrap().id();
    for ch in ["c", "r", "i", " ", "a"] {
        key(&mut rt, rune::Key::Text(ch.into()));
    }
    assert_eq!(rt.state.playing, playing_before);
    assert_eq!(rt.state.position, position_before);
    assert_eq!(current(&rt.state).unwrap().id(), clip_before);
    assert!(rt.find("notes-invert-entry").is_some());
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));

    // Invalid and overflowing pivots show refusal error state and leave document untouched.
    for bad in ["128", "-1", "H4", "0", "127"] {
        key(&mut rt, rune::Key::Command('a'));
        rt.paste(bad);
        rt.frame(0.016);
        assert!(
            super::length::preview(&rt.state, &grid).is_none(),
            "bad={bad}"
        );
        key(&mut rt, rune::Key::Enter);
        assert!(rt.find("notes-invert-entry").is_some(), "bad={bad}");
        assert!(Arc::ptr_eq(&original, rt.state.song.doc()), "bad={bad}");
    }

    // Pitch-name entry "C4" previews about MIDI 60: 64 -> 56, 66 -> 54.
    key(&mut rt, rune::Key::Command('a'));
    rt.paste("C4");
    rt.frame(0.016);
    assert!(
        rt.state.notice.contains("pivot C4 (60)") && !rt.state.notice.contains("F#4 (66)"),
        "{}",
        rt.state.notice
    );
    let preview = super::length::preview(&rt.state, &grid).unwrap();
    assert_eq!((preview[0].key, preview[1].key), (56, 54));
    assert_eq!(
        super::length::preview_caption(&rt.state, &preview)
            .unwrap()
            .0,
        "Inv C4 (60) · F#3–G#3"
    );
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));

    // Enter commits in one undo entry and restores both selection and primary index.
    key(&mut rt, rune::Key::Enter);
    assert!(rt.find("notes-invert-entry").is_none());
    let mut expected = before.clone();
    expected[0].0 = 56;
    expected[1].0 = 54;
    assert_eq!(published(&rt.state), expected);
    assert_pair_selected(&rt.state);
    assert_eq!(
        selected_note_index(&rt.state, current(&rt.state).unwrap()),
        Some(1)
    );
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);

    // Second inversion about integer MIDI pivot "60" recovers exact pitches.
    rt.key(shortcut.clone());
    rt.key_up(shortcut);
    rt.frame(0.016);
    assert!(rt.find("notes-invert-entry").is_some());
    key(&mut rt, rune::Key::Command('a'));
    rt.paste("60");
    rt.frame(0.016);
    key(&mut rt, rune::Key::Enter);
    assert_eq!(published(&rt.state), before);
    assert_pair_selected(&rt.state);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 2);

    assert!(rt.state.song.ctl.undo()?);
    assert_eq!(published(&rt.state), expected);
    assert!(rt.state.song.ctl.undo()? && Arc::ptr_eq(&original, rt.state.song.doc()));
    Ok(())
}

#[test]
fn invert_button_cancels_and_rejects_stale_selection_or_revision() -> anyhow::Result<()> {
    let mut rt = select_pair_in(super::tests::studio_runtime_sized(1440., 620.)?)?;
    open_edits(&mut rt);
    let original = rt.state.song.doc().clone();
    let clip = current(&rt.state).unwrap().clone();
    let open = |rt: &mut Runtime<Studio>| {
        rt.click("notes-invert");
        rt.frame(0.016);
        assert!(rt.find("notes-invert-entry").is_some());
    };

    // Real pointer toolbar path + Escape cancel.
    open(&mut rt);
    key(&mut rt, rune::Key::Escape);
    assert!(rt.find("notes-invert-entry").is_none());
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));

    // Blur cancel.
    open(&mut rt);
    rt.update(|_, tx| tx.focus("notes-toolbar", false));
    rt.frame(0.016);
    assert!(rt.find("notes-invert-entry").is_none());
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));

    // Stale selection guard.
    open(&mut rt);
    rt.state.notes.batch.clear();
    key(&mut rt, rune::Key::Enter);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));

    // Restore pair selection and test stale revision guard preserving redo.
    rt.update(|s, _| {
        super::select(s, 0);
        batch::toggle(s, &clip, 1);
    });
    rt.frame(0.016);
    open(&mut rt);
    rt.state.song.ctl.insert_note(&clip, 0, 41, 12, 100)?;
    assert!(rt.state.song.ctl.undo()?);
    key(&mut rt, rune::Key::Enter);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().redo_len(), 1);

    // Collision refusal via UI: insert unselected note at tick 240 key 56, then invert about 60.
    rt.update(|s, _| {
        s.song.ctl.insert_note(&clip, 240, 56, 120, 80).unwrap();
    });
    rt.frame(0.016);
    let after_insert = rt.state.song.doc().clone();
    let clip2 = current(&rt.state).unwrap().clone();
    rt.update(|s, _| {
        super::select(s, 0);
        batch::toggle(s, &clip2, 1);
    });
    rt.frame(0.016);
    open(&mut rt);
    key(&mut rt, rune::Key::Command('a'));
    rt.paste("60");
    rt.frame(0.016);
    key(&mut rt, rune::Key::Enter);
    assert!(rt.find("notes-invert-entry").is_some());
    assert!(rt.state.notice.contains("collide"), "{}", rt.state.notice);
    assert!(Arc::ptr_eq(&after_insert, rt.state.song.doc()));
    Ok(())
}

#[test]
fn invert_toolbar_hides_in_compact_tiers_and_roves_by_keyboard() -> anyhow::Result<()> {
    fn check_compact(w: f32, h: f32) -> anyhow::Result<()> {
        let mut rt = select_pair_in(super::tests::studio_runtime_sized(w, h)?)?;
        if h >= 230. {
            open_edits(&mut rt);
        }
        assert!(rt.find("notes-invert").is_none(), "{w}x{h}");
        assert!(
            !super::toolbar_model(&rt.state)
                .iter()
                .any(|(k, _)| k == "notes-invert"),
            "{w}x{h}"
        );
        let shortcut = rune::KeyEvent {
            key: rune::Key::Command('i'),
            mods: Mods {
                ctrl: true,
                cmd: true,
                shift: true,
                ..Default::default()
            },
        };
        rt.update(|_, tx| tx.focus("notes-grid", true));
        rt.frame(0.016);
        rt.key(shortcut.clone());
        rt.key_up(shortcut);
        rt.frame(0.016);
        assert!(rt.find("notes-invert-entry").is_some(), "{w}x{h}");
        key(&mut rt, rune::Key::Escape);
        assert!(rt.find("notes-invert-entry").is_none(), "{w}x{h}");
        Ok(())
    }
    // Keep the wide runtime out of the caller's debug stack frame during compact checks.
    fn check_wide() -> anyhow::Result<()> {
        // Keyboard toolbar roving stop at 1440x620 activates notes-invert via Enter.
        let mut rt = select_pair_in(super::tests::studio_runtime_sized(1440., 620.)?)?;
        open_edits(&mut rt);
        rt.update(|s, tx| {
            s.notes.toolbar_cursor = Some("notes-invert".to_owned());
            tx.focus("notes-toolbar", true);
        });
        rt.frame(0.016);
        key(&mut rt, rune::Key::Enter);
        assert!(rt.find("notes-invert-entry").is_some());
        Ok(())
    }

    check_compact(1280., 620.)?;
    check_compact(850., 480.)?;
    check_wide()
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn mounted_retrograde_pointer_and_keyboard_preview_matches_published_and_inverts()
-> anyhow::Result<()> {
    let mut rt = selected_pair()?;
    let original = published(&rt.state);
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();

    // Pointer path: Tools -> Retrograde -> prefilled bounds -> Escape cancel.
    rt.click("notes-transforms");
    rt.settle_all();
    let panel_el = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some("notes-transform-panel"))
        .expect("notes-transform-panel mounted");
    let retro_el = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some("notes-retrograde"))
        .expect("notes-retrograde button in Tools panel");
    assert!(
        retro_el.rect[0] + retro_el.rect[2] <= panel_el.rect[0] + panel_el.rect[2] + 0.5,
        "notes-retrograde button ({:?}) must fit inside notes-transform-panel ({:?})",
        retro_el.rect,
        panel_el.rect
    );
    assert!(
        retro_el
            .label
            .as_deref()
            .is_some_and(|l| l.contains("half-open") && l.contains("clip source ticks"))
    );
    rt.click("notes-retrograde");
    rt.settle_all();
    assert!(rt.find("notes-transform-panel").is_none());
    assert!(rt.find("notes-retrograde-entry").is_some());
    assert!(
        rt.elements()
            .iter()
            .any(|e| { !e.exiting && e.text.as_deref().is_some_and(|t| t.contains("[240, 914)")) }),
        "preview caption must disclose half-open clip source bounds"
    );
    key(&mut rt, rune::Key::Escape);
    rt.settle_all();
    assert!(rt.find("notes-retrograde-entry").is_none());
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);

    // Keyboard path: grid-local 'x' -> explicit bounds -> preview equals published -> Enter commit.
    key(&mut rt, rune::Key::Text("x".into()));
    rt.settle_all();
    assert!(rt.find("notes-retrograde-entry").is_some());
    rt.paste("240 1200");
    rt.frame(0.016);
    let grid = Controller::midi_grid(current(&rt.state).unwrap())?;
    let preview_notes = super::length::preview(&rt.state, &grid)
        .expect("retrograde preview")
        .into_owned();
    assert_eq!(preview_notes.len(), 2);
    let (short, full) = super::length::preview_caption(&rt.state, &preview_notes)
        .expect("live retrograde preview caption");
    assert_eq!(short, "Rev [240, 1200)");
    assert!(
        full.starts_with("Retrograde [240, 1200)") && full.contains("half-open clip source ticks"),
        "live bounds must lead caption before truncation: {full}"
    );
    assert!(
        rt.state.notice.contains("[240, 1200)") && !rt.state.notice.contains("[240, 914)"),
        "footer notice must track live bounds, got: {}",
        rt.state.notice
    );
    key(&mut rt, rune::Key::Enter);
    rt.settle_all();
    assert!(rt.find("notes-retrograde-entry").is_none());
    assert_pair_selected(&rt.state);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);

    let after = published(&rt.state);
    let preview_tuples: Vec<_> = preview_notes
        .iter()
        .map(|n| (n.key, n.start, n.duration, n.velocity))
        .collect();
    assert_eq!(after[..2], preview_tuples[..]);
    assert_eq!(after[2..], original[2..]);

    // Double-inverse via keyboard restores exact original notes.
    key(&mut rt, rune::Key::Text("x".into()));
    rt.settle_all();
    rt.paste("240 1200");
    rt.frame(0.016);
    key(&mut rt, rune::Key::Enter);
    rt.settle_all();
    assert_eq!(published(&rt.state), original);
    assert_pair_selected(&rt.state);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 2);

    assert!(rt.state.song.ctl.undo()?);
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn mounted_retrograde_guards_stale_selection_revision_errors_and_input_precedence()
-> anyhow::Result<()> {
    let mut rt = selected_pair()?;
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();

    // Open via 'x' and verify accessible label.
    key(&mut rt, rune::Key::Text("x".into()));
    rt.settle_all();
    let entry_el = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some("notes-retrograde-entry"))
        .expect("notes-retrograde-entry mounted");
    assert!(
        entry_el
            .label
            .as_deref()
            .is_some_and(|l| l.contains("half-open") && l.contains("clip source ticks"))
    );

    // Invalid syntax and partial bound crossing keep the entry open with an error notice and no history.
    for bad in ["960 960", "300 914"] {
        rt.update(|_, tx| tx.select_all_text("notes-retrograde-entry"));
        rt.frame(0.016);
        rt.paste(bad);
        rt.frame(0.016);
        key(&mut rt, rune::Key::Enter);
        rt.settle_all();
        assert!(rt.find("notes-retrograde-entry").is_some(), "bad={bad}");
        assert!(!rt.state.notice.is_empty(), "error notice for {bad}");
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    }

    // Input precedence: while text input is focused, space/piano/grid shortcuts do not fire.
    for ch in [" ", "a", "x", "r", "p", "."] {
        key(&mut rt, rune::Key::Text(ch.into()));
        rt.frame(0.016);
    }
    assert!(
        !rt.state.playing,
        "Space must not start transport while typing bounds"
    );
    assert!(
        rt.find("notes-retrograde-entry").is_some(),
        "Grid shortcuts must not steal focus from retrograde entry"
    );
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));

    // Selection change while open cancels/unmounts the draft.
    rt.click(&cell_key(&rt.state, 64, 240));
    rt.settle_all();
    assert!(rt.find("notes-retrograde-entry").is_none());
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));

    // Revision change while open invalidates the pinned target so Enter cannot apply stale edit.
    let mut rt = selected_pair()?;
    let original = published(&rt.state);
    key(&mut rt, rune::Key::Text("x".into()));
    rt.settle_all();
    assert!(rt.find("notes-retrograde-entry").is_some());
    let clip = current(&rt.state).unwrap().clone();
    rt.state.song.ctl.set_note_velocity(&clip, 2, 101)?;
    rt.frame(0.016);
    // Entry unmounts automatically once target.resolve(s) returns None on revision mismatch.
    assert!(rt.find("notes-retrograde-entry").is_none());
    assert_eq!(published(&rt.state)[..2], original[..2]);
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn mounted_compact_retrograde_works_via_tools_and_keyboard() -> anyhow::Result<()> {
    let mut rt = super::tests::studio_runtime_sized(740., 220.)?;
    rt.frame(0.);
    rt.click(&cell_key(&rt.state, 64, 240));
    rt.frame(0.016);
    let before = rt.state.song.doc().clone();

    rt.click("notes-transforms");
    rt.settle_all();
    assert!(rt.find("notes-retrograde").is_some());
    rt.click("notes-retrograde");
    rt.settle_all();
    assert!(rt.find("notes-retrograde-entry").is_some());
    rt.paste("240 960");
    rt.frame(0.016);
    let grid = Controller::midi_grid(current(&rt.state).unwrap())?;
    let preview_notes = super::length::preview(&rt.state, &grid)
        .expect("compact retrograde preview")
        .into_owned();
    let (short, full) = super::length::preview_caption(&rt.state, &preview_notes)
        .expect("compact retrograde preview caption");
    assert_eq!(short, "Rev [240, 960)");
    assert!(
        full.starts_with("Retrograde [240, 960)") && full.contains("half-open clip source ticks"),
        "compact caption: {full}"
    );
    key(&mut rt, rune::Key::Enter);
    rt.settle_all();
    assert!(rt.find("notes-retrograde-entry").is_none());
    // Note 0 was (64, 240, 360, 87). In [240, 960), start' = 240 + 960 - (240 + 360) = 600.
    assert_eq!(published(&rt.state)[0], (64, 600, 360, 87));
    // Keyboard 'x' also works in compact layout and Escape cancels without history.
    key(&mut rt, rune::Key::Text("x".into()));
    rt.settle_all();
    assert!(rt.find("notes-retrograde-entry").is_some());
    key(&mut rt, rune::Key::Escape);
    rt.settle_all();
    assert!(rt.find("notes-retrograde-entry").is_none());
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}
