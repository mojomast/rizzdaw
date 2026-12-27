//! Journey tests for the playable Forge instrument surface: the milestone
//! musician chain end to end through real UI input on the headless runtime.
//!
//! Fixture arrangement builds a verified editable Forge instrument through
//! the production controller conversion path; every step after that is the
//! musician's own workflow — pedal Play press, knob edits, audition, Cancel,
//! Apply, Undo/Redo, save and reopen.

use super::super::{Score, Studio, poll, view};
use rizzdaw_rune::controller::Controller;
use rizzdaw_rune::controller::forge::{ForgeEdit, ForgeEditPoll};
use rune::{Env, Runtime};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

struct CopyFolder(PathBuf);
impl Drop for CopyFolder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn midi_file(dir: &Path) -> anyhow::Result<PathBuf> {
    let path = dir.join("phrase.mid");
    // Type 1, 480 PPQ, two bars including silence, one C4 quarter note.
    let raw = b"MThd\0\0\0\x06\0\x01\0\x02\x01\xe0MTrk\0\0\0\x05\x9e\0\xff\x2f\0MTrk\0\0\0\x0d\x81\x70\x92\x40\x60\x83\x60\x40\0\0\xff\x2f\0";
    fs::write(&path, raw)?;
    Ok(path)
}

fn finish_forge(ctl: &mut Controller) -> anyhow::Result<()> {
    for _ in 0..4_000 {
        match ctl.poll_forge_edit() {
            ForgeEditPoll::Finished(result) => {
                return result.map(|_| ()).map_err(anyhow::Error::msg);
            }
            ForgeEditPoll::Running => std::thread::sleep(Duration::from_millis(2)),
            ForgeEditPoll::None => anyhow::bail!("Forge job disappeared"),
        }
    }
    anyhow::bail!("Forge job did not finish")
}

/// Build a scratch project whose first tracks carry verified, editable Forge
/// instruments. `presets[i]` lands on track `i` through the production
/// conversion path, so verification, print media and undo history are exactly
/// what a musician's browser install would produce.
fn forge_project(label: &str, presets: &[&str]) -> anyhow::Result<(CopyFolder, PathBuf)> {
    let temp = std::env::temp_dir().join(format!(
        "rune-playable-{label}-{}",
        rizz_core::ProjectId::new()
    ));
    fs::create_dir(&temp)?;
    let cleanup = CopyFolder(temp.clone());
    let seed = Controller::create(&temp.join("Seed.rizz"))?;
    let mut ctl = Controller::open(&seed, true)?;
    let midi = midi_file(&temp)?;
    for _ in 1..presets.len() {
        ctl.add_track("Forge lane")?;
    }
    for (lane, preset) in presets.iter().enumerate() {
        let track_id = ctl.project().tracks()[lane].id();
        ctl.import_midi(track_id, &midi)?;
        ctl.start_forge_edit(
            track_id,
            ForgeEdit::ApplyPreset {
                preset: (*preset).into(),
            },
        )?;
        finish_forge(&mut ctl)?;
    }
    // Save As a sibling: in-place save is a session-target operation, and the
    // fixture only needs a verified project on disk.
    let source = temp.join("Song.rizz");
    ctl.save_as(&source)?;
    drop(ctl);
    Ok((cleanup, source))
}

fn runtime(source: &Path) -> anyhow::Result<Runtime<Studio>> {
    let score = Score::load(source, true)?;
    let mut rt = Runtime::new(Studio::new(score), view, (1920., 1080.), Env::new(true, 1.));
    rt.poll = Some(poll);
    rt.frame(0.);
    Ok(rt)
}

/// The keybed feeds a live MIDI slot before its inserts. `forge_project`
/// intentionally creates compatibility prints, which have no such input.
fn monitored_project() -> anyhow::Result<(CopyFolder, Runtime<Studio>)> {
    let folder = CopyFolder(
        std::env::temp_dir().join(format!("rune-wet-meter-{}", rizz_core::ProjectId::new())),
    );
    fs::create_dir(&folder.0)?;
    let seed = Controller::create(&folder.0.join("Seed.rizz"))?;
    let mut ctl = Controller::open(&seed, true)?;
    let track = ctl.project().tracks()[0].id();
    ctl.import_midi(track, &midi_file(&folder.0)?)?;
    ctl.assign_live_preset(track, "Floor Pillow")?;
    let source = folder.0.join("Monitor.rizz");
    ctl.save_as(&source)?;
    drop(ctl);
    let mut rt = runtime(&source)?;
    open_playable(&mut rt);
    assert!(super::keybed::eligible(&rt.state));
    assert_eq!(rt.state.song.doc().tracks()[0].id(), track);
    assert!(!rt.state.playing);
    Ok((folder, rt))
}

fn key(rt: &mut Runtime<Studio>, key: rune::Key) {
    let event = rune::KeyEvent {
        key,
        mods: rune::Mods::default(),
    };
    rt.key(event.clone());
    rt.key_up(event);
    rt.frame(0.016);
}

fn await_deadline(rt: &mut Runtime<Studio>, what: &str, ready: impl Fn(&Studio) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !ready(&rt.state) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(4));
        rt.frame(0.01);
    }
}

fn a11y_name(rt: &Runtime<Studio>, key: &str) -> Option<String> {
    fn find<'a>(node: &'a serde_json::Value, key: &str) -> Option<&'a serde_json::Value> {
        if node["key"].as_str() == Some(key) {
            return Some(node);
        }
        node["children"]
            .as_array()?
            .iter()
            .find_map(|child| find(child, key))
    }
    let tree = rt.accessibility_json();
    find(&tree, key).and_then(|node| node["name"].as_str().map(str::to_owned))
}

fn pump_for(rt: &mut Runtime<Studio>, millis: u64) {
    let until = Instant::now() + Duration::from_millis(millis);
    while Instant::now() < until {
        std::thread::sleep(Duration::from_millis(4));
        rt.frame(0.01);
    }
}

/// The mixer witness for measured peak hold: monitor input latches held peaks
/// on the monitored track and the master, the holds never decay with time,
/// and the strip's explicit reset is the only way they clear. Track mute
/// silences the measured buses on the spot, so the reset witness never waits
/// out an envelope tail.
#[test]
fn monitored_peak_hold_persists_until_explicit_reset_on_track_and_master() -> anyhow::Result<()> {
    let (_cleanup, mut rt) = monitored_project()?;
    let track = rt.state.song.doc().tracks()[0].id();
    let track_peak_key = format!("mix-peak-{track}");

    let (x, y) = element_center(&rt, "forge-keybed-key-60");
    rt.pointer_down(x, y);
    rt.frame(0.016);
    await_deadline(
        &mut rt,
        "track and master measurement before opening Mixer",
        |s| {
            s.frame.as_ref().is_some_and(|frame| {
                frame
                    .tracks
                    .get(&track)
                    .is_some_and(|m| m.peak_l.max(m.peak_r) > 0.001)
                    && frame.master.is_some_and(|m| m.peak_l.max(m.peak_r) > 0.001)
            })
        },
    );
    rt.pointer_up(x, y);
    rt.frame(0.016);
    rt.click("bottom-tab-mixer");
    rt.frame(0.016);
    pump_for(&mut rt, 500);

    let mut holds = Vec::new();
    for key in [&track_peak_key, &"mix-peak-master".to_string()] {
        let label = a11y_name(&rt, key)
            .unwrap_or_else(|| panic!("{key} must be mounted in the bottom mixer"));
        assert!(
            label.contains("peak hold and clip indicator: ") && label.contains("dBFS"),
            "{key} must identify a measured held peak, got: {label}"
        );
        assert!(
            !label.contains("no peak held"),
            "{key} shows measured evidence while monitoring: {label}"
        );
        holds.push(label);
    }

    // Muting silences the measured post-fader buses immediately; the held
    // peaks are latched evidence and must not follow the bars down.
    rt.click(&format!("mix-mute-{track}"));
    rt.frame(0.016);
    pump_for(&mut rt, 2400);
    for (key, before) in [&track_peak_key, &"mix-peak-master".to_string()]
        .into_iter()
        .zip(&holds)
    {
        let label = a11y_name(&rt, key).expect("peak row still mounted");
        assert_eq!(
            &label, before,
            "{key} held peak must never decay with time or silence"
        );
    }

    // The explicit reset is the one way out — and with the buses measuring
    // silence it clears to the floor honestly.
    for key in [&track_peak_key, &"mix-peak-master".to_string()] {
        rt.click(key);
        rt.frame(0.016);
    }
    pump_for(&mut rt, 300);
    for key in [&track_peak_key, &"mix-peak-master".to_string()] {
        let label = a11y_name(&rt, key).expect("peak row still mounted");
        assert!(
            label.contains("no peak held"),
            "{key} must clear on the explicit reset, got: {label}"
        );
    }
    drop(rt);
    Ok(())
}

/// Show the instrument the way a musician does: click the Devices bottom tab
/// in the arrangement. The docked surface presents one composite keyboard
/// ring — Left/Right move between controls, Up/Down adjust the selected one —
/// which is exactly how a keyboard-driven musician plays it.
fn show_devices(rt: &mut Runtime<Studio>) {
    rt.click("bottom-tab-devices");
    for _ in 0..3 {
        rt.frame(0.03);
    }
}

fn patch_scalar(patch_json: &str, key: &str) -> Option<serde_json::Value> {
    let patch: serde_json::Value = serde_json::from_str(patch_json).ok()?;
    patch["set"].get(key).cloned()
}

fn element_center(rt: &Runtime<Studio>, key: &str) -> (f32, f32) {
    let rect = rt
        .elements()
        .iter()
        .find(|element| element.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("{key} is mounted"))
        .rect;
    (rect[0] + rect[2] / 2., rect[1] + rect[3] / 2.)
}

/// A held monitored note is measured at the track's post-fader meter and at
/// the master even while the transport is stopped. Direct audition output
/// that bypasses those measured buses cannot satisfy this witness.
#[test]
fn keybed_monitor_peak_reaches_track_and_master_while_stopped() -> anyhow::Result<()> {
    let (_cleanup, mut rt) = monitored_project()?;
    let track = rt.state.song.doc().tracks()[0].id();
    assert!(!rt.state.playing, "fixture transport starts stopped");

    let (x, y) = element_center(&rt, "forge-keybed-key-60");
    rt.pointer_down(x, y);
    rt.frame(0.016);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let measured = rt.state.frame.as_ref().is_some_and(|frame| {
            let track_peak = frame
                .tracks
                .get(&track)
                .is_some_and(|meter| meter.peak_l.max(meter.peak_r) > 0.001);
            let master_peak = frame
                .master
                .is_some_and(|meter| meter.peak_l.max(meter.peak_r) > 0.001);
            track_peak && master_peak
        });
        if measured {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for measured stopped monitor peaks: {:?}",
            rt.state
                .frame
                .as_ref()
                .map(|frame| (frame.tracks.get(&track), frame.master))
        );
        std::thread::sleep(Duration::from_millis(4));
        rt.frame(0.01);
    }
    rt.pointer_up(x, y);
    rt.frame(0.016);
    drop(rt);
    Ok(())
}

