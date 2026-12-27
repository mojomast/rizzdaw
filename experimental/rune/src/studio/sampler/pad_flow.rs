//! A musician's path from File → Import to a cold File → Open. Only the
//! printed bar and the separate Forge triggers are committed by the sampler.
use super::{DecodedBuffer, Studio, selected_region};
use crate::{Controller, Score, session};
use anyhow::{Context, Result, bail, ensure};
use rune::{AppSpec, Env, Key, KeyEvent, Runtime};
use serde_json::{Value, json};
use std::{
    env, fs,
    path::Path,
    process::{Command, Stdio},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

const CASE: &str = "sampler::pad_flow::import_slice_play_print_and_reopen";
const PHASE: &str = "RIZZ_TEST_PAD_FLOW_PHASE";

#[test]
fn import_slice_play_print_and_reopen() -> Result<()> {
    if let Some(phase) = env::var_os(PHASE) {
        let phase = phase.to_str().context("invalid pad flow phase")?;
        ensure!(matches!(phase, "write" | "read"));
        ensure!(env::args_os().any(|a| a == CASE) && env::args_os().any(|a| a == "--exact"));
        ensure!(env::var("RIZZ_AUDIO")? == "0" && env::var("RIZZ_TEST_HEADLESS")? == "1");
        let root = env::current_dir()?;
        let profile = root.join(phase);
        ensure!(env::temp_dir() == profile && fs::read_dir(&profile)?.next().is_none());
        ensure!(crate::link::AppPaths::local().local == profile.join("RizzDAW-Rune"));
        let evidence = run(&root, phase)?;
        // Require completion after the runtime drops, even if libtest matches zero tests.
        fs::write(
            root.join(format!("{phase}.json")),
            serde_json::to_vec(&evidence)?,
        )?;
        return Ok(());
    }

    let scratch = rizzdaw_cli::Staging::new(&env::temp_dir())?;
    let root = rizz_persist::paths::canonical_path(scratch.path())?;
    eprintln!(
        "Pad flow: null audio only; queued PCM, no listening or live pad recording. Steps print audio; Cuts → MIDI copies timing to Forge. No kit linked."
    );
    let saved = child(&root, "write")?;
    let reopened = child(&root, "read")?;
    assert_eq!(saved, reopened, "cold open changed project, media or Forge");
    eprintln!(
        "Cold reopen matched source, printed bar, Forge patch, triggers and project identities."
    );
    Ok(())
}

fn child(root: &Path, phase: &str) -> Result<Value> {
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
                "XDG_CONFIG_HOME",
                "XDG_CACHE_HOME",
                "XDG_DATA_HOME",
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
            ensure!(status.success(), "{phase}: {status}");
            break;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("pad flow {phase} timed out");
        }
        thread::sleep(Duration::from_millis(10));
    }
    let receipt = fs::read(root.join(format!("{phase}.json")))?;
    Ok(serde_json::from_slice(&receipt)?)
}

// Two bars at 120 BPM. Each eighth has a different level, a silent lead-in
// and a short pulse far enough from both edges to avoid the de-click ramps.
fn source(i: usize) -> f32 {
    if (500..1100).contains(&(i % 12_000)) {
        (i / 12_000 + 1) as f32 / 32.
    } else {
        0.
    }
}

fn write_wav(path: &Path) -> Result<()> {
    let mut wav = hound::WavWriter::new(
        std::io::BufWriter::new(fs::File::create_new(path)?),
        hound::WavSpec {
            channels: 2,
            sample_rate: 48_000,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        },
    )?;
    for i in 0..192_000 {
        wav.write_sample(source(i))?;
        wav.write_sample(-0.5 * source(i))?;
    }
    wav.finalize()?;
    Ok(())
}

fn check_pcm(audio: &DecodedBuffer, frames: usize, expected: impl Fn(usize) -> f32) {
    assert_eq!(
        (audio.sample_rate(), audio.num_channels(), audio.frames()),
        (48_000, 2, frames)
    );
    for (i, (&l, &r)) in audio.channel(0).iter().zip(audio.channel(1)).enumerate() {
        let want = expected(i);
        assert!(
            (l - want).abs() < 1e-6 && (r + want * 0.5).abs() < 1e-6,
            "frame {i}: stereo ({l}, {r}), expected left {want} and inverted half-level right"
        );
    }
}

