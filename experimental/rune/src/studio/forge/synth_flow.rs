//! One musician, one track. Keep A physically down across the change of
//! editor, distinguishing a held key from a gate the monitor still owns.
use super::{keybed, monitor_draft};
use crate::{Controller, Page, Score, Studio, session, typing};
use anyhow::{Context, Result, bail, ensure};
use rizz_core::{BuiltinKind, DeviceKind, TrackId};
use rizzdaw_rune::controller::{forge::live_midi, monitor::Input};
use rune::{AppSpec, Env, Key, KeyEvent, Runtime};
use std::{
    env, fs,
    path::Path,
    process::{Command, Stdio},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

const CASE: &str = "forge::synth_flow::mounted_lead_from_sounds_through_shape_matrix_and_take";
const CHILD: &str = "RIZZ_TEST_SYNTH_FLOW_ROOT";

#[test]
fn mounted_lead_from_sounds_through_shape_matrix_and_take() -> Result<()> {
    if let Some(root) = env::var_os(CHILD) {
        let root = Path::new(&root);
        let profile = root.join("profile");
        ensure!(env::current_dir()? == root && env::temp_dir() == profile);
        ensure!(crate::link::AppPaths::local().local == profile.join("RizzDAW-Rune"));
        ensure!(fs::read_dir(&profile)?.next().is_none() && env::var("RIZZ_AUDIO")? == "0");
        journey(root)?;
        fs::write(root.join("completed"), CASE)?;
        return Ok(());
    }

    // Studio constructs the browser before the first frame. Redirect the
    // child before loading any song; never modify the test runner's profile.
    let scratch = rizzdaw_cli::Staging::new(&env::temp_dir())?;
    let root = rizz_persist::paths::canonical_path(scratch.path())?;
    let profile = root.join("profile");
    fs::create_dir(&profile)?;
    let mut command = Command::new(env::current_exe()?);
    for (key, _) in env::vars_os() {
        let name = key.to_string_lossy().to_ascii_uppercase();
        if name.starts_with("RIZZ_") || name.starts_with("RUNE_") {
            command.env_remove(key);
        }
    }
    let mut child = command
        .current_dir(&root)
        .args(["--exact", CASE, "--test-threads=1", "--nocapture"])
        .stdout(Stdio::null())
        .env(CHILD, &root)
        .env("RIZZ_AUDIO", "0")
        .env("RIZZ_TEST_HEADLESS", "1")
        .env("RUNE_CPU_FIRST", "only")
        .envs(
            [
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
            ]
            .map(|key| (key, &profile)),
        )
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(status) = child.try_wait()? {
            ensure!(status.success(), "{CASE}: {status}");
            break;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("{CASE} exceeded 60 seconds");
        }
        thread::sleep(Duration::from_millis(10));
    }
    // A stale exact selector also exits successfully with zero tests.
    assert_eq!(fs::read_to_string(root.join("completed"))?, CASE);
    Ok(())
}

#[derive(Default)]
struct Gestures {
    clicks: usize,
    drags: usize,
    keys: usize,
}

impl Gestures {
    fn click(&mut self, rt: &mut Runtime<Studio>, id: &str) {
        assert!(rt.find(id).is_some(), "missing {id}: {}", rt.state.notice);
        self.clicks += 1;
        eprintln!("click {}: {id}", self.clicks);
        rt.click(id);
        rt.frame(0.016);
        rt.settle_all();
    }

    fn turn(&mut self, rt: &mut Runtime<Studio>, id: &str, dy: f32) {
        let (x, y) = rt.find(id).unwrap_or_else(|| panic!("missing {id}"));
        self.drags += 1;
        eprintln!("drag {}: {id} dy={dy}", self.drags);
        rt.pointer_down(x, y);
        rt.pointer_move(x, y + dy);
        rt.frame(0.016);
        assert!(rt.state.forge.controls.transaction.is_some(), "{id}");
        rt.pointer_up(x, y + dy);
        rt.frame(0.016);
        assert!(!super::control_edit_active(&rt.state), "{id}");
    }