fn open_playable(rt: &mut Runtime<Studio>) {
    show_devices(rt);
    assert!(
        rt.find("forge-play").is_some(),
        "pedal Play button missing — is a Forge track selected?"
    );
    rt.click("forge-play");
    rt.frame(0.016);
    assert!(
        rt.state.forge.editor.is_some(),
        "playable surface did not open a session"
    );
    assert!(rt.state.forge.playable, "session is not in playable mode");
    assert!(rt.find("forge-play-filter1.cutoff").is_some());
}

fn cutoff_text(rt: &Runtime<Studio>, key: &str) -> String {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .and_then(|e| e.text)
        .unwrap_or_else(|| panic!("missing readout {key}"))
}

fn cutoff_wire(rt: &Runtime<Studio>) -> f64 {
    rt.state
        .forge
        .editor
        .as_ref()
        .expect("open draft")
        .draft
        .value("filter1.cutoff")
        .unwrap()
        .as_f64()
        .unwrap()
}

/// The production pedal can rebuild several times before release. A release
/// at the last preview sample must still publish that edit into Filter 1.
#[test]
fn cutoff_pedal_drag_publishes_preview_draft_apply_and_undo() -> anyhow::Result<()> {
    let folder = CopyFolder(
        std::env::temp_dir().join(format!("forge-cutoff-{}", rizz_core::ProjectId::new())),
    );
    fs::create_dir(&folder.0)?;
    let seed = Controller::create(&folder.0.join("Cutoff.rizz"))?;
    let mut score = Score::load(&seed, true)?;
    let target = score.ctl.add_forge_track("Gold Finch")?;
    score.reindex();
    let mut s = Studio::new(score);
    let selected = s
        .song
        .doc()
        .tracks()
        .iter()
        .position(|t| t.id() == target)
        .unwrap();
    s.select_track(selected);
    super::reveal(&mut s);
    let doc = s.song.doc().clone();
    let depth = s.song.ctl.undo_stack().undo_len();
    let mut rt = Runtime::new(s, view, (1920., 1080.), Env::new(true, 1.));
    rt.frame(0.016);
    rt.settle_all();
    let readout = "forge-cutoff-readout";
    assert_eq!(cutoff_text(&rt, readout), "3.10 kHz");
    let [left, top, w, h] = rt.presented("forge-cutoff").unwrap().0;
    assert!(w >= 58. && h >= 58.);
    // Press inside the visible cap, not via Runtime::click or a semantic action.
    let (x, y) = (left + w * 0.6, top + h * 0.5);
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.pointer_move(x + 2., y - 18.);
    rt.frame(0.016);
    assert_eq!(cutoff_text(&rt, readout), "6.18 kHz");
    rt.cancel_pointer();
    rt.frame(0.016);
    assert_eq!(cutoff_text(&rt, readout), "3.10 kHz");
    assert!(rt.state.forge.editor.is_none());

    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.pointer_move(x + 9., y);
    rt.frame(0.016);
    rt.pointer_move(x + 18., y + 2.);
    rt.frame(0.016);
    assert_eq!(cutoff_text(&rt, readout), "6.18 kHz");
    rt.pointer_up(x + 18., y + 2.);
    rt.frame(0.016);
    rt.settle_all();
    assert!((cutoff_wire(&rt) - 0.83).abs() < 1e-6);
    assert_eq!(
        cutoff_text(&rt, "forge-readout-filter1.cutoff"),
        "6.181 kHz"
    );
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
    // The hand-off lands on the actual Filter 1 knob. A leftward drag
    // previews into the same draft; capture loss restores the pedal edit.
    let (dx, dy) = rt.find("forge-deep-filter1.cutoff").unwrap();
    rt.pointer_down(dx, dy);
    rt.pointer_move(dx - 18., dy);
    rt.frame(0.016);
    assert!((cutoff_wire(&rt) - 0.73).abs() < 1e-6);
    rt.cancel_pointer();
    rt.frame(0.016);
    assert!((cutoff_wire(&rt) - 0.83).abs() < 1e-6);
    rt.click("forge-apply");
    rt.frame(0.016);
    rt.settle_all();
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    assert_eq!(cutoff_text(&rt, readout), "6.18 kHz");
    assert!(rt.state.song.ctl.undo()?);
    assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
    rt.update(|s, _| s.song.reindex());
    rt.frame(0.016);
    assert_eq!(cutoff_text(&rt, readout), "3.10 kHz");

    rt.click(readout);
    rt.frame(0.016);
    rt.settle_all();
    assert_eq!(rt.presented_focus_key(), Some("forge-entry-filter1.cutoff"));
    key(&mut rt, rune::Key::Text("995".into()));
    key(&mut rt, rune::Key::Enter);
    rt.frame(0.016);
    assert_eq!(
        cutoff_text(&rt, "forge-readout-filter1.cutoff"),
        "995.00 Hz"
    );
    rt.click("forge-cancel");
    rt.frame(0.016);
    assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));

    // Rebuilding the same keyed pedal on a new document revision cannot
    // transfer the held drag to that revision, even on the same track.
    rt.settle_all();
    let (x, y) = rt.find("forge-cutoff").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_move(x + 18., y);
    rt.frame(0.016);
    assert_eq!(cutoff_text(&rt, readout), "6.18 kHz");
    rt.state.song.ctl.add_track("Another track")?;
    rt.update(|s, _| s.song.reindex());
    rt.frame(0.016);
    rt.pointer_up(x + 18., y);
    rt.frame(0.016);
    assert!(rt.state.forge.editor.is_none());
    assert_eq!(cutoff_text(&rt, readout), "3.10 kHz");
    Ok(())
}

#[test]
fn cutoff_reset_and_readout_cannot_land_on_a_rebound_pedal() -> anyhow::Result<()> {
    let (_folder, source) = forge_project("cutoff-owner", &["Gold Finch", "Cloud Map"])?;
    let mut rt = runtime(&source)?;
    rt.update(|s, _| {
        s.select_track(0);
        super::reveal(s);
    });
    rt.frame(0.016);
    rt.settle_all();
    // Same geometry and same cutoff on both tracks: release must check
    // identity even when the newly presented face looks identical.
    let (x, y) = rt.find("forge-cutoff-readout").unwrap();
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.update(|s, _| s.select_track(1));
    rt.frame(0.016);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert!(rt.state.forge.editor.is_none());
    assert!(rt.state.forge.controls.entry.is_none());
    rt.settle_all();
    // The second down arms Rune's double-press, which is dispatched after
    // drag-up. Advance only the document revision before the second up.
    let (x, y) = rt.find("forge-cutoff").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.state.song.ctl.add_track("Advance revision")?;
    rt.update(|s, _| s.song.reindex());
    rt.frame(0.016);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert!(rt.state.forge.editor.is_none());
    assert!(rt.state.forge.pedal_drag.is_none());
    rt.settle_all();
    assert_eq!(cutoff_text(&rt, "forge-cutoff-readout"), "3.10 kHz");
    // A fresh double-press on that revision must still reset to 1 kHz.
    let (x, y) = rt.find("forge-cutoff").unwrap();
    for _ in 0..2 {
        rt.pointer_down(x, y);
        rt.frame(0.016);
        rt.pointer_up(x, y);
        rt.frame(0.016);
    }
    let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
    assert!((draft.plain("filter1.cutoff").unwrap() - 1000.).abs() < 0.01);
    Ok(())
}

#[test]
fn held_cutoff_cannot_restore_metadata_over_another_edit() -> anyhow::Result<()> {
    let (_folder, source) = forge_project("cutoff-stale", &["Gold Finch"])?;
    let mut rt = runtime(&source)?;
    open_playable(&mut rt);
    rt.settle_all();
    let doc = rt.state.song.doc().clone();
    let (x, y) = rt.find("forge-play-filter1.cutoff").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_move(x, y - 9.);
    rt.frame(0.016);
    assert!((cutoff_wire(&rt) - 0.78).abs() < 1e-6);
    key(&mut rt, rune::Key::Right);
    key(&mut rt, rune::Key::Up);
    let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
    assert_eq!(draft.last_touched(), Some("filter2.cutoff"));
    let after_keys = draft.request().unwrap();
    assert!(rt.state.forge.controls.transaction.is_some());
    rt.cancel_pointer();
    rt.frame(0.016);
    assert_eq!(
        rt.state.forge.editor.as_ref().unwrap().draft.request(),
        Some(after_keys)
    );
    assert!(rt.state.forge.controls.transaction.is_none());

    // A later Grit edit carries an insert request outside the cutoff wire
    // value. Neither another preview nor release may rewind those fields.
    let (x, y) = rt.find("forge-play-filter1.cutoff").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_move(x - 9., y);
    rt.frame(0.016);
    rt.update(|s, _| {
        let target = s.forge.editor.as_ref().unwrap().draft.target();
        super::edit(s, target, |draft| {
            draft.performance(
                &rizz_vm::forge::Mapping {
                    key: "filter1.drive".into(),
                    label: "Grit".into(),
                },
                9.,
            )
        });
    });
    let after_grit = rt
        .state
        .forge
        .editor
        .as_ref()
        .unwrap()
        .draft
        .request()
        .unwrap();
    assert_eq!(after_grit.grit, Some(0.5));
    rt.pointer_move(x - 27., y);
    rt.frame(0.016);
    rt.pointer_up(x - 36., y);
    rt.frame(0.016);
    assert_eq!(
        rt.state.forge.editor.as_ref().unwrap().draft.request(),
        Some(after_grit)
    );
    assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
    Ok(())
}

