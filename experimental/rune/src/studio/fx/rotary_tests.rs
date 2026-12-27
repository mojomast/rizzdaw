//! Pointer journeys through Studio's Devices page and the Gain/Pan pedal.
use super::{BuiltinKind, DeviceKind, Studio};
use anyhow::{Result, ensure};
use rune::{AppSpec, Env, Key, KeyEvent, Mods, PhysicalInput, Pick, Runtime, accesskit};
use rune::{GesturePhase, WheelEvent};
use std::{env, fs, path::Path, process::Command, sync::Arc};

type Mounted = Runtime<Studio>;
const PAN: &str = "fx-param-pan";

// Studio reads browser preferences during construction. Redirect the child
// before loading the song, without changing the profile of concurrent tests.
fn isolated(name: &str, scales: &[f32], check: fn(&mut Mounted)) -> Result<()> {
    const CHILD: &str = "RIZZ_TEST_FX_ROTARY_ROOT";
    let case = format!("fx::rotary_tests::{name}");
    let parent = rizz_persist::paths::canonical_path(Path::new(env!("CARGO_MANIFEST_DIR")))?;
    let Some(root) = env::var_os(CHILD) else {
        let scratch = rizzdaw_cli::Staging::new(&parent)?;
        let root = scratch.path();
        let mut cmd = Command::new(env::current_exe()?);
        for (key, _) in env::vars_os() {
            let upper = key.to_string_lossy().to_ascii_uppercase();
            if upper.starts_with("RIZZ_") || upper.starts_with("RUNE_") {
                cmd.env_remove(key);
            }
        }
        let status = cmd
            .current_dir(root)
            .args(["--exact", &case, "--nocapture"])
            .envs(
                [
                    CHILD,
                    "HOME",
                    "USERPROFILE",
                    "LOCALAPPDATA",
                    "APPDATA",
                    "XDG_CONFIG_HOME",
                    "XDG_DATA_HOME",
                    "XDG_CACHE_HOME",
                    "TMPDIR",
                    "TMP",
                    "TEMP",
                ]
                .map(|k| (k, root)),
            )
            .env("RIZZ_AUDIO", "0")
            .env("RIZZ_TEST_HEADLESS", "1")
            .env("RUNE_CPU_FIRST", "only")
            .status()?;
        ensure!(status.success(), "{case}: {status}");
        // An obsolete --exact selector also exits successfully.
        ensure!(fs::read_to_string(root.join("passed"))? == case);
        return Ok(());
    };
    let root = Path::new(&root);
    ensure!(root.parent() == Some(parent.as_path()) && env::current_dir()? == root);
    ensure!(env::temp_dir() == root && env::var("RIZZ_AUDIO")? == "0");
    ensure!(crate::link::AppPaths::local().local == root.join("RizzDAW-Rune"));
    ensure!(fs::read_dir(root)?.next().is_none());
    let path = crate::Controller::create(&root.join("Rotary.rizz"))?;
    for &scale in scales {
        let mut s = Studio::new(crate::Score::load(&path, true)?);
        s.null_explicit = true;
        ensure!(s.null && s.song.ctl.telemetry().null_audio && !crate::preview_allowed(&s));
        s.ui_zoom = 1.;
        s.switch(crate::Page::Devices);
        let size = (1440., 900.);
        let spec = AppSpec::without_init("Studio", size, crate::view);
        let mut rt = crate::studio_input(spec, s).headless_runtime(size, Env::new(true, scale));
        rt.poll = None;
        rt.window_focus(true);
        rt.frame(0.016);
        rt.settle_all();
        rt.click("fx-add-gain_pan");
        rt.frame(0.016);
        rt.settle_all();
        let slots = rt.state.song.doc().tracks()[0].devices();
        assert_eq!(slots.len(), 1);
        assert_eq!(slots[0].kind(), &DeviceKind::Builtin(BuiltinKind::GainPan));
        check(&mut rt);
    }
    fs::write(root.join("passed"), case)?;
    Ok(())
}

fn down(rt: &mut Mounted) -> (f32, f32) {
    rt.frame(0.7); // Separate gestures from the double-click reset.
    let (x, y) = rt.find(PAN).unwrap();
    let hit = rt
        .element_at_with(x, y, Pick::new().interactive(true))
        .unwrap();
    assert_eq!(hit.key(), Some(PAN));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(0.016);
    (x, y)
}

