//! Ordinary clean exit and reopen, separate from the interrupted recovery tests.
use crate::{Controller, Score, Studio, output, session};
use anyhow::{Context, Result, bail, ensure};
use rune::{AppSpec, Env, Key, KeyEvent, Runtime};
use serde_json::{Value, json};
use std::{
    env, fs,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const PHASE: &str = "RIZZ_TEST_COLD_DELIVERY_PHASE";
const CASE: &str =
    "output::progress_tests::cold_delivery::clean_quit_cold_reopen_preserves_master_and_stems";

#[test]
fn clean_quit_cold_reopen_preserves_master_and_stems() -> Result<()> {
    if let Some(phase) = env::var_os(PHASE) {
        let root = env::current_dir()?;
        let phase = phase.to_str().context("invalid delivery phase")?;
        ensure!(matches!(phase, "writer" | "reader"));
        let profile = root.join(phase);
        // Check the actual resolved locations before constructing Studio or its browser.
        let local = crate::link::AppPaths::local().local;
        ensure!(local == profile.join("RizzDAW-Rune") && !local.exists());
        ensure!(env::temp_dir() == profile && fs::read_dir(&profile)?.next().is_none());
        let evidence = session_pass(&root, phase)?;
        // Written only after the runtime and controller have been dropped.
        fs::write(
            root.join(format!("{phase}.json")),
            serde_json::to_vec(&evidence)?,
        )?;
        return Ok(());
    }

    let scratch = rizzdaw_cli::Staging::new(&env::temp_dir())?;
    let root = rizz_persist::paths::canonical_path(scratch.path())?;
    let before = run_child(&root, "writer")?;
    let after = run_child(&root, "reader")?;
    assert_eq!(
        before, after,
        "cold reopen changed project, identities or PCM"
    );
    eprintln!("Clean quit and cold reopen: {after}");
    Ok(())
}

fn run_child(root: &Path, phase: &str) -> Result<Value> {
    let profile = root.join(phase);
    fs::create_dir(&profile)?;
    let mut command = Command::new(env::current_exe()?);
    for (key, _) in env::vars_os() {
        let name = key.to_string_lossy().to_ascii_uppercase();
        if name.starts_with("RIZZ_") || name.starts_with("RUNE_") {
            command.env_remove(key);
        }
    }
    let mut child = command
        .current_dir(root)
        .args(["--exact", CASE, "--test-threads=1", "--nocapture"])
        // Keep nested libtest summaries out of the outer runner's test count.
        .stdout(Stdio::null())
        .env(PHASE, phase)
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
            ensure!(status.success(), "{phase} failed: {status}");
            break;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("{phase} exceeded 60 seconds");
        }
        thread::sleep(Duration::from_millis(10));
    }
    // An unmatched --exact selector also exits successfully. Require fresh evidence.
    let receipt = fs::read(root.join(format!("{phase}.json")))
        .with_context(|| format!("{phase} exited without completing {CASE}"))?;
    let evidence: Value = serde_json::from_slice(&receipt)?;
    let digest = rizz_persist::paths::hash_file(&root.join("Song.rizz"))?;
    assert_eq!(
        evidence["project_blake3"], digest,
        "{phase} changed the saved file"
    );
    eprintln!("{phase} exited cleanly: {digest}");
    Ok(evidence)
}

fn arrange(ctl: &mut Controller, root: &Path) -> Result<()> {
    let source = root.join("Pulse.wav");
    let mut wav = hound::WavWriter::create(
        &source,
        hound::WavSpec {
            channels: 2,
            sample_rate: 48_000,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        },
    )?;
    for i in 0..6_000 {
        let pulse = if i % 100 < 50 { 0.25_f32 } else { -0.25 };
        wav.write_sample(pulse)?;
        wav.write_sample(-pulse * 0.5)?;
    }
    wav.finalize()?;
    ctl.set_tempo(120.)?;
    ctl.set_master_volume(-3.)?;
    let first = ctl.project().tracks()[0].id();
    ctl.import_audio(&source, first, 0)?;
    ctl.add_track("Empty")?;
    let forge = ctl.add_forge_track("Gold Finch")?;
    let phrase = ctl.project().track(forge).unwrap().clips()[0].clone();
    ctl.insert_note(&phrase, 480, 60, 960, 96)?;
    ctl.set_volume(forge, -12.)?;
    let muted = ctl.add_track("Muted")?;
    ctl.import_audio(&source, muted, 240)?;
    ctl.set_mute(muted, true)?;
    Ok(())
}

