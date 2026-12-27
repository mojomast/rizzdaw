//! Workflow E: mounted Studio input, with separate offline probes of the live document.
use super::{Page, Studio, WavDepth, WavRange};
use crate::{Controller, Score};
use anyhow::{Context, Result, ensure};
use rizz_core::{BuiltinKind, DeviceKind};
use rizz_engine::mix::v2::{Patch, Role, Send, Tap};
use rune::{AppSpec, Env, Key, KeyEvent, Runtime};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

#[test]
fn mounted_multitrack_mix_bypass_and_export() -> Result<()> {
    // Studio constructs the browser before its paths can be replaced. Isolate
    // the entire session, including profile discovery, without changing other tests.
    const ROOT: &str = "RIZZ_TEST_MIX_FLOW_ROOT";
    const CASE: &str = "output::mix_flow::mounted_multitrack_mix_bypass_and_export";
    if let Some(root) = env::var_os(ROOT) {
        let root = PathBuf::from(root);
        ensure!(env::current_dir()? == root && env::temp_dir() == root);
        ensure!(crate::link::AppPaths::local().local == root.join("RizzDAW-Rune"));
        ensure!(fs::read_dir(&root)?.next().is_none());
        let receipt = workflow(&root)?;
        fs::write(root.join("mix.txt"), receipt)?;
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
        .args(["--exact", CASE, "--test-threads=1", "--nocapture"])
        .stdout(Stdio::null())
        .env("RIZZ_AUDIO", "0")
        .env("RIZZ_TEST_HEADLESS", "1")
        .env("RUNE_CPU_FIRST", "only")
        .envs(
            [
                ROOT,
                "HOME",
                "USERPROFILE",
                "LOCALAPPDATA",
                "APPDATA",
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
    ensure!(status.success(), "{CASE}: {status}");
    // A stale --exact selector also exits successfully with zero tests.
    eprintln!("{}", fs::read_to_string(root.join("mix.txt"))?);
    Ok(())
}

fn fixture(root: &Path) -> Result<Runtime<Studio>> {
    let path = Controller::create(&root.join("Mix.rizz"))?;
    let mut song = Score::load(&path, true)?;
    let ctl = &mut song.ctl;
    ensure!(ctl.telemetry().null_audio && !ctl.plugins_active() && ctl.offline_inserts() == 0);
    let pulse = root.join("Pulse.wav");
    let mut wav = hound::WavWriter::create(
        &pulse,
        hound::WavSpec {
            channels: 2,
            sample_rate: 48_000,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        },
    )?;
    // Identical stereo input; 12,000 frames per region. The middle region
    // has no clips, so a wet return can be measured independently of the dry mix.
    for i in 0..12_000 {
        let value = if i % 48 < 24 { 0.25_f32 } else { -0.25 };
        wav.write_sample(value)?;
        wav.write_sample(value)?;
    }
    wav.finalize()?;
    ctl.set_tempo(120.)?;
    let first = ctl.project().tracks()[0].id();
    let second = ctl.add_track("Answer")?;
    ctl.import_audio(&pulse, first, 0)?;
    ctl.import_audio(&pulse, second, 960)?;
    song.reindex();
    let mut s = Studio::new(song);
    s.null_explicit = true;
    ensure!(s.null && s.song.ctl.source() == path);
    let size = (1600., 1080.);
    let mut rt = crate::studio_input(AppSpec::without_init("Studio", size, crate::view), s)
        .headless_runtime(size, Env::new(true, 1.));
    rt.poll = None;
    rt.window_focus(true);
    rt.frame(0.);
    Ok(rt)
}

fn view(s: &Studio) -> String {
    if s.page == Page::Arrange && s.layout.bottom_open {
        format!("Arrange/{}", s.layout.bottom_tab.name())
    } else {
        crate::menus::page_name(s.page).into()
    }
}

#[derive(Default)]
struct Actions {
    clicks: usize,
    keys: usize,
    transitions: Vec<String>,
    probes: usize,
}

impl Actions {
    fn settle(&mut self, rt: &mut Runtime<Studio>, before: String, action: &str) {
        rt.frame(0.016);
        rt.settle_all();
        rt.frame(0.016);
        let after = view(&rt.state);
        if before != after {
            self.transitions
                .push(format!("{action}: {before} -> {after}"));
        }
    }

    fn click(&mut self, rt: &mut Runtime<Studio>, key: &str) {
        let before = view(&rt.state);
        assert!(
            rt.find(key).is_some(),
            "{key} missing in {before}: {}",
            rt.state.notice
        );
        rt.click(key);
        self.clicks += 1;
        self.settle(rt, before, key);
    }

    fn press(&mut self, rt: &mut Runtime<Studio>, key: Key) {
        let before = view(&rt.state);
        let event = KeyEvent::from(key);
        rt.key(event.clone());
        rt.key_up(event);
        self.keys += 1;
        self.settle(rt, before, "key");
    }

    fn number(&mut self, rt: &mut Runtime<Studio>, field: &str, value: &str) {
        assert_eq!(rt.presented_focus_key(), Some(field));
        for ch in value.chars() {
            self.press(rt, Key::Text(ch.to_string()));
        }
        self.press(rt, Key::Enter);
        assert_eq!(rt.presented_focus_key(), Some("mix-bank"));
    }

    // Test instrumentation only. These renders neither drive the UI nor count
    // as user exports. No controller edits after mounting.
    fn probe(&mut self, s: &Studio, name: &str) -> Result<Vec<f32>> {
        let path = s.song.ctl.source().with_file_name(name);
        let output = s
            .song
            .ctl
            .export_wav_to(&path, WavRange::Song, WavDepth::Float32)?;
        self.probes += 1;
        samples(&output)
    }
}

fn samples(path: &Path) -> Result<Vec<f32>> {
    let mut wav = hound::WavReader::open(path)?;
    let spec = wav.spec();
    assert_eq!(
        (spec.channels, spec.sample_rate, wav.duration()),
        (2, 48_000, 36_000)
    );
    assert_eq!(
        (spec.sample_format, spec.bits_per_sample),
        (hound::SampleFormat::Float, 32)
    );
    let pcm = wav.samples::<f32>().collect::<Result<Vec<_>, _>>()?;
    ensure!(pcm.len() == 72_000 && pcm.iter().all(|x| x.is_finite() && x.abs() < 1.));
    Ok(pcm)
}

fn peak(pcm: &[f32]) -> f32 {
    pcm.iter().fold(0_f32, |p, x| p.max(x.abs()))
}

fn workflow(root: &Path) -> Result<String> {
    let mut rt = fixture(root)?;
    let mut actions = Actions::default();
    let initial = rt.state.song.doc().clone();
    let [a, b] = [initial.tracks()[0].id(), initial.tracks()[1].id()];
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    for key in ["menu-view", "mixer", "bottom-zoom"] {
        actions.click(&mut rt, key);
    }
    assert!(rt.state.page == Page::Mixer);
    for (id, pan, volume) in [(a, "-0.5", "-6"), (b, "0.5", "-9")] {
        for (control, value) in [("pan", pan), ("volume", volume)] {
            actions.click(&mut rt, &format!("mix-readout-{control}-{id}"));
            actions.number(&mut rt, &format!("mix-entry-{control}-{id}"), value);
        }
    }
    let tracks = rt.state.song.doc().tracks();
    assert_eq!((tracks[0].pan(), tracks[0].volume_db().get()), (-0.5, -6.));
    assert_eq!((tracks[1].pan(), tracks[1].volume_db().get()), (0.5, -9.));
    let dry = actions.probe(&rt.state, "Dry.wav")?;
    // Interleaved stereo: each quarter-second region has 24,000 samples.
    assert!(dry[12_000].abs() > dry[12_001].abs() && dry[12_001].abs() > 0.001);
    assert!(dry[60_001].abs() > dry[60_000].abs() && dry[60_000].abs() > 0.001);
    // Mirrored pans and equal source amplitudes leave just the 3 dB fader difference.
    let difference_db = 20. * (dry[12_000] / dry[60_001]).abs().log10();
    assert!((difference_db - 3.).abs() < 0.01, "{difference_db} dB");
    assert_eq!(peak(&dry[24_000..48_000]), 0.);

    actions.click(&mut rt, &format!("mix-select-{a}"));
    actions.click(&mut rt, "mix-add-insert");
    actions.click(&mut rt, "mix-insert-filter");
    let slots = rt.state.song.doc().tracks()[0].devices();
    assert_eq!(slots.len(), 1);
    assert_eq!(slots[0].kind(), &DeviceKind::Builtin(BuiltinKind::Filter));
    assert!(slots[0].enabled());
    let toggle = format!("board-toggle-{}", slots[0].id());
    actions.click(&mut rt, "mix-route-open");
    actions.click(&mut rt, "mix-route-reverb");
    let tracks = rt.state.song.doc().tracks();
    assert_eq!(tracks.len(), 3);
    let bus = tracks[2].id();
    assert_eq!(Patch::read(&tracks[2]).unwrap().role, Role::Return);
    assert_eq!(
        tracks[2].devices()[0].kind(),
        &DeviceKind::Builtin(BuiltinKind::Reverb)
    );
    assert_eq!(tracks[2].devices()[0].params().get("mix"), Some(100.));
    assert!(Patch::read(&tracks[0]).unwrap().sends.is_empty());
    assert_eq!(rt.presented_focus_key(), Some("mix-send-search"));
    actions.press(&mut rt, Key::Enter);
    actions.click(&mut rt, &format!("mix-send-level-{a}-0"));
    actions.press(&mut rt, Key::Enter);
    actions.number(
        &mut rt,
        &format!("mix-entry-routing-send-level-{a}-0"),
        "-3",
    );
    assert_eq!(
        Patch::read(&rt.state.song.doc().tracks()[0]).unwrap().sends,
        [Send {
            target: bus,
            db: -3.,
            tap: Tap::PostFader
        }]
    );
    let processed = actions.probe(&rt.state, "Processed.wav")?;
    let tail = peak(&processed[36_000..48_000]);
    ensure!(tail > 1e-6, "silent return: {tail}");

    let solo = format!("mix-solo-{b}");
    let mute = format!("mix-mute-{b}");
    actions.click(&mut rt, &solo);
    assert!(rt.state.song.doc().tracks()[1].solo());
    let isolated = actions.probe(&rt.state, "Solo.wav")?;
    assert_eq!(peak(&isolated[..48_000]), 0.);
    assert!(isolated[48_000..] == dry[48_000..]);
    actions.click(&mut rt, &mute);
    assert!(rt.state.song.doc().tracks()[1].mute());
    assert_eq!(peak(&actions.probe(&rt.state, "Muted.wav")?), 0.);
    actions.click(&mut rt, &mute);
    actions.click(&mut rt, &solo);
    assert!(
        rt.state
            .song
            .doc()
            .tracks()
            .iter()
            .all(|t| !t.solo() && !t.mute())
    );

    // The mixer picker appends an insert. Follow View > Devices to its
    // bypass control; this also sends the full-page mixer back to Arrange.
    assert!(rt.state.page == Page::Mixer && rt.find(&toggle).is_none());
    actions.click(&mut rt, "menu-view");
    actions.click(&mut rt, "devices");
    assert!(rt.state.page == Page::Arrange && rt.find("fx-rack").is_some());
    actions.click(&mut rt, &toggle);
    assert!(!rt.state.song.doc().tracks()[0].devices()[0].enabled());
    let bypassed = actions.probe(&rt.state, "Bypassed.wav")?;
    let delta = processed
        .iter()
        .zip(&bypassed)
        .fold(0_f32, |p, (x, y)| p.max((x - y).abs()));
    ensure!(
        peak(&bypassed) > 0.001 && delta > 1e-5,
        "filter delta: {delta}"
    );
    actions.click(&mut rt, &toggle);
    assert!(rt.state.song.doc().tracks()[0].devices()[0].enabled());
    let doc = rt.state.song.doc().clone();
    let edits = rt.state.song.ctl.undo_stack().undo_len() - depth;
    assert_eq!(edits, 14);

    let target = root.join("Rune Mix.wav");
    export(&mut rt, &mut actions, &target)?;
    ensure!(
        samples(&target)? == processed,
        "restored mix PCM differs from processed probe"
    );
    assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
    assert_eq!((actions.clicks, actions.keys, actions.probes), (27, 20, 5));
    assert_eq!(
        actions.transitions,
        [
            "mixer: Arrange/Editor -> Arrange/Mixer",
            "bottom-zoom: Arrange/Mixer -> Mixer",
            "devices: Mixer -> Arrange/Devices",
            "export: Arrange/Devices -> Export",
        ]
    );
    Ok(format!(
        "Workflow E: {} clicks, {} key presses (numeric input and Enter), {edits} edits, {} offline probes, 1 mounted export; return peak {tail}, bypass delta {delta}; transitions: {}",
        actions.clicks,
        actions.keys,
        actions.probes,
        actions.transitions.join("; ")
    ))
}

fn export(rt: &mut Runtime<Studio>, actions: &mut Actions, target: &Path) -> Result<()> {
    for key in [
        "menu-file",
        "export",
        "range-song",
        "depth-0",
        "render-path",
    ] {
        actions.click(rt, key);
    }
    ensure!(rt.file_dialog().is_none() && !target.exists());
    assert_eq!(
        rt.state
            .output
            .manual
            .as_ref()
            .context("missing destination")?
            .path(),
        target
    );
    actions.click(rt, "confirm-export");
    ensure!(rt.state.output.busy(), "{}", rt.state.output.message);
    let deadline = Instant::now() + Duration::from_secs(25);
    while rt.state.output.busy() {
        ensure!(Instant::now() < deadline, "export timeout");
        // Only collect this export worker; never run the Studio poll.
        rt.update(|s, tx| {
            super::poll(s, tx);
        });
        std::thread::sleep(Duration::from_millis(4));
    }
    rt.frame(0.016);
    assert_eq!(
        rt.state.output.last.as_deref(),
        Some(target),
        "{}",
        rt.state.output.message
    );
    assert!(rt.find("export-status").is_some());
    Ok(())
}
