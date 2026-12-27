//! Mounted null-driver journey. Capture delivery is private to the controller:
//! exercise stale presentation frames, then import an independent stereo WAV.
use super::*;
use rizz_core::{BuiltinKind, DeviceKind};
use std::{env, fs, path::Path, process::Command};

#[test]
fn null_arm_review_and_stereo_round_trip() -> Result<()> {
    const ROOT: &str = "RIZZ_TEST_INPUT_FLOW_ROOT";
    const CASE: &str = "record::inline_tests::input_flow::null_arm_review_and_stereo_round_trip";
    const PROFILE: &[&str] = &[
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
    ];
    let Some(root) = env::var_os(ROOT) else {
        // Browser preferences are read during Studio construction. Isolate
        // them before launch, without mutating the parent test process.
        let dir = Staging::new(&env::temp_dir())?;
        let root = rizz_persist::paths::canonical_path(dir.path())?;
        let status = Command::new(env::current_exe()?)
            .args(["--exact", CASE, "--nocapture"])
            .current_dir(&root)
            .env(ROOT, &root)
            .envs(PROFILE.iter().map(|&key| (key, &root)))
            .env("RIZZ_AUDIO", "0")
            .env("RIZZ_UI_ZOOM", "1")
            .env("RIZZ_TEST_HEADLESS", "1")
            .env("RUNE_CPU_FIRST", "only")
            .env_remove("RUST_MIN_STACK")
            .status()?;
        anyhow::ensure!(
            status.success() && root.join("passed").is_file(),
            "{CASE}: {status}"
        );
        return Ok(());
    };
    let root = Path::new(&root);
    assert_eq!(env::current_dir()?, root);
    assert_eq!(env::temp_dir(), root);
    for key in PROFILE {
        assert_eq!(env::var_os(key).as_deref(), Some(root.as_os_str()));
    }
    assert_eq!(env::var("RIZZ_AUDIO")?, "0");
    assert_eq!(crate::AppPaths::local().local, root.join("RizzDAW-Rune"));
    let project = Controller::create(&root.join("Input.rizz"))?;
    let mut s = Studio::new(Score::load(&project, true)?);
    s.null_explicit = true;
    assert!(s.null && s.song.ctl.telemetry().null_audio);
    let s = input_and_review(s);
    edit_and_reopen(s, root)?;
    fs::write(root.join("passed"), [])?;
    Ok(())
}

fn mount(s: Studio, view: fn(&Studio, &mut Cx<Studio>) -> El) -> Runtime<Studio> {
    let mut rt = Runtime::new(s, view, (1440., 900.), Env::new(true, 1.));
    rt.poll = None;
    rt.frame(0.016);
    rt.settle_all();
    rt
}

fn text(rt: &Runtime<Studio>, key: &str) -> String {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .and_then(|e| e.text)
        .unwrap_or_else(|| panic!("missing {key}"))
}

fn strip_frame(s: &Studio, phase: Phase) -> El {
    inline_frame(s, &Palette::new(s.style, 1440., 900., 1.), 1440., phase, 0)
}

fn input_and_review(mut s: Studio) -> Studio {
    let before = s.song.doc().clone();
    s.record.devices.push(InputDevice {
        id: "fixture".into(),
        name: "Stereo fixture".into(),
    });
    let mut rt = mount(s, crate::view);
    click(&mut rt, "arrange-input");
    assert!(rt.find("arrange-rec-scan").is_none() && rt.find("arrange-rec-arm").is_none());
    for key in ["device", "route", "length", "count"] {
        click(&mut rt, &format!("arrange-rec-{key}"));
        passive(&rt);
    }
    let cfg = &rt.state.record.settings;
    assert_eq!(cfg.device.as_deref(), Some("fixture"));
    assert!(cfg.stereo && cfg.channel == 0 && cfg.length == Length::Bars(1));
    assert_eq!((cfg.count_bars, cfg.passes), (1, 1));
    assert!(text(&rt, "arrange-rec-target").contains("Monitoring off"));
    eprintln!("setup: synthetic input list, stereo 1+2, count=1 bar, take=1 bar, passes=1");

    // Expose Arm only in the isolated strip. The real controller still
    // rejects it; never click Scan or Start, even on a simulated frame.
    let mut s = rt.state;
    s.null = false;
    let mut rt = mount(s, |s, _| strip_frame(s, Phase::Idle));
    click(&mut rt, "arrange-rec-arm");
    assert!(
        rt.state.notice.contains("live audio device"),
        "{}",
        rt.state.notice
    );
    assert!(rt.state.song.ctl.telemetry().null_audio);
    passive(&rt);
    eprintln!("arm: rejected by null controller, idle, captures=0");

    let rt = mount(rt.state, |s, _| strip_frame(s, Phase::Armed));
    let armed = text(&rt, "arrange-rec-target");
    assert!(armed.starts_with("Armed") && armed.contains("Monitoring off"));
    assert!(rt.find("arrange-rec-disarm").is_some() && rt.find("arrange-rec-start").is_some());
    let rt = mount(rt.state, |s, _| strip_frame(s, Phase::Recording));
    assert!(text(&rt, "arrange-rec-detail").contains("Waiting for input"));
    let feedback = text(&rt, "arrange-rec-feedback");
    assert!(feedback.contains("Stereo 1 + 2") && feedback.contains("Monitor off"));
    eprintln!("mock frames: armed → recording, monitoring off, no input samples");
    let mut s = rt.state;
    s.null = true;
    let mut rt = mount(s, |s, _| strip_frame(s, Phase::Ready));
    assert!(text(&rt, "arrange-rec-target").starts_with("Review take"));
    let notice = rt.state.notice.clone();
    for key in ["commit", "retake", "discard"] {
        click(&mut rt, &format!("arrange-rec-{key}"));
        assert_eq!(rt.state.notice, notice);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        passive(&rt);
    }
    assert_eq!(rt.state.song.clips, 0);
    eprintln!("mock review: 3 stale actions ignored, verified deliveries=0, clips=0");
    rt.state
}