#[test]
fn cutoff_playable_dock_drag_fine_wheel_and_entry_share_one_value() -> anyhow::Result<()> {
    let (_folder, source) = forge_project("cutoff-dock", &["Gold Finch"])?;
    let mut rt = runtime(&source)?;
    open_playable(&mut rt);
    rt.settle_all();
    let doc = rt.state.song.doc().clone();
    let key_name = "forge-play-filter1.cutoff";
    let readout = "forge-play-readout-filter1.cutoff";
    let (x, y) = rt.find(key_name).unwrap();
    rt.pointer_down(x, y);
    rt.pointer_move(x, y + 18.);
    rt.frame(0.016);
    assert!((cutoff_wire(&rt) - 0.63).abs() < 1e-6);
    assert_eq!(cutoff_text(&rt, readout), "1.552 kHz");
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert!(!rt.state.forge.editor.as_ref().unwrap().draft.dirty());
    assert_eq!(cutoff_text(&rt, readout), "3.098 kHz");

    let shift = rune::Mods {
        shift: true,
        ..Default::default()
    };
    rt.physical_input(rune::PhysicalInput::Modifiers(shift));
    rt.pointer_down(x, y);
    rt.pointer_move(x, y - 18.);
    rt.frame(0.016);
    rt.physical_input(rune::PhysicalInput::Modifiers(Default::default()));
    rt.pointer_up(x, y - 18.);
    rt.frame(0.016);
    assert!((cutoff_wire(&rt) - 0.74).abs() < 1e-6);
    key(&mut rt, rune::Key::Right);
    rt.wheel_event(rune::WheelEvent::new(0., 40.).at(x, y));
    rt.frame(0.016);
    assert_eq!(rt.state.forge.dock_cursor.as_deref(), Some(key_name));
    assert!((cutoff_wire(&rt) - 0.73).abs() < 1e-6);
    let fine = rune::KeyEvent {
        key: rune::Key::Up,
        mods: shift,
    };
    rt.key(fine.clone());
    rt.key_up(fine);
    rt.frame(0.016);
    assert!((cutoff_wire(&rt) - 0.731).abs() < 1e-6);
    assert_eq!(cutoff_text(&rt, readout), "3.119 kHz");
    key(&mut rt, rune::Key::Enter);
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("forge-entry-filter1.cutoff"));
    key(&mut rt, rune::Key::Escape);
    assert!((cutoff_wire(&rt) - 0.731).abs() < 1e-6);
    assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
    Ok(())
}

/// Unlike compatibility prints, a direct instrument has a wet input on the
/// selected track. Keep polling disabled initially to exercise cold presses.
fn cold_keybed() -> anyhow::Result<(CopyFolder, Runtime<Studio>)> {
    let folder = CopyFolder(
        std::env::temp_dir().join(format!("forge-keys-{}", rizz_core::ProjectId::new())),
    );
    fs::create_dir(&folder.0)?;
    let seed = Controller::create(&folder.0.join("Keys.rizz"))?;
    let mut score = Score::load(&seed, true)?;
    score.ctl.add_forge_track("Floor Pillow")?;
    score.ctl.add_forge_track("Ballast")?;
    score.reindex();
    let mut studio = Studio::new(score);
    super::open_first_playable(&mut studio);
    assert!(super::keybed::eligible(&studio));
    let mut rt = Runtime::new(studio, view, (1920., 1080.), Env::new(true, 1.));
    rt.frame(0.016);
    assert!(rt.find("forge-keybed-key-60").is_some());
    Ok((folder, rt))
}

fn keybed_attacks(s: &Studio) -> Vec<(u8, i32)> {
    let mut attacks = Vec::new();
    super::keybed::replay(s, &mut attacks);
    crate::midiin::replay(s, &mut attacks);
    attacks
        .into_iter()
        .map(|event| {
            let rizzdaw_rune::controller::monitor::Input::NoteOn { pitch, note_id, .. } = event
            else {
                panic!("unexpected release")
            };
            (pitch, note_id)
        })
        .collect()
}