fn pan(rt: &Mounted) -> f32 {
    rt.state.song.doc().tracks()[0].devices()[0]
        .params()
        .get("pan")
        .unwrap_or(0.)
}

// Pan spans -1..+1 linearly in 180 logical points, starting at center.
#[track_caller]
fn expect_travel(rt: &Mounted, points: f32) {
    let actual = pan(rt);
    assert!(
        (actual - points / 90.).abs() < 0.00001,
        "{points} pt: pan = {actual}"
    );
}

fn readout(rt: &mut Mounted, text: &str) {
    let tree = rt.accessibility_tree();
    let (_, slider) = tree
        .nodes
        .iter()
        .find(|(_, n)| n.author_id() == Some(PAN))
        .unwrap();
    assert_eq!(slider.role(), accesskit::Role::Slider);
    assert_eq!(slider.label(), Some("Pan"));
    assert_eq!(slider.min_numeric_value(), Some(-1.));
    assert_eq!(slider.max_numeric_value(), Some(1.));
    assert_eq!(slider.numeric_value(), Some(f64::from(pan(rt))));
    assert_eq!(slider.value(), Some(text));
    let [x, y, w, h] = rt.presented("fx-knob-pan").unwrap().0;
    assert!(
        rt.elements().iter().any(|e| {
            let [left, top, width, height] = e.visible;
            !e.exiting
                && e.text.as_deref() == Some(text)
                && width > 0.
                && height > 0.
                && (x..=x + w).contains(&(left + width / 2.))
                && (y..=y + h).contains(&(top + height / 2.))
        }),
        "missing visible Pan readout {text}"
    );
}

#[test]
fn crossover_and_diagonals() -> Result<()> {
    isolated("crossover_and_diagonals", &[1.], |rt| {
        for (sx, sy) in [(1., 1.), (-1., 1.), (-1., -1.), (1., -1.)] {
            let (x, y) = down(rt);
            rt.pointer_move(x + sx * 20., y + sy * 19.);
            rt.frame(0.016);
            let first = pan(rt);
            rt.pointer_move(x + sx * 20., y + sy * 20.);
            rt.frame(0.016);
            assert_eq!(pan(rt), first, "horizontal lock lost at ({sx}, {sy}) tie");
            expect_travel(rt, sx * 20.);
            rt.pointer_move(x + sx * 23., y + sy * 42.);
            rt.frame(0.016);
            expect_travel(rt, sx * 23.);
            rt.cancel_pointer();

            // A tie on the first intentional sample chooses vertical, as
            // does a vertical lead. Neither may switch when x overtakes y.
            for dx in [20., 19.] {
                let (x, y) = down(rt);
                rt.pointer_move(x + sx * dx, y + sy * 20.);
                rt.frame(0.016);
                expect_travel(rt, -sy * 20.);
                rt.pointer_move(x + sx * 44., y + sy * 22.);
                rt.frame(0.016);
                expect_travel(rt, -sy * 22.);
                rt.cancel_pointer();
            }
        }
    })
}

#[test]
fn slow_intent_and_rapid_drag() -> Result<()> {
    isolated("slow_intent_and_rapid_drag", &[1.], |rt| {
        let (x, y) = down(rt);
        // One point of lateral jitter must not select the horizontal axis.
        rt.pointer_move(x + 1., y);
        rt.frame(0.25);
        rt.pointer_move(x, y - 2.25);
        rt.frame(0.25);
        expect_travel(rt, 2.25);
        for i in 1..=15 {
            let up = 2.25 + i as f32 * 0.25;
            rt.pointer_move(x + 8., y - up);
            rt.frame(0.25);
            expect_travel(rt, up);
        }
        rt.cancel_pointer();

        // A burst with no rebuild between samples, including release.
        let (x, y) = down(rt);
        rt.pointer_move(x, y - 72.);
        rt.pointer_move(x, y + 54.);
        rt.pointer_move(x, y - 6.);
        rt.pointer_up(x, y - 6.);
        rt.frame(0.016);
        expect_travel(rt, 6.);
        assert!(!rt.state.song.ctl.undo_stack().in_gesture());
    })
}

