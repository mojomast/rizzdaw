//! Mounted Forge editing journeys. Only the typing worker and the stopped
//! null engine advance; Studio's discovery and independent audition stay off.
use super::{keybed, monitor_draft};
use crate::{Controller, Score, Studio, typing};
use anyhow::{Result, ensure};
use rizz_engine::forge_studio::LiveBases;
use rizz_vm::forge::{
    Draft, Target,
    keybed::{KeybedHoldToken, KeybedOwner, KeybedPhysicalKey},
};
use rizzdaw_rune::controller::monitor::Input;
use rune::{AppSpec, Env, Key, KeyEvent, Runtime};
use std::{
    env, fs,
    path::Path,
    process::Command,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

type Mounted = Runtime<Studio>;
type Gate = (KeybedHoldToken, i32);

// Studio::new reads browser preferences before returning. Redirect the test
// process before constructing Studio, with no global changes to sibling tests.
fn isolated(name: &str, run: fn(&mut Mounted) -> Result<()>) -> Result<()> {
    const CHILD: &str = "RIZZ_TEST_EDIT_KEYS_ROOT";
    let case = format!("forge::edit_keys_journey::{name}");
    let parent = rizz_persist::paths::canonical_path(Path::new(env!("CARGO_MANIFEST_DIR")))?;
    if let Some(root) = env::var_os(CHILD) {
        let root = Path::new(&root);
        let home = root.join("home");
        ensure!(root.parent() == Some(parent.as_path()) && env::current_dir()? == root);
        ensure!(env::temp_dir() == home && env::var("RIZZ_AUDIO")? == "0");
        ensure!(crate::link::AppPaths::local().local == home.join("RizzDAW-Rune"));
        ensure!(fs::read_dir(&home)?.next().is_none());
        let mut rt = mounted(root)?;
        let doc = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        let revision = rt.state.song.ctl.document_revision();
        run(&mut rt)?;
        assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.document_revision(), revision);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        assert!(!super::editing(&rt.state) && !super::pending(&rt.state));
        drop(rt);
        fs::write(root.join("completed"), case)?;
        return Ok(());
    }

    let scratch = rizzdaw_cli::Staging::new(&parent)?;
    let root = scratch.path();
    let home = root.join("home");
    fs::create_dir(&home)?;
    let mut command = Command::new(env::current_exe()?);
    for (key, _) in env::vars_os() {
        let k = key.to_string_lossy().to_ascii_uppercase();
        if k.starts_with("RIZZ_") || k.starts_with("RUNE_") {
            command.env_remove(key);
        }
    }
    for var in [
        "HOME",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "XDG_DATA_HOME",
        "XDG_CONFIG_HOME",
        "XDG_CACHE_HOME",
        "TMPDIR",
        "TEMP",
        "TMP",
    ] {
        command.env(var, &home);
    }
    let mut child = command
        .current_dir(root)
        .args(["--exact", &case, "--test-threads=1", "--nocapture"])
        .env(CHILD, root)
        .env("RIZZ_AUDIO", "0")
        .env("RIZZ_TEST_HEADLESS", "1")
        .env("RUNE_CPU_FIRST", "only")
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(status) = child.try_wait()? {
            ensure!(status.success(), "{case}: {status}");
            break;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("timeout in {case}");
        }
        thread::sleep(Duration::from_millis(10));
    }
    // A stale --exact selector can succeed with zero cases.
    assert_eq!(fs::read_to_string(root.join("completed"))?, case);
    Ok(())
}

fn mounted(root: &Path) -> Result<Mounted> {
    let path = Controller::create(&root.join("Keys.rizz"))?;
    let mut score = Score::load(&path, true)?;
    let track = score.ctl.add_forge_track("Copper Kite")?;
    score.reindex();
    let mut s = Studio::new(score);
    s.null_explicit = true;
    ensure!(s.null && s.song.ctl.telemetry().null_audio && !crate::preview_allowed(&s));
    let index = s
        .song
        .doc()
        .tracks()
        .iter()
        .position(|t| t.id() == track)
        .unwrap();
    s.select_track(index);
    super::reveal(&mut s);
    let size = (2560., 1440.);
    let spec = AppSpec::without_init("Studio", size, crate::view);
    let mut rt = crate::studio_input(spec, s).headless_runtime(size, Env::new(true, 1.));
    rt.poll = None;
    rt.window_focus(true);
    rt.frame(0.);
    rt.settle_all();
    click(&mut rt, "forge-edit");
    let slot = rt
        .state
        .song
        .doc()
        .track(track)
        .unwrap()
        .native_instrument()
        .unwrap();
    assert_eq!(
        (draft(&rt).target().track, draft(&rt).target().slot),
        (track, slot.id)
    );
    assert!(!draft(&rt).dirty());
    Ok(rt)
}