/// UX05 E: Compose pins the draft to its instrument while the arrangement
/// selection follows the musician. Open must never add or retarget a track.
#[cfg(all(feature = "workspace-experimental", feature = "manifold-experimental"))]
#[test]
fn ctrl_k_dirty_forge_cutoff_visits_strings_and_returns_for_apply_undo_and_cancel()
-> anyhow::Result<()> {
    use crate::workspace::{self, Panel};
    use rune::{AppSpec, Key};
    use std::sync::Arc;

    fn palette(rt: &mut Runtime<Studio>, query: &str, finish: Key) {
        let shortcut = rune::KeyEvent::from(Key::Command('k'));
        rt.key(shortcut.clone());
        rt.key_up(shortcut);
        rt.frame(0.016);
        assert_eq!(rt.presented_focus_key(), Some("command-search"));
        key(rt, Key::Text(query.into()));
        assert!(
            rt.elements().iter().any(|e| {
                e.key.as_deref().is_some_and(|k| k.starts_with("command-"))
                    && e.label
                        .as_deref()
                        .is_some_and(|name| name.starts_with(query))
            }),
            "{query}"
        );
        key(rt, finish);
        rt.settle_all();
        assert!(!rt.state.commands.is_open());
    }

    fn select(rt: &mut Runtime<Studio>, id: rizz_core::TrackId) {
        // Hit the number inside the header, clear of its mixer controls.
        let (x, y) = element_center(rt, &format!("lane-number-{id}"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.016);
        rt.settle_all();
        assert_eq!(rt.state.song.doc().tracks()[rt.state.track].id(), id);
    }

    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = Controller::create(&dir.path().join("Palette.rizz"))?;
    let mut s = Studio::new(Score::load(&path, true)?);
    s.paths.local = dir.path().join("profile");
    s.browser = crate::browser::State::new(&s.paths.local);
    s.null_explicit = true;
    s.ui_zoom = 1.;
    let size = (2560., 1440.);
    let spec = AppSpec::without_init("Studio", size, view);
    let mut rt = crate::studio_input(spec, s).headless_runtime(size, Env::new(true, 1.));
    rt.poll = Some(poll);
    rt.window_focus(true);
    rt.frame(0.);
    palette(&mut rt, "Open Compose", Key::Enter);
    palette(&mut rt, "Add Strings", Key::Enter);
    let strings = rt.state.song.doc().tracks()[rt.state.track].id();
    palette(&mut rt, "Add Forge", Key::Enter);
    let doc = rt.state.song.doc().clone();
    let owner = &doc.tracks()[rt.state.track];
    let slot = owner.native_instrument().unwrap();
    let clip = rt.state.selected().unwrap().id();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    assert_ne!(owner.id(), strings);
    assert!(rt.state.null && !rt.state.playing);

    // First apply from the deep editor. After Undo, cancel a playable edit
    // with a real redo entry at risk.
    for (control, readout, action) in [
        (
            "forge-cutoff",
            "forge-readout-filter1.cutoff",
            "forge-apply",
        ),
        (
            "forge-play-filter1.cutoff",
            "forge-play-readout-filter1.cutoff",
            "forge-cancel",
        ),
    ] {
        let revision = rt.state.song.ctl.document_revision();
        let redo = rt.state.song.ctl.undo_stack().redo_len();
        if action == "forge-cancel" {
            assert_eq!(redo, 1);
            rt.click("forge-play");
            rt.settle_all();
            assert!(super::keybed::eligible(&rt.state));
        }
        let (x, y) = rt.find(control).unwrap();
        rt.pointer_down(x, y);
        rt.pointer_move(x, y - 18.);
        rt.frame(0.016);
        rt.pointer_up(x, y - 18.);
        rt.frame(0.016);
        rt.settle_all();
        assert!((cutoff_wire(&rt) - 0.83).abs() < 1e-6);
        assert_eq!(cutoff_text(&rt, readout), "6.181 kHz");
        let draft = super::monitor_draft(&rt.state).unwrap();
        let request = draft.request().unwrap();
        assert_eq!(
            (request.target.track, request.target.slot),
            (owner.id(), slot.id)
        );
        let patch = draft.patch().clone();
        let edit = draft.edit_revision();
        let unchanged = |s: &Studio| {
            let draft = super::monitor_draft(s).expect("current, bound Forge draft");
            assert_eq!(draft.request().as_ref(), Some(&request));
            assert_eq!(draft.patch(), &patch);
            assert_eq!(draft.edit_revision(), edit);
            assert!(Arc::ptr_eq(&doc, s.song.doc()));
            assert_eq!(s.song.ctl.document_revision(), revision);
            assert_eq!(s.song.ctl.undo_stack().undo_len(), depth);
            assert_eq!(s.song.ctl.undo_stack().redo_len(), redo);
            assert!(!s.playing && !s.song.ctl.forge_edit_active());
        };
        unchanged(&rt.state);
        palette(&mut rt, "Add Strings", Key::Enter);
        assert!(rt.state.notice.contains("Forge"), "{}", rt.state.notice);
        unchanged(&rt.state);
        assert_eq!(rt.state.selected().unwrap().id(), clip);
        select(&mut rt, strings);
        let selection = |s: &Studio| (s.track, s.clip, s.anchor, s.edit.group.clone());
        let selected = selection(&rt.state);
        palette(&mut rt, "Open Strings", Key::Enter);
        assert_eq!(rt.presented_focus_key(), Some("wui-tab-strings"));
        assert!(rt.find("strings-pressure").is_some());
        assert_eq!(selection(&rt.state), selected);
        assert!(!super::keybed::eligible(&rt.state));
        unchanged(&rt.state);

        // Unmount Forge entirely. Escape must leave Strings maximized.
        rt.click("compose-left");
        rt.settle_all();
        palette(&mut rt, "Open Forge", Key::Escape);
        assert!(workspace::mounted(&rt.state, Panel::Strings));
        assert!(rt.find("forge-editor").is_none());
        assert_eq!(selection(&rt.state), selected);
        unchanged(&rt.state);
        palette(&mut rt, "Open Forge", Key::Enter);
        assert!(workspace::mounted(&rt.state, Panel::Forge));
        assert_eq!(cutoff_text(&rt, readout), "6.181 kHz");
        assert_eq!(selection(&rt.state), selected);
        assert!(!super::keybed::eligible(&rt.state));
        unchanged(&rt.state);

        // Returning to the owning phrase re-enables the same playable
        // session. Leave Strings selected again to exercise Cancel there.
        if action == "forge-cancel" {
            select(&mut rt, owner.id());
            assert_eq!(rt.state.selected().unwrap().id(), clip);
            assert!(super::keybed::eligible(&rt.state));
            unchanged(&rt.state);
            select(&mut rt, strings);
            assert!(!super::keybed::eligible(&rt.state));
            unchanged(&rt.state);
        }
        rt.click(action);
        rt.frame(0.016);
        rt.settle_all();
        assert!(!super::pending(&rt.state) && !super::editing(&rt.state));
        assert_eq!(rt.presented_focus_key(), Some("compose-forge"));
        assert_eq!(selection(&rt.state), selected);
        assert_eq!(rt.state.song.doc().track(strings), doc.track(strings));
        if action == "forge-apply" {
            let applied = rt.state.song.doc().track(owner.id()).unwrap();
            let instrument = applied.native_instrument().unwrap();
            assert_eq!(instrument.id, slot.id);
            assert_eq!(applied.clips(), owner.clips());
            assert_eq!(
                patch_scalar(&instrument.patch_json, "filter1.cutoff"),
                Some(patch["set"]["filter1.cutoff"].clone())
            );
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
            palette(&mut rt, "Undo", Key::Enter);
        } else {
            assert_eq!(rt.state.song.ctl.document_revision(), revision);
            assert_eq!(rt.state.song.ctl.undo_stack().redo_len(), redo);
        }
        assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        assert_eq!(selection(&rt.state), selected);
        select(&mut rt, owner.id());
        assert_eq!(rt.state.selected().unwrap().id(), clip);
        assert_eq!(cutoff_text(&rt, "forge-cutoff-readout"), "3.10 kHz");
    }
    Ok(())
}

/// UX05 F: inspect the loaded sound without replacing the draft that
/// supplied the held note's live controls and will be committed by Apply.
#[test]
fn playable_held_cutoff_compare_restore_apply_and_undo() -> anyhow::Result<()> {
    use rizz_engine::forge_studio::LiveBases;
    use std::sync::Arc;

    let (_folder, mut rt) = monitored_project()?;
    rt.settle_all();
    let doc = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let track = &doc.tracks()[0];
    let slot = track.native_instrument().unwrap();
    let loaded: serde_json::Value = serde_json::from_str(&slot.patch_json)?;
    let readout = "forge-play-readout-filter1.cutoff";
    let before = cutoff_text(&rt, readout);
    let cutoff = cutoff_wire(&rt);
    let peak = |s: &Studio| {
        let meter = s.frame.as_ref()?.tracks.get(&track.id())?;
        Some(meter.peak_l.max(meter.peak_r))
    };

    // Pointer ownership leaves the dock's cutoff control keyboard-accessible.
    let (x, y) = element_center(&rt, "forge-keybed-key-60");
    rt.pointer_down(x, y);
    rt.frame(0.016);
    await_deadline(&mut rt, "held C4 on the monitored track", |s| {
        crate::typing::ready(s) && peak(s).is_some_and(|p| p > 0.001)
    });
    let held = keybed_attacks(&rt.state);
    assert!(matches!(held.as_slice(), [(60, id)] if *id >= 0x30000));
    key(&mut rt, rune::Key::Up);
    assert!((cutoff_wire(&rt) - cutoff - 0.01).abs() < 1e-6);
    let after = cutoff_text(&rt, readout);
    assert_ne!(before, after);
    assert!(crate::typing::ready(&rt.state));
    assert_eq!(keybed_attacks(&rt.state), held);
    let draft = super::monitor_draft(&rt.state).unwrap();
    let target = draft.target();
    assert_eq!((target.track, target.slot), (track.id(), slot.id));
    let revision = draft.edit_revision();
    let edited = draft.preview().patch().clone();
    let bases = LiveBases::between(&loaded, &edited).unwrap();
    assert_ne!(bases, LiveBases::default());

    // Check release before Deep edit retires the playable monitor.
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert!(keybed_attacks(&rt.state).is_empty());
    await_deadline(&mut rt, "C4 release on the monitored track", |s| {
        crate::typing::ready(s) && peak(s).is_some_and(|p| p < 0.00001)
    });
    rt.click("forge-play-deep");
    rt.frame(0.016);
    rt.settle_all();
    for (button, inspecting, expected) in [
        ("forge-compare", true, &loaded),
        ("forge-compare-restore", false, &edited),
    ] {
        rt.click(button);
        rt.frame(0.016);
        rt.settle_all();
        let e = rt.state.forge.editor.as_ref().unwrap();
        assert_eq!(e.compare.comparing(), inspecting);
        let preview = e.compare.clone().preview(&e.draft).unwrap();
        assert_eq!(preview.patch(), expected);
        if inspecting {
            assert_eq!(
                cutoff_text(&rt, "forge-compare-row-filter1.cutoff"),
                format!("filter1.cutoff: loaded {before} · draft {after}")
            );
        }
        let voice = super::monitor_draft(&rt.state).unwrap();
        assert_eq!(voice.target(), target);
        assert_eq!(voice.edit_revision(), revision);
        assert_eq!(voice.preview().patch(), &edited);
        assert_eq!(
            LiveBases::between(voice.original(), voice.patch()),
            Some(bases)
        );
        assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    }

    rt.click("forge-apply");
    rt.frame(0.016);
    assert!(rt.state.forge.editor.is_none(), "{}", rt.state.notice);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    let applied = rt.state.song.doc().track(target.track).unwrap();
    let instrument = applied.native_instrument().unwrap();
    assert_eq!(instrument.id, target.slot);
    assert_eq!(
        patch_scalar(&instrument.patch_json, "filter1.cutoff"),
        Some(edited["set"]["filter1.cutoff"].clone())
    );
    rt.click("menu-edit");
    rt.frame(0.016);
    rt.click("edit-undo");
    rt.frame(0.016);
    assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    Ok(())
}

#[test]
fn keybed_cold_mixed_chord_replays_only_survivors_and_releases_independently() -> anyhow::Result<()>
{
    use crate::{midiin, typing};
    let (_folder, mut rt) = cold_keybed()?;
    let doc = rt.state.song.doc().clone();
    let history = rt.state.song.ctl.undo_stack().undo_len();
    let mut writer = rt.state.midiin.input.inject("Keys");
    midiin::toggle_monitor(&mut rt.state);
    let a = rune::KeyEvent::from(rune::Key::Text("a".into()));
    rt.update(|s, tx| {
        super::keybed::key_down(s, 61, tx);
        super::keybed::key_up(s);
        assert!(super::keybed::physical_down(s, &a, tx));
        assert!(typing::warming(s));
    });
    let (x, y) = rt.find("forge-keybed-key-60").unwrap();
    let physical = keybed_attacks(&rt.state);
    assert_eq!(physical.len(), 1);
    rt.pointer_down(x, y);
    rt.frame(0.016);
    let layered = keybed_attacks(&rt.state);
    assert_eq!(layered.len(), 2, "keybed lost an owner: {layered:?}");
    assert_eq!(layered[0], physical[0]);
    for packet in [[0x90, 60, 82], [0x91, 60, 81], [0x81, 60, 0]] {
        writer.receive(0, &packet, Instant::now());
    }
    rt.update(|s, tx| {
        midiin::poll(s, tx);
    });
    let attacks = keybed_attacks(&rt.state);
    assert_eq!(attacks.len(), 3);
    assert!(attacks.iter().all(|&(pitch, _)| pitch == 60));
    assert!((0x10000..0x20000).contains(&attacks[0].1));
    assert!(attacks[1].1 >= 0x30000);
    assert_eq!(attacks[2].1, 0x2003c);
    assert_eq!(midiin::key_state(&rt.state, 60), (true, false));
    rt.poll = Some(poll);
    await_deadline(&mut rt, "wet keybed monitor", typing::ready);
    assert_eq!(keybed_attacks(&rt.state), attacks);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert_eq!(keybed_attacks(&rt.state), [attacks[0], attacks[2]]);
    rt.click("forge-keybed-octave-up");
    rt.update(|s, tx| {
        assert!(super::keybed::physical_up(
            s,
            &rune::KeyEvent::from(rune::Key::Command('a')),
            tx
        ));
        assert!(!super::keybed::physical_up(s, &a, tx));
        assert!(super::keybed::physical_down(s, &a, tx));
        assert_eq!(keybed_attacks(s)[0].0, 72);
        assert!(super::keybed::physical_up(s, &a, tx));
    });
    assert_eq!(keybed_attacks(&rt.state), [attacks[2]]);
    writer.receive(0, &[0xb0, 64, 127], Instant::now());
    writer.receive(0, &[0x80, 60, 0], Instant::now());
    rt.frame(0.016);
    assert_eq!(midiin::key_state(&rt.state, 60), (false, true));
    writer.receive(0, &[0xb0, 64, 0], Instant::now());
    rt.frame(0.016);
    assert!(keybed_attacks(&rt.state).is_empty());
    assert!(!rt.state.forge.editor.as_ref().unwrap().dirty());
    assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
    assert_eq!(history, rt.state.song.ctl.undo_stack().undo_len());
    Ok(())
}

#[test]
fn keybed_blur_and_track_change_discard_stale_worker_and_sustain() -> anyhow::Result<()> {
    use crate::typing;
    let (_folder, mut rt) = cold_keybed()?;
    let lane = rt.state.track;
    rt.click("forge-keybed-pedal");
    rt.update(|s, tx| {
        super::keybed::key_down(s, 60, tx);
        super::keybed::key_up(s);
        assert_eq!(
            s.forge
                .editor
                .as_ref()
                .unwrap()
                .keybed
                .model()
                .sustained_count(),
            1
        );
        typing::focus(s, false);
        super::keybed::key_down(s, 65, tx);
        assert!(keybed_attacks(s).is_empty());
        assert!(!s.forge.editor.as_ref().unwrap().keybed.model().pedal());
        typing::focus(s, true);
        super::keybed::key_down(s, 67, tx);
        assert_eq!(keybed_attacks(s).len(), 1);
        s.select_track(lane + 1);
        assert!(!super::keybed::eligible(s));
        super::keybed::key_down(s, 72, tx);
        assert_eq!(
            s.forge.editor.as_ref().unwrap().keybed.model().held_count(),
            0
        );
        s.select_track(lane);
        super::keybed::key_down(s, 71, tx);
    });
    rt.poll = Some(poll);
    await_deadline(&mut rt, "replacement monitor", typing::ready);
    let attacks = keybed_attacks(&rt.state);
    assert_eq!(attacks.len(), 1);
    assert_eq!(attacks[0].0, 71);
    rt.state.stop_transport();
    assert!(keybed_attacks(&rt.state).is_empty());
    assert!(!typing::ready(&rt.state));
    Ok(())
}

#[test]
fn perform_empty_offers_a_reversible_factory_draft() -> anyhow::Result<()> {
    let name = rizz_dsp::forge::presets::ALL
        .iter()
        .find(|p| !p.has_macros())
        .unwrap()
        .name;
    let (_cleanup, source) = forge_project("try-wobble", &[name])?;
    let mut rt = runtime(&source)?;
    show_devices(&mut rt);
    let original = rt.state.song.doc().clone();
    rt.click("forge-edit");
    rt.frame(0.016);
    rt.click("forge-tab-Perform");
    rt.frame(0.016);
    rt.click("forge-try-wobble");
    rt.frame(0.016);
    assert!(rt.find("forge-rate-1/8T").is_some());
    assert!(rt.state.forge.editor.as_ref().unwrap().dirty());
    assert!(std::sync::Arc::ptr_eq(&original, rt.state.song.doc()));
    rt.click("forge-cancel");
    rt.frame(0.016);
    assert!(rt.state.forge.editor.is_none());
    assert!(std::sync::Arc::ptr_eq(&original, rt.state.song.doc()));
    Ok(())
}

#[test]
fn add_track_closes_clean_forge_but_preserves_a_dirty_draft() -> anyhow::Result<()> {
    let (_cleanup, source) = forge_project("add-track", &[rizz_dsp::forge::presets::ALL[0].name])?;
    let mut rt = runtime(&source)?;
    open_playable(&mut rt);
    let count = rt.state.song.doc().tracks().len();
    key(&mut rt, rune::Key::Up);
    let revision = rt.state.song.ctl.document_revision();
    rt.state.apply_action("track-add");
    assert_eq!(rt.state.song.doc().tracks().len(), count);
    assert_eq!(rt.state.song.ctl.document_revision(), revision);
    let editor = rt.state.forge.editor.as_ref().unwrap();
    assert!(editor.dirty() && editor.current(&rt.state));

    let mut clean = runtime(&source)?;
    open_playable(&mut clean);
    clean.state.apply_action("track-add");
    assert_eq!(clean.state.song.doc().tracks().len(), count + 1);
    assert_eq!(clean.state.track, count);
    assert!(clean.state.forge.editor.is_none() && clean.state.forge.picker.is_none());
    Ok(())
}

/// The milestone chain: select a Forge track, open the playable surface,
/// edit bound state, audition, Cancel without document history, Apply as one
/// undoable operation, Undo and Redo, save and reopen with the sound intact.
#[test]
fn instrument_modes_preserve_the_edited_draft_and_history() -> anyhow::Result<()> {
    let (_cleanup, source) = forge_project("modes", &[rizz_dsp::forge::presets::ALL[0].name])?;
    let mut rt = runtime(&source)?;
    open_playable(&mut rt);
    let revision = rt.state.song.ctl.document_revision();
    key(&mut rt, rune::Key::Up);
    let value = cutoff_wire(&rt);
    let target = rt.state.forge.editor.as_ref().unwrap().draft.target();
    for (mode, visible) in [
        ("instrument-shape", "forge-shape-env1-trace"),
        ("instrument-design", "forge-sound-page"),
        ("instrument-play", "forge-play-filter1.cutoff"),
    ] {
        assert!(rt.find(mode).is_some(), "{mode}");
        rt.click(mode);
        rt.frame(0.016);
        let editor = rt.state.forge.editor.as_ref().unwrap();
        assert!(editor.dirty() && editor.draft.target() == target);
        assert_eq!(rt.state.song.ctl.document_revision(), revision);
        assert_eq!(cutoff_wire(&rt), value);
        assert!(rt.find(visible).is_some(), "{visible}");
    }
    Ok(())
}

#[test]
fn playable_instrument_milestone_chain() -> anyhow::Result<()> {
    let preset = rizz_dsp::forge::presets::ALL[0].name;
    let (_cleanup, source) = forge_project("chain", &[preset])?;
    let baseline_bytes = fs::read(&source)?;
    let mut rt = runtime(&source)?;

    // 1–2. Select the real Forge instrument track and open the interactive
    // surface through the pedal's Play press.
    assert_eq!(rt.state.track, 0);
    open_playable(&mut rt);

    // Fresh factory presets show no Modified marker: the oracle comparison
    // must hold exactly for an untouched preset.
    assert!(
        rt.find("forge-play-modified").is_none(),
        "untouched factory preset must not read as modified"
    );

    // 3. Edit the bound instrument state: focus the osc1.pos knob and step it.
    let original_patch = rt.state.song.doc().tracks()[0]
        .native_instrument()
        .expect("forge instrument")
        .patch_json
        .clone();
    let original_pos = patch_scalar(&original_patch, "filter1.cutoff");
    key(&mut rt, rune::Key::Up);
    key(&mut rt, rune::Key::Up);
    let editor = rt.state.forge.editor.as_ref().expect("session open");
    assert!(editor.draft.dirty(), "knob steps must dirty the draft");
    let draft_pos = editor.draft.patch()["set"].get("filter1.cutoff").cloned();
    assert_ne!(
        draft_pos, original_pos,
        "draft filter1.cutoff did not move: {draft_pos:?} vs {original_pos:?}"
    );

    // The document itself is untouched while the draft is being edited.
    assert_eq!(
        rt.state.song.doc().tracks()[0]
            .native_instrument()
            .unwrap()
            .patch_json,
        original_patch,
        "draft edits must not touch the document"
    );

    // Modified-state feedback appears once the draft diverges from the preset.
    rt.frame(0.016);
    assert!(
        rt.find("forge-play-modified").is_some(),
        "edited draft must read as modified"
    );

    // 4. Audition rides the session: shared behavior is enabled-by-default
    // so musicians hear edits immediately, and the toggle round-trips.
    // (Rendering is environmental; the lifecycle contract under test is the
    // mirrored draft preview worker.)
    assert!(
        rt.state.forge.editor.as_ref().unwrap().audition.enabled(),
        "shared behavior: audition is live from the moment the session opens"
    );
    rt.click("forge-audition");
    rt.frame(0.016);
    assert!(
        !rt.state.forge.editor.as_ref().unwrap().audition.enabled(),
        "audition toggle did not switch off"
    );
    rt.click("forge-audition");
    rt.frame(0.016);
    assert!(
        rt.state.forge.editor.as_ref().unwrap().audition.enabled(),
        "audition toggle did not switch back on"
    );

    // 5. Cancel: no document mutation, no history entry, session closed.
    let undo_len_before = rt.state.song.ctl.undo_stack().undo_len();
    rt.click("forge-cancel");
    rt.frame(0.016);
    assert!(
        rt.state.forge.editor.is_none(),
        "cancel must close the session"
    );
    assert!(
        !rt.state.forge.playable,
        "playable mode must clear with the session"
    );
    assert_eq!(
        rt.state.song.doc().tracks()[0]
            .native_instrument()
            .unwrap()
            .patch_json,
        original_patch,
        "Cancel mutated the document"
    );
    assert_eq!(
        rt.state.song.ctl.undo_stack().undo_len(),
        undo_len_before,
        "Cancel created document history"
    );

    // 6. Apply: reopen, make the same edit, commit as one undoable operation.
    open_playable(&mut rt);
    key(&mut rt, rune::Key::Up);
    key(&mut rt, rune::Key::Up);
    let applied_draft_pos = rt.state.forge.editor.as_ref().unwrap().draft.patch()["set"]
        .get("filter1.cutoff")
        .cloned();
    assert!(applied_draft_pos.is_some());
    let undo_len_before_apply = rt.state.song.ctl.undo_stack().undo_len();
    rt.click("forge-apply");
    rt.frame(0.016);
    await_deadline(&mut rt, "verified print", |s| {
        !s.song.ctl.forge_edit_active() && s.forge.editor.is_none()
    });
    let applied_patch = rt.state.song.doc().tracks()[0]
        .native_instrument()
        .unwrap()
        .patch_json
        .clone();
    assert_ne!(
        applied_patch, original_patch,
        "Apply did not change the document patch"
    );
    assert_eq!(
        patch_scalar(&applied_patch, "filter1.cutoff"),
        applied_draft_pos,
        "applied patch must carry the exact drafted value"
    );
    assert_eq!(
        rt.state.song.ctl.undo_stack().undo_len(),
        undo_len_before_apply + 1,
        "Apply must be exactly one undoable operation"
    );

    // 7. Undo restores the original sound; Redo restores the applied sound.
    assert!(rt.state.song.ctl.undo()?);
    assert_eq!(
        rt.state.song.doc().tracks()[0]
            .native_instrument()
            .unwrap()
            .patch_json,
        original_patch,
        "Undo did not restore the original patch"
    );
    assert!(rt.state.song.ctl.redo()?);
    assert_eq!(
        rt.state.song.doc().tracks()[0]
            .native_instrument()
            .unwrap()
            .patch_json,
        applied_patch,
        "Redo did not restore the applied patch"
    );

    // 8. Save and reopen: the intended sound survives the round trip. File →
    // Save is the in-place session save a musician's Ctrl+S dispatches to.
    rt.click("menu-file");
    rt.frame(0.016);
    rt.click("menu-save");
    crate::session::settle_save(&mut rt);
    rt.frame(0.1);
    assert!(
        !rt.state.song.ctl.undo_stack().is_dirty(),
        "in-place save must clear the dirty state"
    );
    drop(rt);
    let reopened = Score::load(&source, true)?;
    assert_eq!(
        reopened.doc().tracks()[0]
            .native_instrument()
            .unwrap()
            .patch_json,
        applied_patch,
        "reopened project lost the applied sound"
    );
    // Reopening in the surface shows the preset state honestly: the applied
    // patch still diverges from the factory preset, so Modified must return.
    let mut rt2 = runtime(&source)?;
    open_playable(&mut rt2);
    rt2.frame(0.016);
    assert!(
        rt2.find("forge-play-modified").is_some(),
        "reopened modified preset lost its Modified marker"
    );
    drop(rt2);

    // The fixture bytes themselves were only ever written through the save
    // path; the baseline comparison is against the pre-session save.
    assert_ne!(
        fs::read(&source)?,
        baseline_bytes,
        "the applied sound must be persisted, not just held in memory"
    );
    Ok(())
}

/// Two-track isolation: an edit applied on one lane must never leak into the
/// other lane's patch, print or slot identity.
#[test]
fn playable_two_track_isolation() -> anyhow::Result<()> {
    let first = rizz_dsp::forge::presets::ALL[0].name;
    let second = rizz_dsp::forge::presets::ALL[1].name;
    let (_cleanup, source) = forge_project("isolation", &[first, second])?;
    let mut rt = runtime(&source)?;

    let untouched = rt.state.song.doc().tracks()[1]
        .native_instrument()
        .expect("second forge instrument")
        .patch_json
        .clone();
    let second_slot = rt.state.song.doc().tracks()[1]
        .native_instrument()
        .unwrap()
        .id;

    // Edit and apply on track 0 only.
    open_playable(&mut rt);
    key(&mut rt, rune::Key::Up);
    rt.click("forge-play-preset-next");
    rt.frame(0.016);
    rt.click("forge-apply");
    await_deadline(&mut rt, "verified print", |s| {
        !s.song.ctl.forge_edit_active() && s.forge.editor.is_none()
    });

    let track1 = rt.state.song.doc().tracks()[1]
        .native_instrument()
        .unwrap()
        .clone();
    assert_eq!(
        track1.patch_json, untouched,
        "applying on track 0 leaked into track 1's patch"
    );
    assert_eq!(
        track1.id, second_slot,
        "applying on track 0 rebound track 1's slot identity"
    );
    Ok(())
}

/// Preset stepping is an ordinary draft edit: it updates the audible draft,
/// carries the modified state honestly, and Cancel restores the document.
#[test]
fn playable_preset_stepping_and_cancel_restore() -> anyhow::Result<()> {
    let preset = rizz_dsp::forge::presets::ALL[0].name;
    let (_cleanup, source) = forge_project("presets", &[preset])?;
    let mut rt = runtime(&source)?;
    open_playable(&mut rt);

    let original_patch = rt.state.song.doc().tracks()[0]
        .native_instrument()
        .unwrap()
        .patch_json
        .clone();

    rt.click("forge-play-preset-next");
    rt.frame(0.016);
    let editor = rt.state.forge.editor.as_ref().unwrap();
    let stepped = editor.draft.name().to_owned();
    assert_ne!(
        stepped, preset,
        "preset step did not change the draft preset"
    );
    assert!(editor.draft.dirty());
    // A freshly stepped preset matches its own factory expansion, so the
    // Modified marker must clear even though the draft differs from the
    // document.
    assert!(
        rt.find("forge-play-modified").is_none(),
        "untouched stepped preset must not read as modified"
    );

    // A scalar edit on top of the stepped preset brings Modified back. End
    // moves the ring cursor to the last control (glide.time) regardless of
    // where the preset click left it; the step direction follows the current
    // position so the edit can never clamp into a no-op.
    key(&mut rt, rune::Key::End);
    let pos = rt
        .state
        .forge
        .editor
        .as_ref()
        .unwrap()
        .draft
        .value("glide.time")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.5);
    key(
        &mut rt,
        if pos < 0.5 {
            rune::Key::Up
        } else {
            rune::Key::Down
        },
    );
    rt.frame(0.016);
    assert!(rt.find("forge-play-modified").is_some());

    // Cancel restores everything: document patch and history untouched.
    rt.click("forge-cancel");
    rt.frame(0.016);
    assert_eq!(
        rt.state.song.doc().tracks()[0]
            .native_instrument()
            .unwrap()
            .patch_json,
        original_patch
    );
    Ok(())
}