#[test]
fn limits_and_return() -> Result<()> {
    isolated("limits_and_return", &[1.], |rt| {
        let (x, y) = down(rt);
        for dx in [90., -90., 45., 0.] {
            rt.pointer_move(x + dx, y);
            rt.frame(0.016);
            expect_travel(rt, dx);
        }
        rt.pointer_up(x, y);
        rt.frame(0.016);
        assert_eq!(pan(rt), 0., "round trip must land on Center");
        assert!(!rt.state.song.ctl.undo_stack().in_gesture());

        let (x, y) = down(rt);
        for (dx, edge) in [(240., 1.), (300., 1.), (-240., -1.), (-300., -1.)] {
            rt.pointer_move(x + dx, y);
            rt.frame(0.016);
            assert_eq!(pan(rt), edge);
        }
        rt.pointer_up(x - 300., y);
        rt.frame(0.016);
        assert_eq!(pan(rt), -1.);
    })
}

fn history_key(rt: &mut Mounted, extra: Mods) {
    let event = KeyEvent {
        key: Key::Command('z'),
        mods: Mods::CMD | extra,
    };
    rt.key(event.clone());
    rt.key_up(event);
    rt.frame(0.016);
}

#[test]
fn shift_changes_only_the_next_delta_and_coalesces() -> Result<()> {
    isolated(
        "shift_changes_only_the_next_delta_and_coalesces",
        &[1.],
        |rt| {
            let start = rt.state.song.doc().clone();
            let depth = rt.state.song.ctl.undo_stack().undo_len();
            let (x, y) = down(rt);
            rt.pointer_move(x, y - 18.);
            rt.frame(0.016);
            expect_travel(rt, 18.);
            for (mods, up, travel) in [(Mods::SHIFT, 36., 19.8), (Mods::NONE, 54., 37.8)] {
                let before = rt.state.song.doc().clone();
                rt.physical_input(PhysicalInput::Modifiers(mods));
                rt.frame(0.016);
                // Also deliver a drag sample at exactly the previous position.
                rt.pointer_move(x, y - (up - 18.));
                rt.frame(0.016);
                assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
                rt.pointer_move(x, y - up);
                rt.frame(0.016);
                expect_travel(rt, travel);
                assert!(rt.state.song.ctl.undo_stack().in_gesture());
                assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
            }
            rt.physical_input(PhysicalInput::Modifiers(Mods::SHIFT));
            rt.pointer_up(x, y - 54.);
            rt.physical_input(PhysicalInput::Modifiers(Mods::NONE));
            rt.frame(0.016);
            expect_travel(rt, 37.8);
            let history = rt.state.song.ctl.undo_stack();
            assert!(!history.in_gesture());
            assert_eq!(history.undo_len(), depth + 1);
            assert_eq!(history.undo_label(), Some("Adjust Pan"));
            history_key(rt, Mods::NONE);
            assert!(Arc::ptr_eq(&start, rt.state.song.doc()));
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
            history_key(rt, Mods::SHIFT);
            expect_travel(rt, 37.8);
        },
    )
}

#[test]
fn cancel_and_focus_loss_restore_snapshot() -> Result<()> {
    isolated("cancel_and_focus_loss_restore_snapshot", &[1.], |rt| {
        let (x, y) = down(rt);
        rt.pointer_move(x - 18., y);
        rt.pointer_up(x - 18., y);
        rt.frame(0.016);
        let start = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        for blur in [false, true] {
            let (x, y) = down(rt);
            rt.pointer_move(x, y - 45.);
            rt.frame(0.016);
            expect_travel(rt, 27.);
            if blur {
                rt.window_focus(false);
            } else {
                rt.cancel_pointer();
            }
            rt.frame(0.016);
            assert!(Arc::ptr_eq(&start, rt.state.song.doc()));
            assert!(!rt.state.song.ctl.undo_stack().in_gesture());
            if blur {
                rt.window_focus(true);
            }
            rt.pointer_up(x, y - 45.);
            rt.frame(0.016);
            assert!(Arc::ptr_eq(&start, rt.state.song.doc()));
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        }
        history_key(rt, Mods::NONE);
        expect_travel(rt, 0.);
    })
}