// Pulse 05 is reversed after extending the end by 128 frames. Pulse 13
// answers on beat three. All other frames, including the final beat, rest.
fn bar(i: usize) -> f32 {
    match i {
        11_028..11_628 => 5. / 32. * (64. / 127.),
        48_500..49_100 => 13. / 32. * (96. / 127.),
        _ => 0.,
    }
}

struct Journey {
    rt: Runtime<Studio>,
    actions: usize,
}

impl Journey {
    fn step(&mut self, action: &str) {
        self.actions += 1;
        self.rt.frame(0.016);
        self.rt.settle_all();
        let notes = self.rt.find("notes-grid").is_some();
        let s = &self.rt.state;
        let view = if s.sampler.bank_open && s.page == crate::Page::Sampler {
            "kit"
        } else if crate::timeline_tools::sampler_visible(s) {
            "Slice"
        } else if crate::timeline_tools::sounds_visible(s) {
            "Sounds"
        } else if s.page == crate::Page::Browser {
            "Browser"
        } else if notes {
            "Notes"
        } else {
            "Arrange"
        };
        eprintln!(
            "#{} {action} → {view}: tracks={} clips={} undo={} dirty={} pad={} queued_frames={} {}",
            self.actions,
            s.song.doc().tracks().len(),
            s.song.clips,
            s.song.ctl.undo_stack().undo_len(),
            s.song.ctl.undo_stack().is_dirty(),
            s.sampler.pad + 1,
            s.sampler.pending.as_ref().map_or(0, |a| a.frames()),
            s.notice
        );
    }

    fn click(&mut self, key: &str) {
        self.rt.click(key);
        self.step(key);
    }

    fn choose(&mut self, command: &str, path: &Path) -> Result<()> {
        self.click("menu-file");
        self.click(command);
        if cfg!(target_os = "linux") && command == "import" {
            self.click("import-native");
        }
        self.rt
            .resolve_file_dialog(Some(path.to_owned()))
            .expect("mounted chooser");
        // Linux's in-app import entry publishes via the browser worker.
        // Never install the Studio poll or commit an independent preview.
        let deadline = Instant::now() + Duration::from_secs(10);
        while self.rt.state.song.ctl.browser_import_active() {
            ensure!(Instant::now() < deadline, "import timed out");
            self.rt.update(|s, tx| {
                crate::browser::poll(s, tx);
            });
            thread::sleep(Duration::from_millis(2));
        }
        self.step("confirm file");
        Ok(())
    }

    fn caption(&self, key: &str) -> String {
        self.rt
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .and_then(|e| e.text)
            .unwrap_or_else(|| panic!("missing {key}"))
    }

    fn slice(&mut self) -> Result<()> {
        let [x, y, w, h] = self.rt.presented("ruler").expect("Arrange ruler").0;
        self.rt.pointer_down(x + w / 4., y + h / 2.);
        self.rt.pointer_move(x + 3. * w / 4., y + h / 2.);
        self.rt.frame(0.016);
        self.rt.pointer_up(x + 3. * w / 4., y + h / 2.);
        self.step("select middle bar");
        self.click("arrange-slice");
        let (range, _) = selected_region(&self.rt.state)?;
        assert_eq!((range.offset, range.frames), (48_000, 96_000));
        assert!(self.rt.find("inline-sampler-kit").is_none());
        self.click("inline-sampler-detect");
        assert!(
            self.caption("inline-sampler-count")
                .contains("8 hits + 7 fills")
        );
        assert!(self.rt.state.sampler.cuts.is_none());
        self.click("inline-sampler-apply");
        let cuts = self.rt.state.sampler.boundaries(range);
        for i in 0..8 {
            assert!(cuts.contains(&(500 + 12_000 * i)));
        }
        self.click("inline-sampler-pad-1");
        let hit = self
            .rt
            .state
            .sampler
            .pending
            .as_ref()
            .context("range audition")?;
        assert_eq!(cuts[1], 500);
        assert!((hit.channel(0)[256] - 5. / 32.).abs() < 1e-6);

        // The kit works on the entire trimmed clip, never the ruler subset.
        self.click("arrange-clear");
        let (whole, _) = selected_region(&self.rt.state)?;
        assert_eq!((whole.offset, whole.frames), (0, 192_000));
        self.click("inline-sampler-pad-4");
        self.click("inline-sampler-cut-1-true");
        assert_eq!(self.rt.state.sampler.boundaries(whole)[5], 60_128);
        self.click("inline-sampler-kit");
        assert!(
            self.caption("sampler-kit-result")
                .contains("Cuts & kit aren’t saved")
        );
        assert!(
            self.caption("sampler-kit-midi")
                .contains("No kit is linked")
        );
        assert_eq!(self.rt.presented_focus_key(), Some("sampler-bank-pad-4"));
        let enter = KeyEvent::from(Key::Enter);
        self.rt.key(enter.clone());
        self.rt.key_up(enter);
        self.step("Enter: play pad 05");
        check_pcm(
            self.rt.state.sampler.pending.as_deref().context("pad 05")?,
            12_128,
            |i| source(48_000 + i),
        );
        Ok(())
    }