/// Stale-session rejection: the arrangement moves underneath an open
/// session — the musician edits something else — and the surface must refuse
/// to write a draft that no longer describes the live document, while still
/// offering a clean cancel.
#[test]
fn playable_stale_session_rejects_writes() -> anyhow::Result<()> {
    let preset = rizz_dsp::forge::presets::ALL[0].name;
    let (_cleanup, source) = forge_project("stale", &[preset])?;
    let mut rt = runtime(&source)?;
    open_playable(&mut rt);

    // Pre-stale baseline: the writable path answers keyboard input.
    key(&mut rt, rune::Key::Up);
    let draft_pos = rt.state.forge.editor.as_ref().unwrap().draft.patch()["set"]
        .get("filter1.cutoff")
        .cloned();
    assert!(draft_pos.is_some(), "pre-stale write must land");

    // The arrangement moves on: an ordinary document edit lands outside the
    // session, replacing the immutable document the session is bound to.
    let track = rt.state.song.doc().tracks()[0].id();
    rt.state.run(|c| {
        c.rename_track(track, "Moved on")?;
        Ok(())
    });
    rt.invalidate();
    rt.frame(0.016);
    rt.frame(0.016);

    // The musician sees the staleness rather than a silently dead surface.
    assert!(
        rt.find("forge-play-stale").is_some(),
        "stale session must read as source-changed"
    );

    // Keyboard writes no longer reach the draft.
    let before = rt
        .state
        .forge
        .editor
        .as_ref()
        .unwrap()
        .draft
        .patch()
        .clone();
    key(&mut rt, rune::Key::Up);
    key(&mut rt, rune::Key::Up);
    let after = rt
        .state
        .forge
        .editor
        .as_ref()
        .unwrap()
        .draft
        .patch()
        .clone();
    assert_eq!(before, after, "stale session accepted a knob write");

    // Apply is disabled: it can never commit a draft against the wrong
    // document as a false undoable operation.
    let apply = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("forge-apply"))
        .expect("apply button present");
    assert!(apply.disabled, "stale session must disable Apply");

    // Cancel remains the honest exit: it discards the draft and closes.
    rt.click("forge-cancel");
    rt.frame(0.016);
    assert!(rt.state.forge.editor.is_none(), "stale cancel must close");
    Ok(())
}