#[test]
fn exact_pan_entry_rejects_bad_units_and_owns_keys() -> Result<()> {
    isolated(
        "exact_pan_entry_rejects_bad_units_and_owns_keys",
        &[1.],
        |rt| {
            let key = |rt: &mut Mounted, key: Key| {
                let ev = KeyEvent::from(key);
                rt.key(ev.clone());
                rt.key_up(ev);
                rt.frame(0.016);
                rt.settle_all();
            };
            let start = rt.state.song.doc().clone();
            let depth = rt.state.song.ctl.undo_stack().undo_len();
            rt.click("fx-readout-pan");
            rt.frame(0.016);
            rt.settle_all();
            assert_eq!(rt.presented_focus_key(), Some("fx-entry-pan"));
            key(rt, Key::Text("25 Hz".into()));
            key(rt, Key::Enter);
            assert!(Arc::ptr_eq(&start, rt.state.song.doc()));
            assert_eq!(rt.presented_focus_key(), Some("fx-entry-pan"));
            assert!(rt.state.notice.contains("Pan: enter"));
            key(rt, Key::Text("25% L".into()));
            assert_eq!(rt.state.fx.entry.as_ref().unwrap().edit.text, "25% L");
            key(rt, Key::Enter);
            assert_eq!(pan(rt), -0.25);
            readout(rt, "25% L");
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
            assert_eq!(rt.presented_focus_key(), Some(PAN));
            key(rt, Key::Enter);
            assert_eq!(rt.presented_focus_key(), Some("fx-entry-pan"));
            key(rt, Key::Text("a".into()));
            assert_eq!(rt.state.fx.entry.as_ref().unwrap().edit.text, "a");
            key(rt, Key::Escape);
            assert!(rt.state.page == crate::Page::Devices);
            assert!(rt.state.fx.entry.is_none());
            assert_eq!(pan(rt), -0.25);
            history_key(rt, Mods::NONE);
            assert!(Arc::ptr_eq(&start, rt.state.song.doc()));
        },
    )
}

#[test]
fn logical_scale_and_readout() -> Result<()> {
    isolated("logical_scale_and_readout", &[1., 1.25, 1.5, 2.], |rt| {
        // Rune pointer coordinates are already logical points at every DPI.
        readout(rt, "Center");
        let (x, y) = down(rt);
        rt.pointer_move(x - 18., y);
        rt.frame(0.016);
        expect_travel(rt, -18.);
        readout(rt, "20% L");
        rt.pointer_move(x + 36., y);
        rt.pointer_up(x + 36., y);
        rt.frame(0.016);
        expect_travel(rt, 36.);
        readout(rt, "40% R");
    })
}

const GAIN: &str = "fx-param-gain_db";

fn focus_pan(rt: &mut Mounted) {
    rt.focus_by_role("slider", "Pan");
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some(PAN));
}

fn wheel_gesture(rt: &mut Mounted, key: &str, samples: &[WheelEvent]) {
    let (x, y) = rt.find(key).unwrap();
    rt.pointer_move(x, y);
    let hit = rt
        .element_at_with(x, y, Pick::new().interactive(true))
        .unwrap();
    assert_eq!(hit.key(), Some(key));
    for &sample in samples {
        rt.wheel_event(sample.at(x, y));
        rt.frame(0.016);
    }
    // Close the burst explicitly; the normal Studio poll is off in this fixture.
    rt.wheel_event(WheelEvent::new(0., 0.).at(x, y).phase(GesturePhase::Ended));
    rt.frame(0.016);
    assert!(!rt.state.song.ctl.undo_stack().in_gesture());
}

#[track_caller]
fn ignored_wheel(rt: &mut Mounted, key: &str, event: WheelEvent) {
    let before = rt.state.song.doc().clone();
    let revision = rt.state.song.ctl.document_revision();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    wheel_gesture(rt, key, &[event]);
    assert!(
        Arc::ptr_eq(&before, rt.state.song.doc()),
        "{key} changed on {event:?}"
    );
    assert_eq!(rt.state.song.ctl.document_revision(), revision);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
}