fn draft(rt: &Mounted) -> &Draft {
    monitor_draft(&rt.state).expect("current Forge draft")
}

fn click(rt: &mut Mounted, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    rt.settle_all();
}

fn toggle(rt: &mut Mounted, open: bool) {
    click(rt, "forge-keybed-toggle");
    assert_eq!(keybed::eligible(&rt.state), open);
    assert_eq!(rt.find("forge-keybed-key-60").is_some(), open);
}

fn gate(s: &Studio) -> Option<Gate> {
    let mut inputs = Vec::new();
    keybed::replay(s, &mut inputs);
    assert!(!typing::held_pitch(s, 60), "leaked into Notes typing");
    let keys = s.forge.editor.as_ref()?.keybed.model();
    // Replay alone hides ineligible owners, including during Compare.
    assert_eq!(keys.held_count(), inputs.len());
    if inputs.is_empty() {
        assert!(!keys.pedal());
        return None;
    }
    let [
        Input::NoteOn {
            pitch: 60, note_id, ..
        },
    ] = inputs.as_slice()
    else {
        panic!("expected exactly one C4 gate");
    };
    assert!((0x10000..0x20000).contains(note_id));
    let note = keys
        .held_for_owner(KeybedOwner::Physical(KeybedPhysicalKey::A))
        .unwrap();
    assert_eq!(note.key, 60);
    if !keys.pedal() {
        assert_eq!(keys.active_held_count(), 1);
    }
    Some((note.token, *note_id))
}

fn press_a(rt: &mut Mounted) -> Gate {
    rt.key(KeyEvent::from(Key::Text("a".into())));
    rt.frame(0.016);
    let held = gate(&rt.state).expect("A must open C4 through Studio input");
    assert_eq!(
        rt.state
            .forge
            .editor
            .as_ref()
            .unwrap()
            .keybed
            .model()
            .active_held_count(),
        1
    );
    held
}

fn release_a(rt: &mut Mounted) {
    rt.key_up(KeyEvent::from(Key::Text("a".into())));
    rt.frame(0.016);
}

// Discard the previous peak window and require two distinct new windows.
// Check owners before polling: a poll could otherwise mask missed cleanup.
fn signal(rt: &mut Mounted, target: Target, expected: Option<Gate>) -> Result<()> {
    let mut serial = None;
    let mut matching = 0;
    let end = Instant::now() + Duration::from_secs(8);
    loop {
        assert_eq!(gate(&rt.state), expected);
        rt.update(|s, tx| {
            typing::poll(s, tx);
        });
        let s = &mut rt.state;
        assert_eq!(gate(s), expected);
        assert_eq!(s.song.doc().tracks()[s.track].id(), target.track);
        if let Some(editor) = &s.forge.editor {
            assert_eq!(editor.draft.target(), target);
            assert!(!editor.audition.output_requested());
        }
        assert!(s.null_explicit && s.null && !s.playing && !s.lost);
        assert!(!s.midiin.monitor && !s.midiin.input.connected());
        let frame = s.song.ctl.telemetry();
        ensure!(
            frame.null_audio
                && !frame.device_lost
                && !frame.status.fault_reset
                && !frame.status.playing
        );
        if frame.meter_serial != *serial.get_or_insert(frame.meter_serial) {
            serial = Some(frame.meter_serial);
            if let (Some(lane), Some(master)) = (frame.tracks.get(&target.track), frame.master) {
                let peaks = [lane.peak_l, lane.peak_r, master.peak_l, master.peak_r];
                ensure!(peaks.iter().all(|p| p.is_finite()));
                let ok = if expected.is_some() {
                    typing::ready(s)
                        && lane.peak_l.max(lane.peak_r) > 0.001
                        && master.peak_l.max(master.peak_r) > 0.001
                } else {
                    (!keybed::eligible(s) || typing::ready(s)) && peaks.iter().all(|p| *p < 0.00001)
                };
                matching = if ok { matching + 1 } else { 0 };
                if matching == 2 {
                    return Ok(());
                }
            }
        }
        ensure!(
            Instant::now() < end,
            "null meter timeout for {expected:?}: {:?} {:?} {}",
            frame.tracks.get(&target.track),
            frame.master,
            s.notice
        );
        thread::sleep(Duration::from_millis(4));
    }
}

