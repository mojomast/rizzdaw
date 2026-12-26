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

/// These mounted tests intentionally use a lightweight AppSpec without the
/// application's poll callback. Drive the mixer portion explicitly where the
/// behavior under test is poll-owned, matching the production frame loop.
fn mixer_poll_frame(rt: &mut Runtime<Studio>) {
    rt.update(|s, tx| {
        poll(s, tx);
    });
    rt.frame(0.016);
}

#[test]
fn r12_pan_entry_owns_text_before_first_mount_commit() -> anyhow::Result<()> {
    let mut rt = mounted(None)?;
    let id = rt.state.song.doc().tracks()[0].id();
    rt.update(|s, tx| open_entry(s, Target::Pan(id), "0".into(), tx));
    assert!(rt.state.mix.entry.is_some());
    for key in [Key::Text("2".into()), Key::Text("5".into())] {
        let event = KeyEvent::from(key);
        rt.key(event.clone());
        rt.key_up(event);
    }
    let shifted_r = KeyEvent {
        key: Key::Text("R".into()),
        mods: rune::Mods::SHIFT,
    };
    rt.key(shifted_r.clone());
    rt.key_up(shifted_r);
    rt.frame(0.016);
    let entry = rt.state.mix.entry.as_ref().expect("pan entry");
    assert_eq!(entry.edit.text, "25R");
    assert!(rt.state.mix.popup.is_none());
    assert!(element(&rt, &entry_key(Target::Pan(id))).focused);
    rt.key(KeyEvent::from(Key::Enter));
    rt.frame(0.016);
    assert!(rt.state.mix.entry.is_none());
    assert!(element(&rt, "mix-bank").focused);

    rt.update(|s, tx| open_entry(s, Target::Pan(id), "0".into(), tx));
    press(&mut rt, Key::Escape);
    assert!(rt.state.mix.entry.is_none());
    assert_eq!(rt.presented_focus_key(), Some("mix-bank"));
    assert!(element(&rt, "mix-bank").focused);
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn r13_send_entry_owns_text_before_first_mount_commit() -> anyhow::Result<()> {
    use rizzdaw_rune::mixer::ReturnKind;

    let mut rt = mounted(None)?;
    let source = rt.state.song.doc().tracks()[0].id();
    let bus = rt.state.song.ctl.add_return(ReturnKind::Empty)?;
    let strips = rt.state.song.ctl.mixer_strips();
    let owner = strips
        .iter()
        .find(|strip| strip.track == source)
        .expect("source projection");
    let intent = owner
        .intent(Action::Send {
            index: 0,
            value: Some(SendSlot {
                target: bus,
                db: -12.,
                pre: false,
            }),
        })
        .expect("fixture send intent");
    rt.state.song.ctl.apply_mixer_intent(intent)?;
    rt.frame(0.016);

    let target = RoutingTarget::SendLevel {
        track: source,
        index: 0,
    };
    rt.update(|s, tx| open_routing_entry(s, target, "-12".into(), tx));
    assert!(rt.state.mix.routing_entry.is_some());
    for key in [Key::Text("-".into()), Key::Text("3".into())] {
        let event = KeyEvent::from(key);
        rt.key(event.clone());
        rt.key_up(event);
    }
    rt.frame(0.016);
    assert_eq!(rt.state.mix.send_entry.ui.draft.text, "-3");
    assert!(element(&rt, &routing_entry_key(target)).focused);
    rt.key(KeyEvent::from(Key::Enter));
    rt.frame(0.016);
    assert!(rt.state.mix.routing_entry.is_none());
    assert_eq!(routing_strip(&rt.state, source).unwrap().sends[0].db, -3.);
    assert!(element(&rt, "mix-bank").focused);

    rt.update(|s, tx| open_routing_entry(s, target, "-12".into(), tx));
    press(&mut rt, Key::Escape);
    assert!(rt.state.mix.routing_entry.is_none());
    assert!(!rt.state.mix.send_entry.ui.active);
    assert_eq!(rt.presented_focus_key(), Some("mix-bank"));
    assert!(element(&rt, "mix-bank").focused);
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn pan_entry_owns_typed_r_until_focus_returns_to_the_bank() -> anyhow::Result<()> {
    for height in [None, Some(220.)] {
        let mut rt = mounted(height)?;
        let before = rt.state.song.doc().clone();
        let id = before.tracks()[0].id();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        rt.click(&format!("mix-select-{id}"));
        rt.frame(0.016);
        press(&mut rt, Key::Down);
        press(&mut rt, Key::Enter);
        let field = format!("mix-entry-pan-{id}");
        assert!(element(&rt, &field).focused);
        // Pasting the entire value would bypass the single-key routing shortcut.
        for ch in ["2", "5", "R"] {
            press(&mut rt, Key::Text(ch.into()));
        }
        assert!(element(&rt, &field).focused);
        assert_eq!(rt.state.mix.entry.as_ref().unwrap().edit.text, "25R");
        assert!(rt.find("mix-route-title").is_none());
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        press(&mut rt, Key::Enter);
        assert_eq!(rt.state.song.doc().track(id).unwrap().pan(), 0.25);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        assert!(element(&rt, "mix-bank").focused);
        press(&mut rt, Key::Text("R".into()));
        assert!(rt.find("mix-route-title").is_some());
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    }
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn r12_routes_in_default_and_compact_docks_connect_and_undo_without_resize() -> anyhow::Result<()> {
    for height in [300., 220.] {
        let mut rt = mounted(Some(height))?;
        let source = rt.state.song.doc().tracks()[0].id();
        let select = format!("mix-select-{source}");
        rt.click(&select);
        rt.frame(0.016);
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        let panel = element(&rt, "mix-panel").rect;
        let bank = element(&rt, "mix-bank").rect;
        let fader = format!("mix-volume-{source}");
        let position = element(&rt, &fader).rect;
        assert!(rt.find(&send_target_key(source, 0)).is_none());
        let [x, y, width, h] = element(&rt, "mix-route-open").rect;
        assert!(x >= panel[0] && y >= panel[1] && y + h <= bank[1] && h >= 24.);
        assert!(x + width <= element(&rt, "mix-point-open").rect[0]);
        let label = |rt: &Runtime<Studio>, key: &str| element(rt, key).text.unwrap();
        assert!(label(&rt, "mix-route-action").contains("Sends & returns"));
        assert!(label(&rt, "mix-route-channel").contains("01  Carbon break"));
        assert!(label(&rt, "mix-route-summary").contains("+ Send"));

        // Route through the real Studio keyboard owners, with separate consent
        // (and separate undo steps) for a new return and the connection.
        press(&mut rt, Key::Text("r".into()));
        assert!(label(&rt, "mix-route-title").contains("Carbon break"));
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.click("mix-route-reverb");
        rt.frame(0.016);
        let added = rt.state.song.doc().clone();
        let bus = added.tracks().last().unwrap();
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        assert!(routing_strip(&rt.state, source).unwrap().sends.is_empty());
        assert!(element(&rt, "mix-send-search").focused);
        press(&mut rt, Key::Enter);
        assert!(element(&rt, "mix-bank").focused);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 2);
        assert_eq!(
            routing_strip(&rt.state, source).unwrap().sends,
            vec![SendSlot {
                target: bus.id(),
                db: -12.,
                pre: false
            }]
        );
        let summary = label(&rt, "mix-route-summary");
        let connected = rt.state.song.doc().clone();
        assert!(
            summary.contains("Post")
                && summary.contains("-12.00 dB")
                && summary.contains(bus.name())
        );
        assert_eq!(element(&rt, "mix-panel").rect, panel);
        assert_eq!(element(&rt, &fader).rect, position);

        // Both strip badges must work as independent targets. The return
        // points back at the real sender, not the arrangement selection.
        for (id, count) in [(bus.id(), "←1"), (source, "→1")] {
            let badge = format!("mix-route-badge-{id}");
            let [bx, by, bw, bh] = element(&rt, &badge).rect;
            let [nx, _, nw, _] = element(&rt, &format!("mix-channel-name-{id}")).rect;
            assert!(nx + nw <= bx && bw >= 24. && bh >= 24.);
            assert!(by + bh <= element(&rt, &format!("mix-mute-{id}")).rect[1]);
            assert_eq!(label(&rt, &format!("mix-route-count-{id}")), count);
            rt.click(&badge);
            rt.frame(0.016);
            assert_eq!(rt.state.mix.cursor, Some(MixerStrip::Track(id)));
            if id == bus.id() {
                assert!(label(&rt, "mix-route-title").contains(bus.name()));
                assert!(label(&rt, "mix-route-feed-0-label").contains("Carbon break"));
                assert!(element(&rt, "mix-route-feed-0").focused);
                press(&mut rt, Key::Enter);
                assert!(element(&rt, "mix-send-search").focused);
                assert!(label(&rt, "mix-send-preview").contains("Carbon break"));
                assert!(Arc::ptr_eq(&connected, rt.state.song.doc()));
                // First Escape cancels the chooser's pending pair only.
                assert!(rt.state.mix.chooser.ui.pending_source.is_some());
                press(&mut rt, Key::Escape);
                assert!(rt.state.mix.chooser.ui.pending_source.is_none());
                assert!(element(&rt, "mix-send-search").focused);
            } else {
                assert!(element(&rt, "mix-route-edit-0").focused);
            }
            press(&mut rt, Key::Escape);
            assert!(rt.state.mix.popup.is_none());
            assert!(element(&rt, "mix-bank").focused);
            assert_eq!(rt.state.mix.cursor, Some(MixerStrip::Track(id)));
            assert!(Arc::ptr_eq(&connected, rt.state.song.doc()));
        }
        rt.click("mix-route-open");
        rt.frame(0.016);
        assert!(label(&rt, "mix-route-slot-0").contains(bus.name()));
        press(&mut rt, Key::Escape);
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&added, rt.state.song.doc()));
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    }
    Ok(())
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
fn w094_pan_ctrl_a_replacement_escape_never_reaches_arrangement() -> anyhow::Result<()> {
    let mut rt = mounted(Some(520.))?;
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let id = before.tracks()[0].id();
    let field = format!("mix-entry-pan-{id}");
    rt.click(&format!("mix-readout-pan-{id}"));
    rt.frame(0.016);
    assert!(element(&rt, &field).focused);
    rt.paste("+1.1");
    press(&mut rt, Key::Command('a'));
    assert!(
        rt.state.edit.group.is_empty(),
        "Ctrl+A inside the numeric pan entry must not select arrangement clips"
    );
    rt.paste("-0.375");
    rt.frame(0.016);
    assert_eq!(rt.state.mix.entry.as_ref().unwrap().edit.text, "-0.375");
    assert!(element(&rt, &field).focused);

    press(&mut rt, Key::Escape);
    assert!(rt.state.mix.entry.is_none());
    assert_eq!(rt.presented_focus_key(), Some("mix-bank"));
    assert!(element(&rt, "mix-bank").focused);
    assert!(rt.state.edit.group.is_empty());
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    Ok(())
}

#[test]
fn w094_menu_close_preserves_pan_entry_text_and_focus() -> anyhow::Result<()> {
    let mut rt = mounted(Some(520.))?;
    let before = rt.state.song.doc().clone();
    let id = before.tracks()[0].id();
    let field = format!("mix-entry-pan-{id}");
    rt.click(&format!("mix-readout-pan-{id}"));
    rt.frame(0.016);
    assert!(element(&rt, &field).focused);
    rt.paste("25");
    rt.frame(0.016);

    rt.click("menu-edit");
    rt.frame(0.016);
    assert!(rt.state.menus.is_open());
    mixer_poll_frame(&mut rt);
    press(&mut rt, Key::Escape);
    assert!(!rt.state.menus.is_open());
    mixer_poll_frame(&mut rt);
    assert_eq!(rt.state.mix.entry.as_ref().unwrap().edit.text, "25");
    assert!(element(&rt, &field).focused);

    press(&mut rt, Key::Text("R".into()));
    assert_eq!(rt.state.mix.entry.as_ref().unwrap().edit.text, "25R");
    press(&mut rt, Key::Escape);
    assert!(rt.state.mix.entry.is_none());
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));

    rt.click(&format!("mix-readout-pan-{id}"));
    rt.frame(0.016);
    rt.paste("33");
    rt.click(&format!("mix-mute-{id}"));
    rt.frame(0.016);
    mixer_poll_frame(&mut rt);
    assert!(
        rt.state.mix.entry.is_none(),
        "an ordinary outside click must still cancel the draft after one poll"
    );
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn w094_menu_close_preserves_send_entry_text_and_focus() -> anyhow::Result<()> {
    use rizzdaw_rune::mixer::ReturnKind;

    let mut rt = mounted(Some(520.))?;
    let source = rt.state.song.doc().tracks()[0].id();
    let bus = rt.state.song.ctl.add_return(ReturnKind::Empty)?;
    let strips = rt.state.song.ctl.mixer_strips();
    let owner = strips
        .iter()
        .find(|strip| strip.track == source)
        .expect("source projection");
    let intent = owner
        .intent(Action::Send {
            index: 0,
            value: Some(SendSlot {
                target: bus,
                db: -12.,
                pre: false,
            }),
        })
        .expect("fixture send intent");
    rt.state.song.ctl.apply_mixer_intent(intent)?;
    rt.frame(0.016);
    let before = rt.state.song.doc().clone();
    let target = RoutingTarget::SendLevel {
        track: source,
        index: 0,
    };
    let field = routing_entry_key(target);
    rt.update(|s, tx| open_routing_entry(s, target, "-12".into(), tx));
    rt.frame(0.016);
    assert!(element(&rt, &field).focused);
    rt.paste("-8");
    rt.frame(0.016);
    assert_eq!(rt.state.mix.send_entry.ui.draft.text, "-8");

    rt.click("menu-edit");
    rt.frame(0.016);
    assert!(rt.state.menus.is_open());
    mixer_poll_frame(&mut rt);
    press(&mut rt, Key::Escape);
    assert!(!rt.state.menus.is_open());
    mixer_poll_frame(&mut rt);
    assert_eq!(rt.state.mix.send_entry.ui.draft.text, "-8");
    assert!(rt.state.mix.routing_entry.is_some());
    assert!(element(&rt, &field).focused);

    press(&mut rt, Key::Escape);
    assert!(rt.state.mix.routing_entry.is_none());
    assert!(!rt.state.mix.send_entry.ui.active);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn w094_floating_send_activation_matrix() -> anyhow::Result<()> {
    use rizzdaw_rune::mixer::ReturnKind;

    let mut rt = mounted(None)?;
    let source = rt.state.song.doc().tracks()[0].id();
    let bus = rt.state.song.ctl.add_return(ReturnKind::Empty)?;
    let strips = rt.state.song.ctl.mixer_strips();
    let owner = strips
        .iter()
        .find(|strip| strip.track == source)
        .expect("source projection");
    let intent = owner
        .intent(Action::Send {
            index: 0,
            value: Some(SendSlot {
                target: bus,
                db: -12.,
                pre: false,
            }),
        })
        .expect("fixture send intent");
    rt.state.song.ctl.apply_mixer_intent(intent)?;
    rt.frame(0.016);
    rt.update(|s, tx| crate::float::float(s, crate::float::Panel::Mixer, tx));
    rt.frame(0.016);
    let host = rt.state.float_handles[crate::float::Panel::Mixer.key()]
        .key()
        .to_owned();
    rt.with_window(&host, |w| {
        let popup_open = |w: &Runtime<Studio>| {
            matches!(
                w.state.mix.popup,
                Some(RoutingPopup::Send { track, index: 0 }) if track == source
            )
        };
        let escape = |w: &mut Runtime<Studio>| {
            let event = KeyEvent::from(Key::Escape);
            w.key(event.clone());
            w.key_up(event);
            w.frame(0.016);
        };
        w.window_focus(false);
        w.frame(0.016);
        let target_key = send_target_key(source, 0);
        w.click(&target_key);
        w.frame(0.016);
        assert!(
            popup_open(w),
            "inactive floating mixer first click did not activate the send target"
        );
        escape(w);
        escape(w);
        assert!(!popup_open(w));
        w.window_focus(true);
        w.frame(0.016);
        assert!(w.find(&target_key).is_some());
        w.click(&target_key);
        w.frame(0.016);
        assert!(popup_open(w));
        escape(w);
        escape(w);
        assert!(!popup_open(w));

        w.click(&format!("mix-select-{source}"));
        w.frame(0.016);
        for _ in 0..3 {
            let event = KeyEvent::from(Key::Down);
            w.key(event.clone());
            w.key_up(event);
            w.frame(0.016);
        }
        assert_eq!(w.state.mix.control_row, MixerControlRow::Send(0));
        let enter = |w: &mut Runtime<Studio>| {
            let event = KeyEvent::from(Key::Enter);
            w.key(event.clone());
            w.key_up(event);
            w.frame(0.016);
        };
        enter(w);
        assert!(popup_open(w));
        escape(w);
        escape(w);
        assert!(!popup_open(w));

        let target = RoutingTarget::SendLevel {
            track: source,
            index: 0,
        };
        w.click(&target.control_key());
        w.frame(0.016);
        assert_eq!(w.state.mix.control_row, MixerControlRow::Send(0));
        assert_eq!(w.state.mix.control_column, 1);
        enter(w);
        assert!(w.state.mix.routing_entry.is_some());
        assert!(element(w, &routing_entry_key(target)).focused);
    })
    .expect("floating mixer host");
    Ok(())
}

#[test]
fn w094_pointer_bus_selection_owns_keyboard_focus() -> anyhow::Result<()> {
    use rizzdaw_rune::mixer::ReturnKind;

    let mut rt = mounted(Some(520.))?;
    let bus = rt.state.song.ctl.add_return(ReturnKind::Empty)?;
    rt.frame(0.016);
    rt.click(&format!("mix-select-{bus}"));
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("mix-bank"));
    assert!(element(&rt, "mix-bank").focused);
    assert_eq!(rt.state.mix.cursor, Some(MixerStrip::Track(bus)));
    assert!(element(&rt, &format!("mix-select-{bus}")).item_selected);

    press(&mut rt, Key::Down);
    assert_eq!(rt.state.mix.control_row, MixerControlRow::Pan);
    assert!(element(&rt, &format!("mix-pan-{bus}")).item_selected);
    press(&mut rt, Key::Enter);
    let field = format!("mix-entry-pan-{bus}");
    assert!(element(&rt, &field).focused);
    press(&mut rt, Key::Escape);
    assert_eq!(rt.presented_focus_key(), Some("mix-bank"));
    assert_eq!(rt.state.mix.cursor, Some(MixerStrip::Track(bus)));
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
