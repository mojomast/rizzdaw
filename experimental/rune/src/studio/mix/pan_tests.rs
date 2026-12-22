//! Exercise the actual Studio mounts, including the enclosing scroll and key owners.
use super::*;
use rune::{AppSpec, Cursor, ElementInfo, Env, KeyEvent, Runtime};

fn mounted(bottom_height: Option<f32>) -> anyhow::Result<Runtime<Studio>> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/afterglow/Afterglow.rizz.json");
    let mut studio = Studio::new(crate::Score::load(&path, true)?);
    studio.ui_zoom = 1.;
    #[cfg(feature = "workspace-experimental")]
    crate::workspace::open(&mut studio);
    let size = (1920., 1200.);
    let mut rt = AppSpec {
        on_key: Some(crate::studio_key),
        ..AppSpec::without_init("Studio", size, crate::view)
    }
    .with_state(studio)
    .on_key_capture(crate::studio_key_capture)
    .modifier_keys()
    .headless_runtime(size, Env::new(true, 1.));
    rt.frame(0.);
    rt.update(|s, _| {
        s.layout.bottom_open = bottom_height.is_some();
        if let Some(height) = bottom_height {
            s.layout.bottom_tab = crate::layout::BottomTab::Mixer;
            s.layout.bottom_height_mixer = height;
        } else {
            s.switch(crate::Page::Mixer);
        }
    });
    rt.settle_all();
    rt.frame(0.016);
    assert_eq!(rt.find("arrangement").is_some(), bottom_height.is_some());
    Ok(rt)
}

fn element(rt: &Runtime<Studio>, key: &str) -> ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing {key}"))
}

fn press(rt: &mut Runtime<Studio>, key: Key) {
    let event = KeyEvent::from(key);
    rt.key(event.clone());
    rt.key_up(event);
    rt.frame(0.016);
}

#[test]
fn r10_pan_axes_preview_and_one_history_in_page_and_dock() -> anyhow::Result<()> {
    for bottom in [None, Some(520.)] {
        for (dx, dy, expected) in [(25., 0., 0.), (0., -25., 0.25), (0., 25., -0.25)] {
            let mut rt = mounted(bottom)?;
            let before = rt.state.song.doc().clone();
            let id = before.tracks()[0].id();
            assert_eq!(before.tracks()[0].pan(), 0.);
            let depth = rt.state.song.ctl.undo_stack().undo_len();
            let knob = format!("mix-pan-{id}");
            let (x, y) = rt.find(&knob).unwrap();
            let idle = element(&rt, &knob);
            rt.pointer_move(x, y);
            rt.frame(0.016);
            let hover = element(&rt, &knob);
            let cursor = rt.cursor();
            rt.pointer_down(x, y);
            rt.frame(0.016);
            rt.pointer_move(x + dx, y + dy);
            rt.frame(0.016);
            let adjusting = element(&rt, &knob);
            assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
            assert_eq!(input_control(&rt.state, Target::Pan(id)).value(), expected);
            rt.pointer_up(x + dx, y + dy);
            rt.frame(0.016);
            assert_eq!(rt.state.song.doc().tracks()[0].pan(), expected);
            let history = rt.state.song.ctl.undo_stack();
            if dy == 0. {
                assert_eq!(history.undo_len(), depth);
            } else {
                assert_eq!(history.undo_len(), depth + 1);
                assert_eq!(history.undo_label(), Some("Track Pan"));
                assert!(rt.state.song.ctl.undo()?);
                assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
            }
            assert_eq!(cursor, Cursor::ResizeNs);
            assert_ne!(idle.effective_fill, hover.effective_fill);
            assert_ne!(idle.fill, adjusting.fill);
            let cue = element(&rt, &format!("mix-pan-cue-{id}"));
            assert!(cue.text.as_deref().is_some_and(|v| v.contains("↑↓")));
            assert!(
                cue.rect[1] + cue.rect[3] <= element(&rt, &format!("mix-readout-pan-{id}")).rect[1]
            );
        }
    }
    Ok(())
}