/// Deep-edit handoff: the musician outgrows the performance surface and
/// opens the full patch editor — the same session, the same draft, every
/// edit intact, and Apply from the deep editor still lands as exactly one
/// undoable operation.
#[test]
fn playable_deep_edit_handoff() -> anyhow::Result<()> {
    let preset = rizz_dsp::forge::presets::ALL[0].name;
    let (_cleanup, source) = forge_project("handoff", &[preset])?;
    let mut rt = runtime(&source)?;
    open_playable(&mut rt);

    key(&mut rt, rune::Key::Up);
    let edited = rt
        .state
        .forge
        .editor
        .as_ref()
        .unwrap()
        .draft
        .patch()
        .clone();

    rt.click("forge-play-deep");
    rt.frame(0.016);

    // The session crosses over whole: same draft state, no new session, and
    // the deep editor's own landmarks render instead.
    assert!(
        rt.state.forge.editor.is_some(),
        "handoff must not close the session"
    );
    assert!(
        !rt.state.forge.playable,
        "deep editor is not the playable view"
    );
    assert_eq!(
        rt.state.forge.editor.as_ref().unwrap().draft.patch(),
        &edited,
        "handoff must carry the draft exactly"
    );
    assert!(
        rt.find("forge-tab-Sound").is_some(),
        "deep editor surface did not take over"
    );

    // Apply from the deep side is still the same single undoable operation.
    let undo_len = rt.state.song.ctl.undo_stack().undo_len();
    rt.click("forge-apply");
    await_deadline(&mut rt, "deep-side apply conversion", |s| {
        s.forge.editor.is_none() && !s.song.ctl.forge_edit_active()
    });
    rt.frame(0.016);
    assert_eq!(
        rt.state.song.ctl.undo_stack().undo_len(),
        undo_len + 1,
        "deep-side apply must be exactly one undoable operation"
    );
    let printed = rt.state.song.doc().tracks()[0]
        .native_instrument()
        .unwrap()
        .patch_json
        .clone();
    assert_eq!(
        patch_scalar(&printed, "filter1.cutoff"),
        patch_scalar(&serde_json::to_string(&edited)?, "filter1.cutoff"),
        "the printed patch must be the edited draft"
    );
    Ok(())
}

/// Exact entry on the performance surface: click the knob, type a value,
/// commit with Enter — the canonical parse writes the draft through the same
/// path as the deep editor.
#[test]
fn playable_exact_entry() -> anyhow::Result<()> {
    let preset = rizz_dsp::forge::presets::ALL[0].name;
    let (_cleanup, source) = forge_project("entry", &[preset])?;
    let mut rt = runtime(&source)?;
    open_playable(&mut rt);

    // Exercise direct focus on the full Devices page, independently of the
    // docked ring's Enter activation.
    rt.state.switch(crate::Page::Devices);
    for _ in 0..3 {
        rt.frame(0.03);
    }

    rt.click("forge-play-filter1.cutoff");
    rt.frame(0.016);
    let enter = rune::KeyEvent::from(rune::Key::Enter);
    rt.key(enter.clone());
    rt.key_up(enter);
    rt.frame(0.016);
    assert!(
        rt.find("forge-entry-filter1.cutoff").is_some(),
        "Enter on the knob must open exact entry"
    );
    let typed = rune::KeyEvent::from(rune::Key::Text("995".into()));
    rt.key(typed.clone());
    rt.key_up(typed);
    rt.frame(0.016);
    let commit = rune::KeyEvent::from(rune::Key::Enter);
    rt.key(commit.clone());
    rt.key_up(commit);
    rt.frame(0.016);
    assert!(
        rt.find("forge-entry-filter1.cutoff").is_none(),
        "a committed entry closes"
    );
    // The musician-facing oracle: the readout presents the canonical physical
    // rendering of what was typed, and the draft is dirty for Apply.
    rt.frame(0.016);
    let readout = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("forge-play-readout-filter1.cutoff"))
        .and_then(|e| e.text.or(e.label))
        .unwrap_or_default();
    assert!(
        readout.contains("995"),
        "readout must present the typed value, got {readout:?}"
    );
    assert!(rt.state.forge.editor.as_ref().unwrap().draft.dirty());
    Ok(())
}

/// WI-RETRYFOCUS-104: rejection must not send the next space to transport.
#[test]
fn playable_retry_keeps_focus_and_never_leaks_to_transport() -> anyhow::Result<()> {
    let preset = rizz_dsp::forge::presets::ALL[0].name;
    let (_cleanup, source) = forge_project("retryfocus", &[preset])?;
    let mut rt = runtime(&source)?;
    open_playable(&mut rt);
    rt.state.switch(crate::Page::Devices);
    for _ in 0..3 {
        rt.frame(0.03);
    }
    let entry = "forge-entry-filter1.cutoff";
    rt.click("forge-play-filter1.cutoff");
    rt.frame(0.016);
    key(&mut rt, rune::Key::Enter);
    rt.frame(0.016);
    assert!(rt.find(entry).is_some());
    key(&mut rt, rune::Key::Text("1.2 s".into()));
    key(&mut rt, rune::Key::Enter);
    rt.frame(0.016);
    assert!(rt.find(entry).is_some());
    assert!(!rt.state.notice.is_empty());
    assert_eq!(rt.presented_focus_key(), Some(entry));
    assert!(!rt.state.playing);
    for _ in 0..5 {
        key(&mut rt, rune::Key::Backspace);
    }
    for ch in ["1.5", " ", "kHz"] {
        key(&mut rt, rune::Key::Text(ch.into()));
        assert!(!rt.state.playing, "transport started during correction");
    }
    assert_eq!(
        rt.state.forge.controls.entry.as_ref().unwrap().1.text,
        "1.5 kHz"
    );
    key(&mut rt, rune::Key::Enter);
    rt.frame(0.016);
    assert!(rt.find(entry).is_none());
    assert!(rt.state.forge.editor.as_ref().unwrap().draft.dirty());

    rt.click("forge-play-filter1.cutoff");
    rt.frame(0.016);
    key(&mut rt, rune::Key::Enter);
    rt.frame(0.016);
    key(&mut rt, rune::Key::Text("9".into()));
    assert!(rt.state.forge.controls.entry.is_some());
    rt.click("forge-play-osc1.level");
    rt.frame(0.016);
    assert!(rt.state.forge.controls.entry.is_none());
    assert!(rt.find(entry).is_none());
    Ok(())
}

/// The docked ring's keyboard model: Left/Right choose the control, Up/Down
/// adjust the chosen one — the composite surface is one keyboard stop.
#[test]
fn playable_ring_navigation() -> anyhow::Result<()> {
    let preset = rizz_dsp::forge::presets::ALL[0].name;
    let (_cleanup, source) = forge_project("ring", &[preset])?;
    let mut rt = runtime(&source)?;
    open_playable(&mut rt);

    // The initial selection is the first control; Right moves to the second.
    let before = rt
        .state
        .forge
        .editor
        .as_ref()
        .unwrap()
        .draft
        .patch()
        .clone();
    key(&mut rt, rune::Key::Right);
    key(&mut rt, rune::Key::Up);
    let after = rt
        .state
        .forge
        .editor
        .as_ref()
        .unwrap()
        .draft
        .patch()
        .clone();
    let first_moved = patch_scalar(&serde_json::to_string(&before)?, "filter1.cutoff")
        != patch_scalar(&serde_json::to_string(&after)?, "filter1.cutoff");
    let second_moved = patch_scalar(&serde_json::to_string(&before)?, "filter2.cutoff")
        != patch_scalar(&serde_json::to_string(&after)?, "filter2.cutoff");
    assert!(
        !first_moved && second_moved,
        "Right then Up must adjust the second control only: first_moved={first_moved} second_moved={second_moved}"
    );
    Ok(())
}