#[test]
fn wheel_requires_focus_on_the_hovered_knob() -> Result<()> {
    isolated("wheel_requires_focus_on_the_hovered_knob", &[1.], |rt| {
        rt.update(|_, tx| tx.blur());
        rt.frame(0.016);
        assert_ne!(rt.presented_focus_key(), Some(PAN));
        let up = WheelEvent::new(0., -40.);
        ignored_wheel(rt, PAN, up);
        focus_pan(rt);
        ignored_wheel(rt, GAIN, up);
        assert_eq!(rt.presented_focus_key(), Some(PAN));

        rt.focus_by_role("slider", "Gain");
        rt.frame(0.016);
        assert_eq!(rt.presented_focus_key(), Some(GAIN));
        ignored_wheel(rt, PAN, up);
        wheel_gesture(rt, GAIN, &[up]);
        let gain = rt.state.song.doc().tracks()[0].devices()[0]
            .params()
            .get("gain_db")
            .unwrap();
        // One percent of the -60..+24 dB sweep.
        assert!((gain - 0.84).abs() < 0.00001, "{gain} dB");
        assert_eq!(pan(rt), 0.);
    })
}

#[test]
fn wheel_ignores_momentum_and_horizontal_swipes() -> Result<()> {
    isolated(
        "wheel_ignores_momentum_and_horizontal_swipes",
        &[1.],
        |rt| {
            focus_pan(rt);
            let mut momentum = WheelEvent::new(0., -80.).precise(true);
            momentum.momentum = true;
            ignored_wheel(rt, PAN, momentum);
            ignored_wheel(
                rt,
                PAN,
                WheelEvent::new(-80., 0.).ticks(Some(0.)).notch(true),
            );
            // A mostly horizontal trackpad swipe can still carry a little dy.
            ignored_wheel(rt, PAN, WheelEvent::new(-80., 3.).precise(true));
        },
    )
}

#[test]
fn wheel_ignores_reserved_modifiers() -> Result<()> {
    isolated("wheel_ignores_reserved_modifiers", &[1.], |rt| {
        focus_pan(rt);
        for mods in [
            Mods::CMD,
            Mods::ALT,
            Mods::CTRL,
            Mods::LOGO,
            Mods::CTRL | Mods::SHIFT,
        ] {
            ignored_wheel(rt, PAN, WheelEvent::new(0., -40.).mods(mods));
        }
    })
}

#[test]
fn wheel_uses_raw_ticks_and_shift_fine_steps() -> Result<()> {
    isolated("wheel_uses_raw_ticks_and_shift_fine_steps", &[1.], |rt| {
        focus_pan(rt);
        // Host line scaling can turn a single detent into 120 points.
        let up = WheelEvent::new(0., -120.).ticks(Some(-1.)).notch(true);
        wheel_gesture(rt, PAN, &[up]);
        assert!((pan(rt) - 0.02).abs() < 0.00001);
        // Rune may route Shift+vertical onto x while retaining the original dy.
        let fine_down = WheelEvent::new(120., 0.)
            .mods(Mods::SHIFT)
            .unrouted_dy(Some(120.))
            .ticks(Some(1.))
            .notch(true);
        wheel_gesture(rt, PAN, &[fine_down]);
        assert!((pan(rt) - 0.018).abs() < 0.00001);
    })
}

#[test]
fn wheel_burst_accumulates_across_frames_in_one_undo() -> Result<()> {
    isolated(
        "wheel_burst_accumulates_across_frames_in_one_undo",
        &[1.],
        |rt| {
            focus_pan(rt);
            let start = rt.state.song.doc().clone();
            let depth = rt.state.song.ctl.undo_stack().undo_len();
            let up = WheelEvent::new(0., -40.).ticks(Some(-1.)).notch(true);
            let mut tail = WheelEvent::new(0., -80.).precise(true);
            tail.momentum = true;
            wheel_gesture(rt, PAN, &[up, up, up, tail]);
            assert!((pan(rt) - 0.06).abs() < 0.00001, "pan = {}", pan(rt));
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
            history_key(rt, Mods::NONE);
            assert!(Arc::ptr_eq(&start, rt.state.song.doc()));
            history_key(rt, Mods::SHIFT);
            assert!((pan(rt) - 0.06).abs() < 0.00001);
        },
    )
}

fn arrow(rt: &mut Mounted, key: Key, mods: Mods) {
    rt.physical_input(PhysicalInput::Modifiers(mods));
    let event = KeyEvent { key, mods };
    rt.key(event.clone());
    rt.frame(0.016);
    rt.key_up(event);
    rt.physical_input(PhysicalInput::Modifiers(Mods::NONE));
    rt.frame(0.016);
}