fn choose(rt: &mut Runtime<Studio>, item: &str, path: &Path) {
    // Linux's File menu enters the asynchronous browser. Use its synchronous
    // chooser entry directly so the test never has to run Studio's poll.
    if cfg!(target_os = "linux") && item == "import" {
        rt.update(crate::browser::import::native);
    } else {
        click(rt, "menu-file");
        click(rt, item);
    }
    rt.resolve_file_dialog(Some(path.to_owned())).unwrap();
    rt.frame(0.25);
}

fn render(s: &Studio) -> Result<Vec<f32>> {
    let mut reader = hound::WavReader::open(s.song.ctl.export_wav()?)?;
    assert_eq!(
        (reader.spec().channels, reader.spec().sample_rate),
        (2, 48_000)
    );
    assert_eq!(reader.duration(), 102_000);
    let pcm = reader.samples::<f32>().collect::<hound::Result<Vec<_>>>()?;
    assert!(pcm.iter().all(|x| x.is_finite()));
    assert!(pcm[..24_000].iter().all(|&x| x == 0.));
    for channel in 0..2 {
        assert!(pcm[channel..].iter().step_by(2).any(|x| x.abs() > 0.001));
    }
    Ok(pcm)
}

fn edit_and_reopen(s: Studio, root: &Path) -> Result<()> {
    let mut rt = mount(s, crate::view);
    assert!(rt.state.null && rt.state.null_explicit);
    click(&mut rt, "arrange-input");
    let wav = root.join("Stereo.wav");
    let mut writer = hound::WavWriter::create(
        &wav,
        hound::WavSpec {
            channels: 2,
            sample_rate: 48_000,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        },
    )?;
    // One bar at 120 BPM. Different pulse trains exercise both filter channels.
    for i in 0..96_000 {
        writer.write_sample(if i % 96 < 48 { 0.25_f32 } else { -0.25 })?;
        writer.write_sample(if i % 12 < 6 { 0.125_f32 } else { -0.125 })?;
    }
    writer.finalize()?;
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    choose(&mut rt, "import", &wav);
    assert_eq!(rt.state.song.clips, 1, "{}", rt.state.notice);
    let clip = rt.state.selected().unwrap();
    let media = clip.media();
    assert_eq!((clip.start().get(), clip.end().get()), (0, 3840));
    let source = &rt.state.song.doc().media()[&media];
    assert_eq!((source.channels(), source.length_frames()), (2, 96_000));
    assert!(rt.state.song.peaks.contains_key(&media));
    eprintln!("generated WAV → import: channels=2 frames=96000 clips=1");

    for key in ["menu-view", "edit", "start-later"] {
        click(&mut rt, key);
    }
    let trimmed = rt.state.selected().unwrap();
    assert_eq!((trimmed.start().get(), trimmed.end().get()), (240, 3840));
    assert_eq!(trimmed.source_offset().get(), 6000);
    click(&mut rt, "right");
    let moved = rt.state.selected().unwrap();
    assert_eq!((moved.start().get(), moved.end().get()), (480, 4080));
    assert_eq!((moved.media(), moved.source_offset().get()), (media, 6000));
    eprintln!("trim → move: ticks=480..4080 source_offset=6000 frames");
    let dry = render(&rt.state)?;
    for key in ["menu-view", "devices", "fx-add-filter"] {
        click(&mut rt, key);
    }
    let edited = rt.state.song.doc().clone();
    let track = &edited.tracks()[0];
    assert_eq!(track.devices().len(), 1);
    let filter = &track.devices()[0];
    assert_eq!(filter.kind(), &DeviceKind::Builtin(BuiltinKind::Filter));
    assert!(filter.enabled());
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 4);
    let wet = render(&rt.state)?;
    for channel in 0..2 {
        assert!(
            dry.iter()
                .zip(&wet)
                .skip(channel)
                .step_by(2)
                .any(|(a, b)| (a - b).abs() > 0.001)
        );
    }
    eprintln!(
        "process: filters=1 edits=4 offline frames={} changed channels=2",
        wet.len() / 2
    );

    let saved = root.join("Filtered.rizz");
    choose(&mut rt, "save-as", &saved);
    assert!(
        saved.is_file() && !rt.state.song.ctl.undo_stack().is_dirty(),
        "{}",
        rt.state.notice
    );
    let session = rt.state.session_id;
    assert!(rt.state.null && rt.state.null_explicit);
    choose(&mut rt, "open-project", &saved);
    assert_ne!(rt.state.session_id, session, "{}", rt.state.notice);
    assert!(rt.state.null && rt.state.null_explicit && rt.state.song.ctl.telemetry().null_audio);
    passive(&rt);
    assert_eq!(
        rt.state.song.ctl.source().canonicalize()?,
        saved.canonicalize()?
    );
    let reopened = &rt.state.song.doc().tracks()[0];
    assert_eq!(reopened.id(), track.id());
    assert_eq!(reopened.clips(), track.clips());
    assert_eq!(reopened.devices(), track.devices());
    assert!(rt.state.song.peaks.contains_key(&media));
    assert!(render(&rt.state)? == wet, "reopened stereo mix changed");
    eprintln!(
        "save as → reopen: new session, clips={} filters={} identical stereo PCM",
        reopened.clips().len(),
        reopened.devices().len()
    );
    Ok(())
}