/// Audition renders through the playable session: a settled edit queues a
/// speculative render against the genuine clip score and the worker finishes
/// it — the lifecycle contract behind "audition changes" (playback itself is
/// environmental and not asserted here).
#[test]
fn playable_audition_renders_settled_edits() -> anyhow::Result<()> {
    let preset = rizz_dsp::forge::presets::ALL[0].name;
    let (_cleanup, source) = forge_project("audition", &[preset])?;
    let mut rt = runtime(&source)?;
    open_playable(&mut rt);

    key(&mut rt, rune::Key::Up);
    assert!(rt.state.forge.editor.as_ref().unwrap().draft.dirty());

    // Settle and render are wall-clock; pump frames while real time passes.
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        rt.frame(0.016);
        let done = rt
            .state
            .forge
            .editor
            .as_ref()
            .is_some_and(|e| e.audition.generation >= 1 && e.audition.in_flight == 0);
        if done || Instant::now() > deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    let e = rt.state.forge.editor.as_ref().unwrap();
    assert!(
        e.audition.generation >= 1,
        "a settled edit must queue a speculative render"
    );
    assert_eq!(e.audition.in_flight, 0, "the render completed");
    assert!(
        e.audition.status().is_none(),
        "the render finished clean: {:?}",
        e.audition.status()
    );
    Ok(())
}

/// WI-TRACK-02 alternation: draft sessions cycle between two distinct lanes
/// during preparation. Every session binds its own lane with its own preset
/// identity, every cancel is clean, and no sibling's content or history ever
/// changes.
#[test]
fn playable_two_track_alternation() -> anyhow::Result<()> {
    let first = rizz_dsp::forge::presets::ALL[0].name;
    let second = rizz_dsp::forge::presets::ALL[1].name;
    let (_cleanup, source) = forge_project("alternate", &[first, second])?;
    let mut rt = runtime(&source)?;
    let track_ids: Vec<_> = rt
        .state
        .song
        .doc()
        .tracks()
        .iter()
        .map(|t| t.id())
        .collect();
    let pristine: Vec<String> = rt
        .state
        .song
        .doc()
        .tracks()
        .iter()
        .map(|t| t.native_instrument().unwrap().patch_json.clone())
        .collect();
    let undo_len = rt.state.song.ctl.undo_stack().undo_len();

    for round in 0..2 {
        for (lane, track_id) in track_ids.iter().enumerate() {
            rt.state.track = lane;
            open_playable(&mut rt);
            let editor = rt.state.forge.editor.as_ref().unwrap();
            assert_eq!(
                editor.draft.target().track,
                *track_id,
                "round {round} lane {lane}: session bound the wrong track"
            );
            let expected = if lane == 0 { first } else { second };
            assert_eq!(
                editor.draft.name(),
                expected,
                "round {round} lane {lane}: session carries the wrong preset identity"
            );
            key(&mut rt, rune::Key::Up);
            rt.click("forge-cancel");
            rt.frame(0.016);
            assert!(rt.state.forge.editor.is_none());
        }
    }

    let after: Vec<String> = rt
        .state
        .song
        .doc()
        .tracks()
        .iter()
        .map(|t| t.native_instrument().unwrap().patch_json.clone())
        .collect();
    assert_eq!(
        after, pristine,
        "alternating cancel-only sessions mutated a lane"
    );
    assert_eq!(
        rt.state.song.ctl.undo_stack().undo_len(),
        undo_len,
        "alternation created document history"
    );
    Ok(())
}

/// WI-TRACK-02 rebind: the instrument is rebound underneath an open session.
/// The session turns visibly stale, audition playback ceases (no stale
/// play), writes and Apply are rejected (no wrong-slot edit), cancel still
/// exits cleanly, and reopening binds the new identity.
#[test]
fn playable_rebind_invalidation() -> anyhow::Result<()> {
    let preset = rizz_dsp::forge::presets::ALL[0].name;
    let other = rizz_dsp::forge::presets::ALL[1].name;
    let (_cleanup, source) = forge_project("rebind", &[preset, preset])?;
    let mut rt = runtime(&source)?;
    let sibling_patch = rt.state.song.doc().tracks()[1]
        .native_instrument()
        .unwrap()
        .patch_json
        .clone();
    let sibling_slot = rt.state.song.doc().tracks()[1]
        .native_instrument()
        .unwrap()
        .id;
    open_playable(&mut rt);

    key(&mut rt, rune::Key::Up);
    assert!(rt.state.forge.editor.as_ref().unwrap().audition.enabled());

    // The lane is rebound by an external conversion while the session is open.
    let track = rt.state.song.doc().tracks()[0].id();
    rt.update(|s, _tx| {
        s.run(|c| {
            c.start_forge_edit(
                track,
                ForgeEdit::ApplyPreset {
                    preset: other.into(),
                },
            )?;
            Ok(())
        });
    });
    await_deadline(&mut rt, "rebind conversion", |s| {
        !s.song.ctl.forge_edit_active()
    });
    rt.frame(0.016);
    rt.frame(0.016);

    assert!(
        rt.find("forge-play-stale").is_some(),
        "rebind must present the session as source-changed"
    );
    assert!(
        !rt.state.forge.editor.as_ref().unwrap().audition.enabled(),
        "stale play: audition kept running after the rebind"
    );
    let before = rt
        .state
        .forge
        .editor
        .as_ref()
        .unwrap()
        .draft
        .patch()
        .clone();
    key(&mut rt, rune::Key::Up);
    let after = rt
        .state
        .forge
        .editor
        .as_ref()
        .unwrap()
        .draft
        .patch()
        .clone();
    assert_eq!(
        before, after,
        "wrong-slot edit: stale session accepted a write"
    );
    let apply = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("forge-apply"))
        .expect("apply button present");
    assert!(apply.disabled, "wrong-slot edit: stale Apply still armed");

    let track1 = rt.state.song.doc().tracks()[1]
        .native_instrument()
        .unwrap()
        .clone();
    assert_eq!(
        track1.patch_json, sibling_patch,
        "rebinding lane 0 rewrote the sibling lane's patch"
    );
    assert_eq!(
        track1.id, sibling_slot,
        "rebinding lane 0 rebound the sibling lane's slot identity"
    );

    rt.click("forge-cancel");
    rt.frame(0.016);
    assert!(rt.state.forge.editor.is_none());

    // Reopening binds the rebound identity, not the ghost of the old one.
    open_playable(&mut rt);
    assert_eq!(
        rt.state.forge.editor.as_ref().unwrap().draft.name(),
        other,
        "reopened session must bind the rebound preset"
    );
    rt.click("forge-cancel");
    rt.frame(0.016);
    Ok(())
}

/// WI-TRACK-02 removal-class invalidation: the musician flips the lane
/// from LIVE to PRINT underneath an open session — the editable Forge
/// source is gone. Same contract as rebind: visible staleness, no stale
/// play, no wrong-slot edit, sibling untouched, cancel exits cleanly.
#[test]
fn playable_disable_invalidation() -> anyhow::Result<()> {
    let first = rizz_dsp::forge::presets::ALL[0].name;
    let second = rizz_dsp::forge::presets::ALL[1].name;
    let (_cleanup, source) = forge_project("disable", &[first, second])?;
    let mut rt = runtime(&source)?;
    let sibling_patch = rt.state.song.doc().tracks()[1]
        .native_instrument()
        .unwrap()
        .patch_json
        .clone();
    let sibling_slot = rt.state.song.doc().tracks()[1]
        .native_instrument()
        .unwrap()
        .id;
    open_playable(&mut rt);
    key(&mut rt, rune::Key::Up);
    assert!(rt.state.forge.editor.as_ref().unwrap().audition.enabled());

    // The lane's LIVE/PRINT switch drives this same controller operation
    // from the pedal; the pedal strip is not mounted while the docked
    // surface is open, so the test injects the gesture inside the update
    // pipeline — the harness-correct form of an external mutation, exactly
    // as the switch's own event handler runs it.
    let lane = rt.state.song.doc().tracks()[0].id();
    rt.update(|s, _tx| {
        s.run(|c| c.set_forge_enabled(lane, false));
    });
    rt.frame(0.016);
    rt.frame(0.016);

    assert!(
        rt.find("forge-play-stale").is_some(),
        "disable must present the session as source-changed"
    );
    assert!(
        !rt.state.forge.editor.as_ref().unwrap().audition.enabled(),
        "stale play: audition kept running after the lane went to print"
    );
    let before = rt
        .state
        .forge
        .editor
        .as_ref()
        .unwrap()
        .draft
        .patch()
        .clone();
    key(&mut rt, rune::Key::Up);
    let after = rt
        .state
        .forge
        .editor
        .as_ref()
        .unwrap()
        .draft
        .patch()
        .clone();
    assert_eq!(
        before, after,
        "wrong-slot edit: disabled lane accepted a write"
    );
    let apply = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("forge-apply"))
        .expect("apply button present");
    assert!(apply.disabled, "wrong-slot edit: stale Apply still armed");

    let track1 = rt.state.song.doc().tracks()[1]
        .native_instrument()
        .unwrap()
        .clone();
    assert_eq!(
        track1.patch_json, sibling_patch,
        "disabling lane 0 rewrote the sibling lane's patch"
    );
    assert_eq!(
        track1.id, sibling_slot,
        "disabling lane 0 rebound the sibling lane's slot identity"
    );

    rt.click("forge-cancel");
    rt.frame(0.016);
    assert!(
        rt.state.forge.editor.is_none(),
        "cancel must close a disabled session"
    );
    Ok(())
}

fn key_shift(rt: &mut Runtime<Studio>, key: rune::Key) {
    let event = rune::KeyEvent {
        key,
        mods: rune::Mods {
            shift: true,
            ..Default::default()
        },
    };
    rt.key(event.clone());
    rt.key_up(event);
    rt.frame(0.016);
}