fn drag(rt: &mut Mounted, key: &str, dy: f32, held: Gate, cancel: bool) -> Result<()> {
    let target = draft(rt).target();
    let before = draft(rt).patch().clone();
    let (x, y) = rt.find(&format!("forge-deep-{key}")).unwrap();
    rt.pointer_down(x, y);
    rt.pointer_move(x, y + dy);
    rt.frame(0.016);
    assert!(rt.state.forge.controls.transaction.is_some());
    assert_ne!(draft(rt).patch()["set"][key], before["set"][key]);
    signal(rt, target, Some(held))?;
    if cancel {
        rt.cancel_pointer();
    } else {
        rt.pointer_up(x, y + dy);
    }
    rt.frame(0.016);
    assert!(!super::control_edit_active(&rt.state));
    assert_eq!(draft(rt).patch() == &before, cancel);
    assert_eq!(gate(&rt.state), Some(held));
    Ok(())
}

#[test]
fn mounted_rotary_crossover() -> Result<()> {
    isolated("mounted_rotary_crossover", |rt| {
        click(rt, "instrument-shape");
        let key = "env1.attack_curve";
        let pos = |rt: &Mounted| {
            super::controls::ScalarCapture::begin(draft(rt), key)
                .unwrap()
                .baseline_normalized()
        };
        let base = pos(rt);
        assert!((base - 0.5).abs() < 1e-6);
        let (x, y) = rt.find(&format!("forge-deep-{key}")).unwrap();
        rt.pointer_down(x, y);
        rt.frame(0.016);
        assert_eq!(pos(rt), base);
        rt.pointer_move(x + 20., y + 19.);
        rt.frame(0.016);
        let before = pos(rt);
        rt.pointer_move(x + 20., y + 20.);
        rt.frame(0.016);
        let after = pos(rt);
        rt.cancel_pointer();
        rt.frame(0.016);
        assert_eq!(pos(rt), base);
        assert!(
            (before - after).abs() < 1e-6,
            "Forge {base} → {before} → {after}"
        );
        assert!((before - base - 20. / 180.).abs() < 1e-6);
        click(rt, "forge-cancel");
        Ok(())
    })
}