#[test]
fn wheel_idle_blur_and_cancel_do_not_leak_pending_edits() -> Result<()> {
    isolated(
        "wheel_idle_blur_and_cancel_do_not_leak_pending_edits",
        &[1.],
        |rt| {
            // Only poll the FX idle deadline. The full host poll can probe devices.
            rt.poll = Some(|s, _, tx| super::exact::poll(s, tx));
            let before = rt.state.song.doc().clone();
            let depth = rt.state.song.ctl.undo_stack().undo_len();
            let start = |rt: &mut Mounted| {
                focus_pan(rt);
                let (x, y) = rt.find(PAN).unwrap();
                rt.pointer_move(x, y);
                rt.wheel_began();
                (x, y)
            };
            let tick = WheelEvent::new(0., -10.).ticks(Some(-0.25)).precise(true);
            for cancel in [true, false] {
                let (x, y) = start(rt);
                rt.wheel_event(tick.at(x, y));
                rt.frame(0.016);
                assert!(
                    rt.state.fx.wheel.is_some(),
                    "cancel={cancel}, pan={}",
                    pan(rt)
                );
                assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
                if cancel {
                    let mut end = WheelEvent::new(0., 0.).at(x, y).phase(GesturePhase::Ended);
                    end.cancelled = true;
                    rt.wheel_event(end);
                } else {
                    rt.window_focus(false);
                }
                rt.frame(0.016);
                assert!(rt.state.fx.wheel.is_none(), "pending after cancel={cancel}");
                assert!(
                    Arc::ptr_eq(&before, rt.state.song.doc()),
                    "changed before idle, cancel={cancel}"
                );
                rt.frame(0.4);
                assert!(rt.state.fx.wheel.is_none());
                assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
                rt.window_focus(true);
                rt.wheel_ended();
                rt.frame(0.016);
            }
            let (x, y) = start(rt);
            for _ in 0..4 {
                rt.wheel_event(tick.at(x, y));
                rt.frame(0.016);
            }
            assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
            rt.frame(0.4);
            rt.frame(0.016);
            assert!((pan(rt) - 0.02).abs() < 0.00001);
            rt.wheel_ended();
            rt.frame(0.016);
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        },
    )
}

#[test]
fn typed_pan_noop_and_retarget_keep_the_original_insert() -> Result<()> {
    isolated(
        "typed_pan_noop_and_retarget_keep_the_original_insert",
        &[1.],
        |rt| {
            let before = rt.state.song.doc().clone();
            let depth = rt.state.song.ctl.undo_stack().undo_len();
            for (typed, retarget) in [("Center", false), ("77% R", true)] {
                rt.click("fx-readout-pan");
                rt.frame(0.016);
                rt.settle_all();
                assert_eq!(rt.presented_focus_key(), Some("fx-entry-pan"));
                rt.paste(typed);
                rt.frame(0.016);
                assert_eq!(rt.state.fx.entry.as_ref().unwrap().edit.text, typed);
                if retarget {
                    rt.click("fx-master");
                    rt.frame(0.016);
                    rt.settle_all();
                    assert!(rt.state.fx.master);
                }
                arrow(rt, Key::Enter, Mods::NONE);
                assert!(rt.state.fx.entry.is_none());
                assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
                assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
            }
        },
    )
}

#[test]
fn keyboard_pan_steps_and_shift_fine() -> Result<()> {
    isolated("keyboard_pan_steps_and_shift_fine", &[1.], |rt| {
        focus_pan(rt);
        arrow(rt, Key::Right, Mods::NONE);
        assert!((pan(rt) - 0.02).abs() < 0.00001);
        arrow(rt, Key::Left, Mods::SHIFT);
        assert!((pan(rt) - 0.018).abs() < 0.00001);
        arrow(rt, Key::Left, Mods::NONE);
        assert!((pan(rt) + 0.002).abs() < 0.00001);
    })
}

#[test]
fn double_click_resets_pan_in_one_undo() -> Result<()> {
    isolated("double_click_resets_pan_in_one_undo", &[1.], |rt| {
        focus_pan(rt);
        arrow(rt, Key::Right, Mods::NONE);
        assert!(pan(rt) > 0.);
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        let (x, y) = rt.find(PAN).unwrap();
        rt.pointer_move(x, y);
        for _ in 0..2 {
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.016);
        }
        assert_eq!(pan(rt), 0.);
        assert!(!rt.state.song.ctl.undo_stack().in_gesture());
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        history_key(rt, Mods::NONE);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    })
}