/// WI-PICKER-12 core milestone: a real track, search, arrow previews, and
/// session Cancel leaving neither an edit nor history behind — no matter
/// how many rows were previewed.
#[test]
fn playable_picker_search_preview_cancel() -> anyhow::Result<()> {
    let preset = rizz_dsp::forge::presets::ALL[0].name;
    let (_cleanup, source) = forge_project("pickcancel", &[preset])?;
    let mut rt = runtime(&source)?;
    open_playable(&mut rt);
    let original_patch = rt.state.song.doc().tracks()[0]
        .native_instrument()
        .unwrap()
        .patch_json
        .clone();
    let undo_len = rt.state.song.ctl.undo_stack().undo_len();
    let original_name = rt
        .state
        .forge
        .editor
        .as_ref()
        .unwrap()
        .draft
        .name()
        .to_owned();

    rt.click("forge-play-browse");
    rt.frame(0.016);
    assert!(
        rt.find("forge-picker-search").is_some(),
        "picker did not open"
    );

    // Typing filters the list through the shared machine: "deep" matches
    // exactly the one factory preset with that token.
    key(&mut rt, rune::Key::Text("deep".into()));
    rt.frame(0.016);
    assert!(
        rt.find("forge-picker-row-0").is_some(),
        "query killed every factory row"
    );
    assert!(
        rt.find("forge-picker-row-1").is_none(),
        "loose query matched more than the deep preset"
    );

    // Clearing restores the full library and the cursor to the current
    // sound, without touching the draft.
    rt.click("forge-picker-clear");
    rt.frame(0.016);
    assert!(
        rt.find("forge-picker-row-1").is_some(),
        "clearing the query did not restore the full library"
    );
    assert_eq!(
        rt.state.forge.editor.as_ref().unwrap().draft.name(),
        original_name,
        "clearing search is navigation, not selection"
    );

    // Arrows preview into the audible draft: each press is an ordinary
    // draft edit and the draft name follows the cursor row.
    key(&mut rt, rune::Key::Down);
    let first = rt
        .state
        .forge
        .editor
        .as_ref()
        .unwrap()
        .draft
        .name()
        .to_owned();
    assert_ne!(
        first, original_name,
        "arrow preview did not reach the draft"
    );
    key(&mut rt, rune::Key::Down);
    let second = rt
        .state
        .forge
        .editor
        .as_ref()
        .unwrap()
        .draft
        .name()
        .to_owned();
    assert_ne!(second, first, "second arrow did not advance the preview");
    key(&mut rt, rune::Key::Up);
    assert_eq!(
        rt.state.forge.editor.as_ref().unwrap().draft.name(),
        first,
        "reverse arrow did not wrap back to the first preview"
    );

    // Escape egresses; cancel then restores the document exactly.
    key(&mut rt, rune::Key::Escape);
    rt.frame(0.016);
    assert!(
        rt.find("forge-picker").is_none(),
        "Escape did not close the picker"
    );
    let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
    assert_eq!(draft.name(), original_name);
    assert!(
        !draft.dirty(),
        "abandoned preview must not leave Apply armed"
    );
    rt.click("forge-cancel");
    rt.frame(0.016);
    assert!(rt.state.forge.editor.is_none());
    assert_eq!(
        rt.state.song.doc().tracks()[0]
            .native_instrument()
            .unwrap()
            .patch_json,
        original_patch,
        "cancel after previews mutated the document"
    );
    assert_eq!(
        rt.state.song.ctl.undo_stack().undo_len(),
        undo_len,
        "previews created document history"
    );
    Ok(())
}

/// WI-PICKER-12 activation path: row activation through Enter applies once,
/// undo/redo straddle exactly one edit, and save/reopen restores the chosen
/// sound.
#[test]
fn playable_picker_apply_undo_reopen() -> anyhow::Result<()> {
    let preset = rizz_dsp::forge::presets::ALL[0].name;
    let (_cleanup, source) = forge_project("pickapply", &[preset])?;
    let mut rt = runtime(&source)?;
    open_playable(&mut rt);
    let original_patch = rt.state.song.doc().tracks()[0]
        .native_instrument()
        .unwrap()
        .patch_json
        .clone();
    let undo_len = rt.state.song.ctl.undo_stack().undo_len();

    rt.click("forge-play-browse");
    rt.frame(0.016);
    key(&mut rt, rune::Key::Text("deep".into()));
    key(&mut rt, rune::Key::Down);
    let previewed = rt
        .state
        .forge
        .editor
        .as_ref()
        .unwrap()
        .draft
        .name()
        .to_owned();
    // Enter on the cursor row is explicit activation: the picker closes even
    // though the query still holds text, and the query machine resets.
    key(&mut rt, rune::Key::Enter);
    rt.frame(0.016);
    assert!(
        rt.find("forge-picker").is_none(),
        "successful row activation did not close the picker"
    );
    assert_eq!(
        rt.state.forge.editor.as_ref().unwrap().draft.name(),
        previewed,
        "activation changed the already-previewed sound"
    );

    rt.click("forge-apply");
    await_deadline(&mut rt, "verified print", |s| {
        !s.song.ctl.forge_edit_active() && s.forge.editor.is_none()
    });
    assert_eq!(
        rt.state.song.ctl.undo_stack().undo_len(),
        undo_len + 1,
        "Apply did not land as exactly one undoable edit"
    );
    let applied_patch = rt.state.song.doc().tracks()[0]
        .native_instrument()
        .unwrap()
        .patch_json
        .clone();
    assert_ne!(applied_patch, original_patch);

    assert!(rt.state.song.ctl.undo()?);
    rt.frame(0.016);
    assert_eq!(
        rt.state.song.doc().tracks()[0]
            .native_instrument()
            .unwrap()
            .patch_json,
        original_patch,
        "undo did not restore the pre-apply sound"
    );
    assert!(rt.state.song.ctl.redo()?);
    rt.frame(0.016);
    assert_eq!(
        rt.state.song.doc().tracks()[0]
            .native_instrument()
            .unwrap()
            .patch_json,
        applied_patch,
        "redo did not restore the applied sound"
    );

    // Save and reopen: the chosen sound survives the round trip, verified
    // through the same in-place save and Score::load oracle as the
    // milestone chain.
    rt.click("menu-file");
    rt.frame(0.016);
    rt.click("menu-save");
    crate::session::settle_save(&mut rt);
    rt.frame(0.1);
    assert!(
        !rt.state.song.ctl.undo_stack().is_dirty(),
        "in-place save must clear the dirty state"
    );
    drop(rt);
    let reopened = Score::load(&source, true)?;
    assert_eq!(
        reopened.doc().tracks()[0]
            .native_instrument()
            .expect("forge instrument after reopen")
            .patch_json,
        applied_patch,
        "reopened project lost the picker-chosen sound"
    );
    Ok(())
}

/// WI-PICKER-12 keyboard contract: Enter without a cursor row is inert —
/// no preview, no replacement, no close — even when the query has text.
#[test]
fn playable_picker_enter_inert_without_cursor() -> anyhow::Result<()> {
    let preset = rizz_dsp::forge::presets::ALL[0].name;
    let (_cleanup, source) = forge_project("pickinert", &[preset])?;
    let mut rt = runtime(&source)?;
    open_playable(&mut rt);
    let original_name = rt
        .state
        .forge
        .editor
        .as_ref()
        .unwrap()
        .draft
        .name()
        .to_owned();
    let original_patch = rt
        .state
        .forge
        .editor
        .as_ref()
        .unwrap()
        .draft
        .patch()
        .clone();

    rt.click("forge-play-browse");
    rt.frame(0.016);
    key(&mut rt, rune::Key::Enter);
    rt.frame(0.016);
    let editor = rt.state.forge.editor.as_ref().unwrap();
    assert_eq!(
        editor.draft.name(),
        original_name,
        "inert Enter replaced the sound"
    );
    assert_eq!(
        editor.draft.patch(),
        &original_patch,
        "inert Enter mutated the draft"
    );
    assert!(
        rt.find("forge-picker").is_some(),
        "inert Enter closed the picker"
    );

    // Typing a query keeps Enter inert: any real query edit clears the
    // cursor, so there is still no row to activate.
    key(&mut rt, rune::Key::Text("wobble".into()));
    key(&mut rt, rune::Key::Enter);
    rt.frame(0.016);
    let editor = rt.state.forge.editor.as_ref().unwrap();
    assert_eq!(
        editor.draft.name(),
        original_name,
        "Enter after typing previewed a row"
    );
    assert!(
        rt.find("forge-picker").is_some(),
        "inert Enter closed the picker"
    );
    rt.click("forge-cancel");
    rt.frame(0.016);
    Ok(())
}

/// WI-PICKER-12 focus contract: preview focus follows the cursor only when
/// the cursor moves, reverse Tab is not trapped, and arrows after leaving
/// the picker do not overwrite edits.
#[test]
fn playable_picker_focus_contract() -> anyhow::Result<()> {
    let preset = rizz_dsp::forge::presets::ALL[0].name;
    let (_cleanup, source) = forge_project("pickfocus", &[preset])?;
    let mut rt = runtime(&source)?;
    open_playable(&mut rt);
    let draft = &mut rt.state.forge.editor.as_mut().unwrap().draft;
    draft.set_plain("osc1.pos", 0.615).unwrap();
    let before = draft.patch().clone();
    let last = draft.last_touched();
    rt.click("forge-play-browse");
    rt.frame(0.016);

    // Arrow previews move focus onto the cursor row.
    key(&mut rt, rune::Key::Down);
    let focused = rt
        .elements()
        .into_iter()
        .find(|e| e.focused)
        .and_then(|e| e.key.clone());
    assert_eq!(
        focused.as_deref(),
        Some("forge-picker-row-0"),
        "preview did not synchronize focus to the cursor row, got {focused:?}"
    );

    // Reverse Tab from the first row is not trapped: focus leaves the row.
    key_shift(&mut rt, rune::Key::Tab);
    let after_reverse = rt
        .elements()
        .into_iter()
        .find(|e| e.focused)
        .and_then(|e| e.key.clone());
    assert_ne!(
        after_reverse.as_deref(),
        Some("forge-picker-row-0"),
        "reverse Tab is trapped on the cursor row"
    );

    // The first reverse Tab lands on the search field, still inside the
    // overlay; the second leaves the picker entirely, and focus loss
    // cancels it without activation rather than trapping or lingering.
    key_shift(&mut rt, rune::Key::Tab);
    rt.frame(0.016);
    rt.frame(0.016);
    assert!(
        rt.find("forge-picker").is_none(),
        "focus leaving the picker did not cancel it"
    );
    let draft = &rt.state.forge.editor.as_ref().unwrap().draft;
    assert_eq!(draft.patch(), &before);
    assert_eq!(draft.last_touched(), last);

    // Escape egresses explicitly from inside: reopen, preview, Escape.
    rt.click("forge-play-browse");
    rt.frame(0.016);
    key(&mut rt, rune::Key::Down);
    key(&mut rt, rune::Key::Escape);
    rt.frame(0.016);
    assert!(
        rt.find("forge-picker").is_none(),
        "Escape inside the picker did not close it"
    );
    assert_eq!(
        rt.state.forge.editor.as_ref().unwrap().draft.patch(),
        &before
    );

    // Arrows afterwards belong to the surface again and must not overwrite
    // the previewed draft.
    let previewed = rt
        .state
        .forge
        .editor
        .as_ref()
        .unwrap()
        .draft
        .patch()
        .clone();
    key(&mut rt, rune::Key::Down);
    key(&mut rt, rune::Key::Up);
    assert_eq!(
        rt.state.forge.editor.as_ref().unwrap().draft.patch(),
        &previewed,
        "arrows outside the picker overwrote the draft"
    );
    rt.click("forge-cancel");
    rt.frame(0.016);
    Ok(())
}