    fn down(&mut self, rt: &mut Runtime<Studio>, key: Key) -> KeyEvent {
        self.keys += 1;
        eprintln!("key {}: {key:?} down", self.keys);
        let event = KeyEvent::from(key);
        rt.key(event.clone());
        rt.frame(0.016);
        event
    }
}

fn release(rt: &mut Runtime<Studio>, event: KeyEvent) {
    eprintln!("{:?} up", event.key);
    rt.key_up(event);
    rt.frame(0.016);
}

fn gate(s: &Studio) -> i32 {
    let mut held = Vec::new();
    keybed::replay(s, &mut held);
    let [
        Input::NoteOn {
            pitch: 60, note_id, ..
        },
    ] = held.as_slice()
    else {
        panic!("expected one physical C4: {}", s.notice);
    };
    assert!((0x10000..0x20000).contains(note_id));
    *note_id
}

#[derive(Debug, Copy, Clone)]
enum Monitor {
    Play(i32),
    Released,
    Take,
}

// Only advance the typing worker and read the null engine here; a full
// Studio poll can run unrelated device discovery.
fn meters(rt: &mut Runtime<Studio>, track: TrackId, owner: Monitor) -> Result<()> {
    let mut serial = None;
    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        // Check before polling: poll can itself retire an ineligible owner.
        let s = &rt.state;
        assert_eq!(s.song.doc().tracks()[s.track].id(), track);
        assert!(s.null && !s.lost && !s.playing && !crate::preview_allowed(s));
        assert!(!s.midiin.input.connected() && !s.midiin.monitor);
        match owner {
            Monitor::Play(id) => assert_eq!(gate(s), id, "C4 ownership changed"),
            Monitor::Released => {
                assert!(!typing::warming(s));
                assert_eq!(
                    s.forge.editor.as_ref().unwrap().keybed.model().held_count(),
                    0
                );
            }
            Monitor::Take => {
                assert!(typing::held_pitch(s, 60));
                let take = s.performance_take.progress().context("take interrupted")?;
                assert!(take.recording && take.track == track && take.notes == 1);
            }
        }
        rt.update(|s, tx| {
            typing::poll(s, tx);
        });
        let s = &mut rt.state;
        let frame = s.song.ctl.telemetry();
        let status = frame.status;
        ensure!(
            frame.null_audio && !frame.device_lost && !status.playing && !status.fault_reset,
            "unsafe monitor state: {status:?}, lost={}",
            frame.device_lost
        );
        // Drain pre-edit peaks after the first preview sync.
        if frame.meter_serial != *serial.get_or_insert(frame.meter_serial)
            && let (Some(lane), Some(master)) = (frame.tracks.get(&track), frame.master)
        {
            let peaks = [lane.peak_l, lane.peak_r, master.peak_l, master.peak_r];
            ensure!(
                peaks.iter().all(|p| p.is_finite()),
                "invalid peaks {peaks:?}"
            );
            let matches = if matches!(owner, Monitor::Released) {
                peaks.iter().all(|p| *p < 0.00001)
            } else {
                typing::ready(s)
                    && lane.peak_l.max(lane.peak_r) > 0.001
                    && master.peak_l.max(master.peak_r) > 0.001
            };
            if matches {
                eprintln!(
                    "null monitor owner={owner:?} peaks={peaks:?} xruns={} missed_plans={} clips={}",
                    status.xrun_count, status.missed_plan_count, status.master_clip_count
                );
                return Ok(());
            }
        }
        ensure!(
            Instant::now() < deadline,
            "C4 owner={owner:?} meter timeout: {} {status:?}",
            s.notice
        );
        thread::sleep(Duration::from_millis(4));
    }
}