#[test]
fn r10_pan_signed_entry_and_knob_reset_leave_offset_alone() -> anyhow::Result<()> {
    use rizzdaw_rune::controller::routing::MixAutomationLane;
    let mut rt = mounted(None)?;
    let id = rt.state.song.doc().tracks()[0].id();
    rt.state.song.ctl.edit_mix_automation(
        id,
        MixAutomationLane::Pan,
        None,
        Some(rizz_engine::mix::Point {
            tick: 120,
            value: 0.5,
        }),
    )?;
    rt.update(|_, tx| tx.instant());
    rt.frame(0.016);
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let readout = format!("mix-readout-pan-{id}");
    let field = format!("mix-entry-pan-{id}");
    rt.click(&readout);
    rt.frame(0.016);
    assert!(element(&rt, &field).focused);
    rt.paste("+1.1");
    press(&mut rt, Key::Enter);
    assert!(element(&rt, &field).focused);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    press(&mut rt, Key::Command('a'));
    rt.paste("-0.375");
    press(&mut rt, Key::Enter);
    let changed = rt.state.song.doc().clone();
    assert_eq!(changed.track(id).unwrap().pan(), -0.375);
    assert!(element(&rt, "mix-bank").focused);
    let knob = format!("mix-pan-{id}");
    let (x, y) = rt.find(&knob).unwrap();
    rt.pointer_move(x, y);
    for _ in 0..2 {
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.016);
    }
    let track = rt.state.song.doc().track(id).unwrap();
    assert_eq!(track.pan(), 0.);
    assert_eq!(v2::Patch::read(track).unwrap().pan[0].value, 0.5);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 2);
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&changed, rt.state.song.doc()));
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert!(element(&rt, &knob).help.unwrap().contains("Double-click"));
    let help = element(&rt, &readout).help.unwrap();
    assert!(help.contains("-0.25") && help.contains("+0.25") && help.contains("0 to reset"));
    Ok(())
}

#[test]
fn r10_pan_compact_keyboard_entry_and_audio_unavailable() -> anyhow::Result<()> {
    for compact in [false, true] {
        let mut rt = mounted(Some(if compact { 220. } else { 520. }))?;
        let id = rt.state.song.doc().tracks()[0].id();
        let knob = format!("mix-pan-{id}");
        let readout = if compact {
            format!("mix-precision-pan-{id}")
        } else {
            format!("mix-readout-pan-{id}")
        };
        assert_eq!(rt.find(&knob).is_none(), compact);
        rt.click(&format!("mix-select-{id}"));
        rt.frame(0.016);
        press(&mut rt, Key::Down);
        assert!(element(&rt, "mix-bank").focused);
        assert!(element(&rt, if compact { &readout } else { &knob }).item_selected);
        let before = rt.state.song.doc().clone();
        rt.update(|s, _| s.lost = true);
        rt.frame(0.016);
        assert!(element(&rt, &readout).disabled);
        if !compact {
            assert!(element(&rt, &knob).disabled);
        }
        press(&mut rt, Key::PageUp);
        press(&mut rt, Key::Enter);
        assert!(rt.state.mix.entry.is_none());
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.update(|s, _| s.lost = false);
        rt.frame(0.016);
        let help = element(&rt, &readout).help.unwrap();
        assert!(help.contains("Page Up") && help.contains("Enter"));
        let up = KeyEvent::from(Key::PageUp);
        rt.key(up.clone());
        rt.frame(0.016);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.key_up(up);
        rt.frame(0.016);
        assert_eq!(rt.state.song.doc().track(id).unwrap().pan(), 0.1);
        press(&mut rt, Key::Enter);
        rt.paste("+0.25");
        press(&mut rt, Key::Enter);
        assert_eq!(rt.state.song.doc().track(id).unwrap().pan(), 0.25);
        assert!(element(&rt, "mix-bank").focused);
    }
    Ok(())
}
