//! Workflow A. Only the blank document, headless window and chooser replies
//! are fixtures. All content and navigation come from mounted Studio input.
use crate::{Controller, Page, Score, Studio, menus, output, session, studio_input, typing, view};
use anyhow::{Result, ensure};
use rizzdaw_rune::controller::forge::{live_midi, patch_preset};
use rune::{AppSpec, Env, Key, KeyEvent, Runtime};
use std::{
    env, fs,
    path::Path,
    process::{Command, Stdio},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

#[test]
fn blank_to_four_bar_beat_reopen_and_export() -> Result<()> {
    // Browser preferences are read inside Studio::new, including on File → Open.
    // Isolate before either constructor, without changing the parent test process.
    const CHILD: &str = "RIZZ_TEST_BEAT_ROOT";
    const CASE: &str = "journey::beat::blank_to_four_bar_beat_reopen_and_export";
    if let Some(root) = env::var_os(CHILD) {
        let root = Path::new(&root);
        ensure!(env::current_dir()? == root && env::temp_dir() == root);
        ensure!(crate::link::AppPaths::local().local == root.join("RizzDAW-Rune"));
        ensure!(fs::read_dir(root)?.next().is_none());
        beat(root)?;
        fs::write(root.join("passed"), [])?;
        return Ok(());
    }
    let scratch = rizzdaw_cli::Staging::new(&env::temp_dir())?;
    let root = rizz_persist::paths::canonical_path(scratch.path())?;
    let mut child = Command::new(env::current_exe()?);
    for (key, _) in env::vars_os() {
        let name = key.to_string_lossy().to_ascii_uppercase();
        if name.starts_with("RIZZ_") || name.starts_with("RUNE_") {
            child.env_remove(key);
        }
    }
    let status = child
        .current_dir(&root)
        .args(["--exact", CASE, "--nocapture"])
        .stdout(Stdio::null())
        .env("RIZZ_AUDIO", "0")
        .env("RIZZ_TEST_HEADLESS", "1")
        .env("RUNE_CPU_FIRST", "only")
        .envs(
            [
                CHILD,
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
            .map(|key| (key, &root)),
        )
        .status()?;
    ensure!(
        status.success() && root.join("passed").is_file(),
        "{CASE} did not complete: {status}"
    );
    Ok(())
}

#[derive(Default)]
struct Actions {
    clicks: usize,
    forced: usize,
    transitions: Vec<(&'static str, &'static str, &'static str)>,
}

impl Actions {
    fn click(&mut self, rt: &mut Runtime<Studio>, id: &'static str) {
        let before = rt.state.page;
        assert!(
            rt.find(id).is_some(),
            "missing {id} after {} clicks on {}: {}",
            self.clicks,
            menus::page_name(before),
            rt.state.notice
        );
        rt.click(id);
        rt.frame(0.25);
        self.clicks += 1;
        if rt.state.page != before {
            // Only the explicit View → Arrange and File → Export requests
            // are page navigation. Count every other change as forced.
            if !matches!(id, "arrange" | "export") {
                self.forced += 1;
            }
            self.transitions.push((
                id,
                menus::page_name(before),
                menus::page_name(rt.state.page),
            ));
        }
        eprintln!(
            "Beat click {}: {id} → {}",
            self.clicks,
            menus::page_name(rt.state.page)
        );
    }
}

fn audition(rt: &mut Runtime<Studio>) -> Result<()> {
    let track = rt.state.song.doc().tracks()[rt.state.track].id();
    let a = KeyEvent::from(Key::Text("a".into()));
    rt.key(a.clone());
    rt.frame(0.016);
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        // Install the cold typing voice only. Read meters from the null engine;
        // never service Studio's device, MIDI input or preview polling.
        rt.update(|s, tx| {
            typing::poll(s, tx);
        });
        let frame = rt.state.song.ctl.telemetry();
        assert!(
            frame.null_audio
                && !frame.status.playing
                && !frame.device_lost
                && !frame.status.fault_reset
        );
        assert!(typing::held_pitch(&rt.state, 60), "{}", rt.state.notice);
        if typing::ready(&rt.state)
            && frame
                .tracks
                .get(&track)
                .is_some_and(|m| m.peak_l.max(m.peak_r) > 0.001)
        {
            break;
        }
        ensure!(
            Instant::now() < deadline,
            "no bass monitor signal: {}",
            rt.state.notice
        );
        thread::sleep(Duration::from_millis(4));
    }
    rt.key_up(a);
    rt.frame(0.016);
    assert!(!typing::held_pitch(&rt.state, 60));
    Ok(())
}

fn beat(root: &Path) -> Result<()> {
    let path = Controller::create(&root.join("Beat.rizz"))?;
    let mut s = Studio::new(Score::load(&path, true)?);
    s.null_explicit = true;
    assert!(s.null && s.target.is_some() && !crate::preview_allowed(&s));
    let size = (1600., 1080.);
    let mut rt = studio_input(AppSpec::without_init("Studio", size, view), s)
        .headless_runtime(size, Env::new(true, 1.));
    rt.poll = None;
    rt.window_focus(true);
    rt.frame(0.);
    rt.settle_all();
    let blank = rt.state.song.doc().clone();
    assert_eq!(blank.tracks().len(), 1);
    assert!(blank.tracks()[0].clips().is_empty() && rt.state.page == Page::Arrange);
    assert_eq!(blank.tempo().get(), 120.);
    let mut actions = Actions::default();
    actions.click(&mut rt, "arrange-add-track");
    actions.click(&mut rt, "menu-add-drums");
    let drums = rt.state.song.doc().tracks()[rt.state.track].id();
    let beat = rt.state.selected().expect("new drum clip").id();
    assert!(blank.track(drums).is_none());
    assert_eq!(rt.state.song.ctl.drum_rack(beat)?.pads[0].steps[4], 0);
    actions.click(&mut rt, "drum-step-0-4");
    assert_eq!(rt.state.song.ctl.drum_rack(beat)?.pads[0].steps[4], 100);
    // The default single editor currently forces a page change on Add Drums.
    // A future in-place route should save the two return clicks.
    if rt.state.page == Page::Drums {
        actions.click(&mut rt, "menu-view");
        actions.click(&mut rt, "arrange");
    }
    assert!(rt.state.page == Page::Arrange);
    actions.click(&mut rt, "arrange-sounds");
    actions.click(&mut rt, "sounds-bank-bass");
    actions.click(&mut rt, "sounds-add");
    let added = rt.state.song.doc().clone();
    let bass = &added.tracks()[rt.state.track];
    assert_eq!(added.tracks().len(), 3);
    assert!(live_midi(bass) && bass.clips().is_empty());
    let slot = bass.native_instrument().expect("live bass");
    assert_eq!(patch_preset(&slot.patch_json).as_deref(), Some("Ballast"));
    assert_eq!(rt.presented_focus_key(), Some("sounds-perform"));
    audition(&mut rt)?;
    assert!(Arc::ptr_eq(&added, rt.state.song.doc()));
    eprintln!(
        "Beat: edited drums and measured the A key on the bass track after {} clicks",
        actions.clicks
    );

    actions.click(&mut rt, "arrange-midi-take");
    assert!(rt.state.performance_take.recording(), "{}", rt.state.notice);
    for (letter, pitch) in [("s", 62), ("g", 67)] {
        let key = KeyEvent::from(Key::Text(letter.into()));
        rt.key(key.clone());
        rt.frame(0.016);
        assert!(typing::held_pitch(&rt.state, pitch));
        // The take clock is real time, independent of the Rune frame delta.
        thread::sleep(Duration::from_millis(40));
        rt.key_up(key);
        rt.frame(0.016);
        assert!(!typing::held_pitch(&rt.state, pitch));
    }
    actions.click(&mut rt, "arrange-midi-stop");
    assert!(rt.state.performance_take.active() && !rt.state.performance_take.recording());
    assert!(Arc::ptr_eq(&added, rt.state.song.doc()));
    actions.click(&mut rt, "take-keep-edit");
    rt.settle_all();
    rt.frame(0.016);
    assert!(!rt.state.performance_take.active(), "{}", rt.state.notice);
    assert!(rt.state.page == Page::Arrange && rt.find("arrangement").is_some());
    assert_eq!(rt.presented_focus_key(), Some("notes-grid"));
    let take = rt.state.selected().expect("kept take");
    let take_id = take.id();
    let mut expected = Controller::midi_grid(take)?.notes;
    assert_eq!(expected.iter().map(|n| n.key).collect::<Vec<_>>(), [62, 67]);
    assert!(expected.iter().all(|n| n.duration > 0 && n.velocity == 96));
    actions.click(&mut rt, "notes-pattern-1");
    assert!(rt.state.page == Page::Arrange && rt.find("notes-grid").is_some());
    for note in &mut expected {
        note.key += 1;
    }
    let edited = rt.state.selected().expect("edited take");
    assert_eq!(edited.id(), take_id);
    assert_eq!(Controller::midi_grid(edited)?.notes, expected);
    eprintln!(
        "Beat: recorded S and G, kept and transposed inline after {} clicks",
        actions.clicks
    );

    for bars in [2, 4] {
        for id in [
            "menu-edit",
            "menu-select-all",
            "menu-edit",
            "menu-duplicate",
        ] {
            actions.click(&mut rt, id);
        }
        assert_eq!(rt.state.song.clips, bars * 2, "{}", rt.state.notice);
    }
    let four_bars = |song: &Score| -> Result<()> {
        let doc = song.doc();
        assert_eq!(
            doc.track(bass.id()).unwrap().native_instrument(),
            Some(slot)
        );
        for id in [drums, bass.id()] {
            let lane = doc.track(id).unwrap();
            assert_eq!(lane.clips().len(), 4);
            for (clip, start) in lane.clips().iter().zip([0, 3840, 7680, 11520]) {
                assert_eq!(
                    (clip.start().get(), clip.end().get()),
                    (start, start + 3840)
                );
                if id == drums {
                    assert_eq!(song.ctl.drum_rack(clip.id())?.pads[0].steps[4], 100);
                } else {
                    assert_eq!(Controller::editable_midi_grid(lane, clip)?.notes, expected);
                }
            }
        }
        Ok(())
    };
    four_bars(&rt.state.song)?;
    let arranged = rt.state.song.doc().clone();
    assert!(rt.state.song.ctl.undo_stack().is_dirty());
    actions.click(&mut rt, "menu-file");
    actions.click(&mut rt, "menu-save");
    assert!(rt.state.saving.is_some(), "{}", rt.state.notice);
    session::settle_save(&mut rt);
    rt.frame(0.016);
    assert!(
        !rt.state.song.ctl.undo_stack().is_dirty(),
        "{}",
        rt.state.notice
    );
    let session = rt.state.session_id;
    actions.click(&mut rt, "menu-file");
    actions.click(&mut rt, "open-project");
    rt.resolve_file_dialog(Some(path.clone())).unwrap();
    rt.frame(0.25);
    assert_ne!(rt.state.session_id, session, "{}", rt.state.notice);
    assert!(rt.state.null && rt.state.null_explicit && rt.poll.is_none());
    assert_eq!(
        rt.state.song.ctl.source().canonicalize()?,
        path.canonicalize()?
    );
    four_bars(&rt.state.song)?;
    for id in [drums, bass.id()] {
        let lane = rt.state.song.doc().track(id).unwrap();
        let ids =
            |track: &rizz_core::Track| track.clips().iter().map(|c| c.id()).collect::<Vec<_>>();
        assert_eq!(ids(lane), ids(arranged.track(id).unwrap()));
    }
    eprintln!(
        "Beat: four bars saved and reopened after {} clicks",
        actions.clicks
    );

    export(&mut rt, &mut actions, root)?;
    eprintln!(
        "Beat: {} clicks, 3 key presses (A audition; S, G recorded). \
         {} forced page changes. All changes (trigger, from, to): {:?}. \
         Excluded: blank controller setup and two chooser replies.",
        actions.clicks, actions.forced, actions.transitions
    );
    assert!(actions.forced <= 1 && actions.clicks <= 28);
    Ok(())
}

fn export(rt: &mut Runtime<Studio>, actions: &mut Actions, root: &Path) -> Result<()> {
    for id in ["menu-file", "export", "depth-1", "render"] {
        actions.click(rt, id);
    }
    let wav = root.join("Beat.wav");
    rt.resolve_file_dialog(Some(wav.clone())).unwrap();
    rt.frame(0.016);
    assert!(rt.state.output.busy(), "{}", rt.state.notice);
    let deadline = Instant::now() + Duration::from_secs(60);
    while rt.state.output.busy() {
        ensure!(
            Instant::now() < deadline,
            "export timed out: {}",
            rt.state.notice
        );
        rt.update(|s, tx| {
            output::poll(s, tx);
        });
        thread::sleep(Duration::from_millis(5));
    }
    let mut reader = hound::WavReader::open(wav)?;
    let spec = reader.spec();
    assert_eq!((spec.channels, spec.bits_per_sample), (2, 24));
    assert_eq!(reader.duration(), 8 * spec.sample_rate);
    let mut samples = reader.samples::<i32>();
    for bar in 1..=4 {
        let mut peak = 0;
        for sample in samples.by_ref().take(4 * spec.sample_rate as usize) {
            peak = peak.max(sample?.unsigned_abs());
        }
        assert!(peak > 8192, "silent bar {bar}");
    }
    Ok(())
}