fn session_pass(root: &Path, phase: &str) -> Result<Value> {
    let project = root.join("Song.rizz");
    let writing = phase == "writer";
    if writing {
        Controller::create(&project)?;
    }
    let original = rizz_persist::paths::hash_file(&project)?;
    let mut studio = Studio::new(Score::load(&project, true)?);
    studio.null_explicit = true;
    ensure!(studio.null && studio.target.is_some() && studio.song.ctl.source() == project);
    let ctl = &studio.song.ctl;
    ensure!(ctl.warnings().is_empty(), "{:?}", ctl.warnings());
    ensure!(!ctl.plugins_active() && ctl.offline_inserts() == 0);
    let history = ctl.undo_stack();
    ensure!(!history.is_dirty() && history.undo_len() == 0 && history.redo_len() == 0);
    if writing {
        arrange(&mut studio.song.ctl, root)?;
        studio.song.reindex();
    }
    let size = (1600., 1080.);
    let mut rt = crate::studio_input(AppSpec::without_init("Studio", size, crate::view), studio)
        .headless_runtime(size, Env::new(true, 1.));
    rt.window_focus(true);
    rt.frame(0.);
    if writing {
        ensure!(rt.state.song.ctl.undo_stack().is_dirty());
        rt.click("menu-file");
        rt.frame(0.016);
        rt.click("menu-save");
        rt.frame(0.016);
        ensure!(
            rt.state.saving.is_some(),
            "Save did not start: {}",
            rt.state.notice
        );
        session::settle_save(&mut rt);
        rt.frame(0.016);
    }
    let saved = rizz_persist::paths::hash_file(&project)?;
    if writing {
        assert_ne!(saved, original, "Save left the blank project unchanged");
    } else {
        assert_eq!(saved, original, "reopening rewrote the project");
    }
    ensure!(
        !rt.state.song.ctl.undo_stack().is_dirty(),
        "{}",
        rt.state.notice
    );
    let doc = rt.state.song.doc().clone();
    let tracks = doc.tracks();
    assert_eq!(tracks.len(), 4);
    assert_eq!(doc.tempo().get(), 120.);
    assert_eq!(doc.master().volume_db().get(), -3.);
    assert!(tracks[1].clips().is_empty() && tracks[3].mute());
    assert_eq!(tracks[3].clips()[0].start().get(), 240);
    assert_eq!(tracks[2].volume_db().get(), -12.);
    assert!(rizz_engine::forge_score::live_midi(&tracks[2]));
    let grid = Controller::editable_midi_grid(&tracks[2], &tracks[2].clips()[0])?;
    assert_eq!(grid.notes.len(), 1);
    let note = &grid.notes[0];
    assert_eq!(
        (note.start, note.key, note.duration, note.velocity),
        (480, 60, 960, 96)
    );
    let identities: Vec<_> = tracks
        .iter()
        .map(|track| {
            let clips: Vec<_> = track
                .clips()
                .iter()
                .map(|c| (c.id().to_string(), c.media().to_string()))
                .collect();
            (track.id().to_string(), clips)
        })
        .collect();

    let parent = root.join(format!("{phase}-out"));
    fs::create_dir(&parent)?;
    deliver(&mut rt, &parent)?;
    let audio = verify(&rt.state, &parent)?;
    ensure!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
    ensure!(!rt.state.song.ctl.undo_stack().is_dirty());
    rt.update(|s, tx| {
        assert!(matches!(
            session::quit_request(s, tx),
            rune::QuitResponse::Quit
        ));
        assert!(s.prompt.is_none());
    });
    Ok(json!({
        "project_blake3": saved,
        "project_id": doc.meta().id.to_string(),
        "track_clip_media_ids": identities,
        "audio": audio,
    }))
}

fn deliver(rt: &mut Runtime<Studio>, parent: &Path) -> Result<()> {
    rt.click("menu-file");
    rt.frame(0.016);
    rt.click("export");
    rt.frame(0.016);
    rt.click("range-song");
    rt.click("depth-0");
    rt.click("deliver-path");
    rt.frame(0.016);
    rt.frame(0.016);
    assert!(rt.file_dialog().is_none());
    assert_eq!(rt.presented_focus_key(), Some("export-path"));
    let text = parent.to_str().context("non-UTF8 output path")?;
    let event = KeyEvent::from(Key::Text(text.into()));
    rt.key(event.clone());
    rt.key_up(event);
    rt.frame(0.016);
    let preview = super::element_label(rt, "export-stem-preview");
    assert!(
        preview.contains("Song Mix + Stems") && preview.contains(text),
        "{preview}"
    );
    assert!(!rt.state.output.busy() && fs::read_dir(parent)?.next().is_none());
    rt.click("confirm-export");
    rt.frame(0.016);
    ensure!(
        rt.state.output.busy(),
        "export did not start: {}",
        rt.state.output.message
    );
    let deadline = Instant::now() + Duration::from_secs(25);
    while rt.state.output.busy() {
        ensure!(
            Instant::now() < deadline,
            "export timeout: {}",
            rt.state.output.message
        );
        rt.update(|s, tx| {
            output::poll(s, tx);
        });
        thread::sleep(Duration::from_millis(4));
    }
    rt.frame(0.016);
    ensure!(
        rt.state.output.last.is_some(),
        "{}",
        rt.state.output.message
    );
    let delivery = super::element_text(rt, "export-report-delivery");
    let stems = super::element_text(rt, "export-report-stems");
    assert!(
        delivery.contains("Mix + stems · 384000 frames @ 48000 Hz · stereo 32-bit float"),
        "{delivery}"
    );
    assert!(stems.contains("3 stems · 1 silent · 0 over"), "{stems}");
    Ok(())
}