fn journey(root: &Path) -> Result<()> {
    let path = Controller::create(&root.join("Lead.rizz"))?;
    let mut s = Studio::new(Score::load(&path, true)?);
    s.null_explicit = true;
    s.ui_zoom = 1.;
    ensure!(s.null && s.song.ctl.telemetry().null_audio && !crate::preview_allowed(&s));
    ensure!(s.target.is_some() && s.song.ctl.source() == path);
    let size = (1920., 1080.);
    let mut rt = crate::studio_input(AppSpec::without_init("Studio", size, crate::view), s)
        .headless_runtime(size, Env::new(true, 1.));
    rt.poll = None;
    rt.window_focus(true);
    rt.frame(0.);
    rt.settle_all();
    let mut actions = Gestures::default();
    let blank = rt.state.song.doc().clone();
    assert_eq!(blank.tracks().len(), 1);
    actions.click(&mut rt, "arrange-sounds");
    assert!(crate::timeline_tools::sounds_visible(&rt.state));
    actions.click(&mut rt, "sounds-bank-lead");
    actions.click(&mut rt, "sounds-preset-copper-kite");
    assert!(rt.elements().iter().any(|e| !e.exiting
        && e.key.as_deref() == Some("sounds-add")
        && e.label.as_deref() == Some("Add Copper Kite as a new playable Forge track")));
    assert!(Arc::ptr_eq(&blank, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), 0);
    actions.click(&mut rt, "sounds-add");
    assert_eq!(rt.presented_focus_key(), Some("sounds-perform"));
    let added = rt.state.song.doc().clone();
    assert_eq!(added.tracks().len(), 2);
    let lead = &added.tracks()[rt.state.track];
    let track = lead.id();
    let slot = lead
        .native_instrument()
        .context("missing Forge instrument")?;
    assert!(slot.enabled && live_midi(lead) && lead.clips().is_empty());
    assert_eq!(lead.name(), "Copper Kite");
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), 1);

    // Sounds occupies the bottom slot, including the usual tab strip.
    actions.click(&mut rt, "menu-view");
    actions.click(&mut rt, "devices");
    assert!(
        rt.state
            .bottom_tab_visible(crate::layout::BottomTab::Devices)
    );
    actions.click(&mut rt, "bottom-zoom");
    assert!(rt.state.page == Page::Devices);
    actions.click(&mut rt, "forge-play");
    assert_eq!(rt.presented_focus_key(), Some("forge-play-filter1.cutoff"));
    let draft = monitor_draft(&rt.state).unwrap();
    let target = draft.target();
    assert_eq!((target.track, target.slot), (track, slot.id));
    assert!(!draft.dirty() && keybed::eligible(&rt.state));
    assert_eq!(draft.name(), "Copper Kite");
    assert!((draft.patch()["set"]["filter1.cutoff"].as_f64().unwrap() - 0.81).abs() < 1e-6);
    let held = actions.down(&mut rt, Key::Text("a".into()));
    let note_id = gate(&rt.state);
    let owner = Monitor::Play(note_id);
    meters(&mut rt, track, owner)?;
    actions.turn(&mut rt, "forge-play-filter1.cutoff", 18.);
    let draft = monitor_draft(&rt.state).unwrap();
    let cutoff = draft.patch()["set"]["filter1.cutoff"].as_f64().unwrap();
    assert!((cutoff - 0.71).abs() < 1e-6);
    assert!(draft.dirty() && Arc::ptr_eq(&added, rt.state.song.doc()));
    meters(&mut rt, track, owner)?;
    assert!(rt.state.notice.is_empty(), "{}", rt.state.notice);

    // A held performance opens the shared keyboard in the same draft.
    actions.click(&mut rt, "instrument-shape");
    assert!(keybed::eligible(&rt.state));
    meters(&mut rt, track, owner)?;
    let attack = monitor_draft(&rt.state)
        .unwrap()
        .plain("env1.attack")
        .unwrap();
    actions.turn(&mut rt, "forge-deep-env1.attack", -9.);
    meters(&mut rt, track, owner)?;
    eprintln!("Play → Shape kept the C4 gate. Audition is required to hear the draft envelope.");
    let draft = monitor_draft(&rt.state).unwrap();
    assert!(draft.plain("env1.attack").unwrap() > attack);
    let edited_attack = draft.patch()["set"]["env1.attack"].clone();
    assert_eq!(draft.target(), target);
    assert!(Arc::ptr_eq(&added, rt.state.song.doc()));
    actions.click(&mut rt, "forge-tab-Matrix");
    assert_eq!(gate(&rt.state), note_id);
    release(&mut rt, held);
    meters(&mut rt, track, Monitor::Released)?;
    assert_eq!(monitor_draft(&rt.state).unwrap().routes().len(), 1);
    actions.click(&mut rt, "forge-matrix-add");
    let draft = monitor_draft(&rt.state).unwrap();
    assert_eq!(draft.routes().len(), 2);
    assert_eq!(draft.plain("matrix.2.depth"), Some(0.));
    actions.click(&mut rt, "forge-matrix-2-source");
    let draft = monitor_draft(&rt.state).unwrap();
    assert_eq!(draft.routes()[1]["source"], "lfo2");
    assert_eq!(draft.routes()[1]["dest"], "filter1.cutoff");
    actions.click(&mut rt, "forge-matrix-2-depth");
    let down = actions.down(&mut rt, Key::Down);
    release(&mut rt, down);
    let draft = monitor_draft(&rt.state).unwrap();
    assert!((draft.plain("matrix.2.depth").unwrap() + 0.01).abs() < 1e-6);
    assert_eq!(draft.target(), target);
    let edited = draft.patch().clone();
    assert_eq!(edited["set"]["filter1.cutoff"], cutoff);
    assert_eq!(edited["set"]["env1.attack"], edited_attack);
    assert!(
        !rt.state
            .forge
            .editor
            .as_ref()
            .unwrap()
            .audition
            .output_requested()
    );
    assert!(Arc::ptr_eq(&added, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), 1);

    let preset = root.join("Copper Evening.json");
    actions.click(&mut rt, "forge-save-user-preset");
    rt.resolve_file_dialog(Some(preset.clone())).unwrap();
    rt.frame(0.016);
    let deadline = Instant::now() + Duration::from_secs(30);
    while !rt.state.notice.starts_with("Saved Copper Evening.json") {
        ensure!(
            !rt.state.notice.starts_with("Cannot") && Instant::now() < deadline,
            "Preset save: {}",
            rt.state.notice
        );
        rt.update(|s, tx| {
            super::preset_save::poll(s, tx);
        });
        thread::sleep(Duration::from_millis(4));
    }
    let saved = rizz_engine::forge_live::decode_session_state(&fs::read(&preset)?)?;
    let saved: serde_json::Value = serde_json::from_str(&saved.patch_json)?;
    assert_eq!(saved["route"], edited["route"]);
    assert_eq!(saved["set"], edited["set"]);
    assert!(Arc::ptr_eq(&added, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), 1);
    rt.frame(0.016);
    actions.click(&mut rt, "forge-apply");
    assert!(
        !super::editing(&rt.state) && !super::pending(&rt.state),
        "{}",
        rt.state.notice
    );
    let applied = rt.state.song.doc().clone();
    let lane = applied.track(track).unwrap();
    let instrument = lane.native_instrument().unwrap();
    assert_eq!(instrument.id, slot.id);
    let patch: serde_json::Value = serde_json::from_str(&instrument.patch_json)?;
    assert_eq!(patch["route"], edited["route"]);
    for key in ["filter1.cutoff", "env1.attack", "matrix.2.depth"] {
        assert_eq!(patch["set"][key], edited["set"][key], "{key}");
    }
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), 2);
    actions.click(&mut rt, "fx-add-delay");
    let rack = rt.state.song.doc().clone();
    let lane_fx = rack.track(track).unwrap();
    assert_eq!(lane_fx.native_instrument(), Some(instrument));
    assert_eq!(lane_fx.devices().len(), lane.devices().len() + 1);
    let delay = lane_fx.devices().last().unwrap();
    assert_eq!(delay.kind(), &DeviceKind::Builtin(BuiltinKind::Delay));
    assert!(delay.enabled() && rt.state.fx.device == Some(delay.id()));
    assert_eq!(rack.master().devices(), blank.master().devices());
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), 3);
    assert!(!typing::held_pitch(&rt.state, 60) && !typing::ready(&rt.state));

    eprintln!(
        "Matrix → Save preset (one injected chooser reply) → Apply → Devices delay; Delay belongs to the project only"
    );
    actions.click(&mut rt, "menu-file");
    actions.click(&mut rt, "menu-save");
    ensure!(rt.state.saving.is_some(), "{}", rt.state.notice);
    session::settle_save(&mut rt);
    rt.frame(0.016);
    ensure!(
        !rt.state.song.ctl.undo_stack().is_dirty(),
        "{}",
        rt.state.notice
    );

    actions.click(&mut rt, "menu-view");
    actions.click(&mut rt, "arrange");
    assert!(rt.state.page == Page::Arrange);
    assert_eq!(rt.state.song.doc().tracks()[rt.state.track].id(), track);
    actions.click(&mut rt, "arrange-midi-take");
    let take = rt
        .state
        .performance_take
        .progress()
        .context("Record failed")?;
    assert!(take.recording && take.track == track && take.notes == 0);
    assert_eq!(rt.presented_focus_key(), Some("sounds-perform"));
    let fresh = actions.down(&mut rt, Key::Text("a".into()));
    meters(&mut rt, track, Monitor::Take)?;
    release(&mut rt, fresh);
    assert!(!typing::held_pitch(&rt.state, 60));
    actions.click(&mut rt, "arrange-midi-stop");
    let review = rt
        .state
        .performance_take
        .progress()
        .context("missing review")?;
    assert!(!review.recording && review.track == track && review.notes == 1);
    assert!(Arc::ptr_eq(&rack, rt.state.song.doc()));
    assert!(!rt.state.song.ctl.undo_stack().is_dirty());
    actions.click(&mut rt, "arrange-midi-keep");
    assert!(!rt.state.performance_take.active(), "{}", rt.state.notice);
    let lane = rt.state.song.doc().track(track).unwrap();
    assert_eq!(lane.clips().len(), 1);
    let notes = Controller::editable_midi_grid(lane, &lane.clips()[0])?.notes;
    assert_eq!(notes.len(), 1);
    assert_eq!((notes[0].key, notes[0].velocity), (60, 96));
    assert!(notes[0].duration > 0);
    assert_eq!(lane.native_instrument(), Some(instrument));
    assert_eq!(lane.devices(), lane_fx.devices());
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), 4);
    assert!(!rt.state.midiin.input.connected() && !rt.state.midiin.monitor);
    let end = rt.state.song.ctl.telemetry();
    assert!(end.null_audio && !end.device_lost && !end.status.fault_reset && !end.status.playing);
    drop(rt);

    let saved = Score::load(&path, true)?;
    let restored = saved.doc().track(track).unwrap();
    let reopened = restored
        .native_instrument()
        .context("saved Forge missing")?;
    assert_eq!(reopened.id, instrument.id);
    assert!(reopened.enabled && live_midi(restored));
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&reopened.patch_json)?,
        patch
    );
    assert_eq!(restored.devices(), lane_fx.devices());
    assert!(
        restored.clips().is_empty(),
        "unsaved Keep leaked into the pre-take save"
    );
    eprintln!(
        "Devices → Arrange → Record → Stop → Keep: {} clicks, {} drags, {} key presses; 4 undo steps, 1 kept MIDI note; null driver final status: {:?}",
        actions.clicks, actions.drags, actions.keys, end.status
    );
    Ok(())
}