    fn program(&mut self) -> Result<()> {
        self.click("sampler-clear");
        self.click("sampler-reverse-pad");
        for (step, pad, velocity, frames) in [(0, 4, 64, 12_128), (8, 12, 96, 12_000)] {
            self.click(&format!("sampler-choice-0-{velocity}"));
            self.click(&format!("sampler-bank-pad-{pad}"));
            let a = &self.rt.state.sampler;
            assert_eq!(a.pad, pad);
            check_pcm(
                a.pending.as_deref().context("edited audition")?,
                frames,
                |i| bar(step * 6000 + i),
            );
            self.click(&format!("sampler-step-{step}"));
            let hit = self.rt.state.sampler.steps[step].expect("programmed step");
            assert_eq!((hit.pad, hit.velocity, hit.repeats), (pad, velocity, 1));
        }
        assert_eq!(self.rt.state.sampler.steps.iter().flatten().count(), 2);
        Ok(())
    }

    fn write(&mut self, wav: &Path) -> Result<()> {
        self.choose("import", wav)?;
        let imported = self.rt.state.song.doc().clone();
        let original = &imported.tracks()[0].clips()[0];
        assert_eq!(self.rt.state.selected().unwrap().id(), original.id());
        assert_eq!(self.rt.state.song.ctl.undo_stack().undo_len(), 1);
        let clip = format!("clip-{}", original.id());
        self.click("arrange-sounds");
        self.click("sounds-add");
        let before = self.rt.state.song.doc().clone();
        assert!(before.tracks()[1].clips().is_empty());
        self.click(&clip);
        self.slice()?;
        self.program()?;
        assert!(Arc::ptr_eq(&before, self.rt.state.song.doc()));
        assert_eq!(self.rt.state.song.ctl.undo_stack().undo_len(), 2);
        self.click("sampler-print-bar");
        assert_eq!(self.rt.state.position, 7680);
        assert_eq!(self.rt.state.song.ctl.undo_stack().undo_len(), 3);
        assert!(self.rt.state.song.doc().tracks()[1].clips().is_empty());
        self.click(&clip);
        self.click("arrange-slice");
        assert!(
            self.caption("sampler-midi-result")
                .contains("no kit linked")
        );
        self.click("sampler-midi-groove");
        assert!(self.rt.find("notes-grid").is_some());
        let song = &self.rt.state.song;
        assert_eq!(song.ctl.undo_stack().undo_len(), 4);
        assert_eq!(&song.doc().tracks()[0].clips()[0], original);
        assert_eq!(
            song.doc().tracks()[1].native_instrument(),
            before.tracks()[1].native_instrument()
        );
        let a = &self.rt.state.sampler;
        assert!(a.reverse[4] && a.cuts.is_some() && a.steps.iter().flatten().count() == 2);
        self.click("menu-file");
        self.click("menu-save");
        ensure!(self.rt.state.saving.is_some(), "{}", self.rt.state.notice);
        session::settle_save(&mut self.rt);
        Ok(())
    }

    fn reopen(&mut self, path: &Path) -> Result<()> {
        let old = self.rt.state.session_id;
        self.choose("open-project", path)?;
        assert_ne!(old, self.rt.state.session_id);
        assert_eq!(self.rt.state.song.ctl.undo_stack().undo_len(), 0);
        let id = self.rt.state.song.doc().tracks()[0].clips()[0].id();
        self.click(&format!("clip-{id}"));
        self.click("arrange-slice");
        self.click("inline-sampler-kit");
        let a = &self.rt.state.sampler;
        assert!(a.cuts.is_none() && !a.reverse[4] && a.pending.is_none());
        assert_eq!(a.velocity, 127);
        assert!(a.steps == super::ordered());
        self.click("sampler-bank-pad-4");
        check_pcm(
            self.rt
                .state
                .sampler
                .pending
                .as_deref()
                .context("fresh pad")?,
            12_000,
            |i| source(48_000 + i),
        );
        Ok(())
    }
}