fn verify(s: &Studio, parent: &Path) -> Result<Value> {
    let set = s.output.last.as_ref().context("missing delivery")?;
    ensure!(set.parent() == Some(parent) && fs::read_dir(parent)?.count() == 1);
    let progress = &s.output.progress;
    let stems = progress.completed_stems().context("missing stem report")?;
    let hashes = progress
        .completed_delivery_hashes()
        .context("missing encoder digests")?;
    assert_eq!(progress.completed_master().unwrap().clipped, 0);
    assert_eq!(
        progress.completed_silent_stems().unwrap(),
        &["04 - Muted.wav"]
    );
    let tracks = s.song.doc().tracks();
    let expected = [
        (
            Some(tracks[0].id()),
            "01 - Audio 1.wav",
            [true, false, false],
        ),
        (
            Some(tracks[2].id()),
            "03 - Gold Finch.wav",
            [false, false, true],
        ),
        (
            Some(tracks[3].id()),
            "04 - Muted.wav",
            [false, false, false],
        ),
        (None, "Master.wav", [true, false, true]),
    ];
    assert_eq!(fs::read_dir(set)?.count(), expected.len());
    assert_eq!((stems.len(), hashes.len()), (3, 4));
    let mut evidence = json!({});
    for (index, (owner, name, gates)) in expected.into_iter().enumerate() {
        if let Some(id) = owner {
            assert_eq!((stems[index].track, stems[index].name.as_str()), (id, name));
        }
        let path = set.join(name);
        ensure!(fs::symlink_metadata(&path)?.is_file(), "{name}");
        let bytes = fs::read(path)?;
        assert_eq!(hashes[index], (owner, blake3::hash(&bytes)), "{name}");
        evidence[name] = inspect_wav(&bytes, gates).with_context(|| name.to_owned())?;
    }
    Ok(evidence)
}

fn inspect_wav(bytes: &[u8], gates: [bool; 3]) -> Result<Value> {
    let mut wav = hound::WavReader::new(bytes)?;
    let spec = wav.spec();
    ensure!(spec.sample_format == hound::SampleFormat::Float && spec.bits_per_sample == 32);
    // Four bars at 120 BPM. At 25 frames/tick, the first pulse ends at
    // 6,000, the muted pulse occupies the gap and C4 starts at 12,000.
    ensure!((spec.channels, spec.sample_rate, wav.duration()) == (2, 48_000, 384_000));
    let mut peaks = [[0_f32; 3]; 2];
    let mut pcm = blake3::Hasher::new();
    let mut count = 0_usize;
    for sample in wav.samples::<f32>() {
        let value = sample?;
        ensure!(
            value.is_finite() && value.abs() <= 1.,
            "invalid sample {count}"
        );
        pcm.update(&value.to_le_bytes());
        // Check the actual note gate, allowing the synth's release after it.
        if count / 2 < 36_000 {
            let gate = match count / 2 {
                0..6_000 => 0,
                6_000..12_000 => 1,
                _ => 2,
            };
            let peak = &mut peaks[count % 2][gate];
            *peak = peak.max(value.abs());
        } else if !gates[2] {
            ensure!(value == 0., "leaked audio at sample {count}");
        }
        count += 1;
    }
    ensure!(count == 768_000);
    for channel in peaks {
        for (peak, active) in channel.into_iter().zip(gates) {
            ensure!(
                if active { peak > 1e-5 } else { peak == 0. },
                "unexpected gates: {peaks:?}"
            );
        }
    }
    Ok(json!({
        "pcm_blake3": pcm.finalize().to_hex().to_string(),
        "frames": wav.duration(),
        "rate": spec.sample_rate,
        "gate_peaks_lr": peaks,
    }))
}