#[test]
fn shape_filter_adsr_design_and_matrix_keep_one_gate() -> Result<()> {
    isolated("shape_filter_adsr_design_and_matrix_keep_one_gate", |rt| {
        click(rt, "instrument-shape");
        assert!(rt.find("forge-shape-env1-trace").is_some());
        assert!(!keybed::eligible(&rt.state) && rt.find("forge-keybed-key-60").is_none());
        toggle(rt, true);
        let target = draft(rt).target();
        let held = press_a(rt);
        signal(rt, target, Some(held))?;
        rt.set_viewport((1024., 576.), 1.);
        rt.frame(0.016);
        rt.settle_all();
        let elements = rt.elements();
        for key in [
            "forge-adsr1-preview",
            "forge-adsr1-reset",
            "forge-adsr-lanes",
            "forge-adsr-curve-lanes",
            "forge-adsr-handle-release-time",
            "forge-keybed-key-60",
        ] {
            let item = elements
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("missing {key}"));
            assert!(
                item.visible[2] >= item.rect[2] - 0.5 && item.visible[3] >= item.rect[3] - 0.5,
                "{key}: {:?} visible {:?}",
                item.rect,
                item.visible
            );
        }
        assert!(
            rt.overflow_warnings().is_empty(),
            "{:?}",
            rt.overflow_warnings()
        );
        assert_eq!(gate(&rt.state), Some(held));
        let original = draft(rt).patch().clone();
        let (x, y) = rt.find("forge-adsr-handle-release-time").unwrap();
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_move(x - 32., y);
        rt.frame(0.016);
        assert_eq!(gate(&rt.state), Some(held), "release handle stole C4");
        assert_ne!(draft(rt).patch(), &original);
        rt.cancel_pointer();
        rt.frame(0.016);
        assert_eq!(draft(rt).patch(), &original);
        assert_eq!(gate(&rt.state), Some(held), "cancel retired the gate");
        rt.set_viewport((2560., 1440.), 1.);
        rt.frame(0.016);
        rt.settle_all();
        click(rt, "forge-section-filter1");
        assert_eq!(gate(&rt.state), Some(held), "Filter A took the gate");
        drag(rt, "filter1.cutoff", 18., held, false)?;
        let d = draft(rt);
        assert!((d.value("filter1.cutoff").unwrap().as_f64().unwrap() - 0.71).abs() < 1e-6);
        let cutoff = LiveBases::between(d.original(), d.preview().patch()).unwrap();
        assert_ne!(cutoff, LiveBases::default());

        click(rt, "forge-section-envelopes");
        let attack = draft(rt).plain("env1.attack").unwrap();
        drag(rt, "env1.attack", -9., held, true)?;
        drag(rt, "env1.attack", -18., held, false)?;
        assert!(draft(rt).plain("env1.attack").unwrap() > attack);
        click(rt, "instrument-design");
        assert_eq!(gate(&rt.state), Some(held), "Design took the gate");
        assert!(rt.find("forge-section-osc1").is_some());
        click(rt, "forge-tab-Matrix");
        assert_eq!(gate(&rt.state), Some(held), "Matrix tab took the gate");
        assert!(rt.find("forge-matrix-page").is_some());
        assert_eq!(draft(rt).routes().len(), 1);
        click(rt, "forge-matrix-add");
        assert_eq!(gate(&rt.state), Some(held), "Adding a route took the gate");
        assert_eq!(draft(rt).routes().len(), 2);
        signal(rt, target, Some(held))?;

        // The cutoff stays live. Neither the envelope nor a new route is
        // part of the monitor's seven plain-value overrides.
        let d = draft(rt);
        assert_eq!(
            LiveBases::between(d.original(), d.preview().patch()),
            Some(cutoff)
        );
        let elements = rt.elements();
        assert!(
            !elements.iter().any(|e| !e.exiting
                && e.text
                    .as_deref()
                    .is_some_and(|text| text.starts_with("Draft · Apply to hear"))),
            "Apply is not required to monitor the draft cutoff"
        );
        let find = |key: &str| {
            elements
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                .unwrap()
        };
        let live = find("forge-keybed-live");
        assert!(live.text.as_deref().unwrap().contains("no speaker output"));
        let help = live.help.as_deref().unwrap().to_lowercase();
        for term in [
            "cutoff",
            "wavetable",
            "level",
            "glide",
            "audition",
            "full draft",
        ] {
            assert!(help.contains(term), "missing {term}: {help}");
        }
        assert!(
            find("forge-play-notes")
                .text
                .as_deref()
                .unwrap()
                .contains("C4")
        );
        release_a(rt);
        signal(rt, target, None)?;
        assert!(
            typing::ready(&rt.state),
            "key-up should leave a usable monitor"
        );
        assert!(rt.elements().iter().any(|e| {
            !e.exiting
                && e.key.as_deref() == Some("forge-play-notes")
                && e.text
                    .as_deref()
                    .is_some_and(|t| t.contains("Audition") && t.contains("full draft"))
        }));
        click(rt, "forge-cancel");
        Ok(())
    })
}

#[test]
fn design_hide_compare_restore_and_cancel_release_notes() -> Result<()> {
    isolated(
        "design_hide_compare_restore_and_cancel_release_notes",
        |rt| {
            click(rt, "instrument-shape");
            click(rt, "instrument-design");
            assert!(rt.find("forge-section-osc1").is_some());
            toggle(rt, true);
            let target = draft(rt).target();
            click(rt, "forge-keybed-pedal");
            let first = press_a(rt);
            release_a(rt);
            assert_eq!(
                rt.state
                    .forge
                    .editor
                    .as_ref()
                    .unwrap()
                    .keybed
                    .model()
                    .sustained_count(),
                1
            );
            signal(rt, target, Some(first))?;
            toggle(rt, false);
            assert!(!typing::ready(&rt.state) && !typing::warming(&rt.state));
            signal(rt, target, None)?;
            assert!(!draft(rt).dirty());
            toggle(rt, true);
            signal(rt, target, None)?;
            click(rt, "forge-tab-Matrix");
            click(rt, "forge-matrix-add");
            let edits = draft(rt).request().expect("new route dirties the draft");
            let second = press_a(rt);
            assert_ne!(first, second);
            signal(rt, target, Some(second))?;
            click(rt, "forge-compare");
            assert!(rt.find("forge-compare-restore").is_some());
            assert!(!keybed::eligible(&rt.state));
            signal(rt, target, None)?;
            click(rt, "forge-compare-restore");
            assert!(keybed::eligible(&rt.state));
            assert_eq!(draft(rt).request().as_ref(), Some(&edits));
            signal(rt, target, None)?;
            release_a(rt);
            let third = press_a(rt);
            assert_ne!(second, third);
            signal(rt, target, Some(third))?;
            click(rt, "forge-cancel");
            assert!(rt.find("forge-edit").is_some() && !super::editing(&rt.state));
            signal(rt, target, None)?;
            release_a(rt);
            assert!(!typing::ready(&rt.state) && !typing::warming(&rt.state));
            Ok(())
        },
    )
}