fn run(root: &Path, phase: &str) -> Result<Value> {
    let project = root.join("Chops.rizz");
    let wav = root.join("Pulses.wav");
    let writing = phase == "write";
    let initial = if writing {
        write_wav(&wav)?;
        Controller::create(&project)?
    } else {
        Controller::create(&root.join("Empty.rizz"))?
    };
    let original = rizz_persist::paths::hash_file(&wav)?;
    let mut studio = Studio::new(Score::load(&initial, true)?);
    studio.null_explicit = true;
    ensure!(studio.null && studio.target.is_some() && studio.song.clips == 0);
    let size = (1600., 960.);
    let spec = AppSpec::without_init("Studio", size, crate::view);
    let mut rt = crate::studio_input(spec, studio).headless_runtime(size, Env::new(true, 1.));
    rt.window_focus(true);
    rt.frame(0.);
    rt.settle_all();
    let mut journey = Journey { rt, actions: 0 };
    if writing {
        journey.write(&wav)?;
    } else {
        journey.reopen(&project)?;
    }
    let s = &journey.rt.state;
    ensure!(s.null && s.null_explicit && s.song.ctl.source() == project);
    ensure!(!s.song.ctl.undo_stack().is_dirty(), "{}", s.notice);
    ensure!(
        s.song.ctl.warnings().is_empty(),
        "{:?}",
        s.song.ctl.warnings()
    );
    assert_eq!(rizz_persist::paths::hash_file(&wav)?, original);
    let doc = s.song.doc();
    assert_eq!((doc.tracks().len(), s.song.clips), (2, 3));
    let (audio, forge) = (&doc.tracks()[0], &doc.tracks()[1]);
    assert_eq!((audio.clips().len(), forge.clips().len()), (2, 1));
    let (input, print, take) = (&audio.clips()[0], &audio.clips()[1], &forge.clips()[0]);
    assert_eq!((input.start().get(), input.end().get()), (0, 7680));
    assert_eq!((print.start().get(), print.end().get()), (7680, 11_520));
    assert!(s.song.events(print).is_empty() && print.media() != input.media());
    let input_pcm = s.song.ctl.native_audio(input.media()).context("source")?;
    let print_pcm = s.song.ctl.native_audio(print.media()).context("print")?;
    check_pcm(&input_pcm, 192_000, source);
    check_pcm(&print_pcm, 96_000, bar);
    assert!(rizz_engine::forge_score::live_midi(forge));
    let slot = forge.native_instrument().context("Forge instrument")?;
    ensure!(slot.enabled);
    let patch: Value = serde_json::from_str(&slot.patch_json)?;
    let grid = Controller::editable_midi_grid(forge, take)?;
    assert_eq!((take.start().get(), take.end().get()), (7680, 15_360));
    assert_eq!((grid.bars, grid.notes.len()), (2, 16));
    // 25 frames per tick: the edited fifth end rounds from 60,128 to 2,405.
    let edge = |i: i64| if i == 5 { 2405 } else { 480 * i };
    for (i, note) in grid.notes.iter().enumerate() {
        assert_eq!((note.key, note.velocity), (60 + i as u8, 127));
        let i = i as i64;
        assert_eq!(
            (note.start, note.start + note.duration),
            (edge(i), edge(i + 1))
        );
    }
    eprintln!(
        "{phase}: {} actions, clean; 192000 source frames, 2 steps → 96000 stereo frames, 16 cuts → 16 Forge notes; temporary steps now {}",
        journey.actions,
        s.sampler.steps.iter().flatten().count()
    );
    let clips = [input, print, take].map(|c| (c.id(), c.media()));
    Ok(json!({
        "project": rizz_persist::paths::hash_file(&project)?,
        "source": original,
        "tracks": [audio.id(), forge.id()],
        "clips": clips,
        "instrument": slot.id,
        "patch": patch,
    }))
}
