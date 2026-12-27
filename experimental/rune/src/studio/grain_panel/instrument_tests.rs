use super::super::texture::{self, Field};
use super::*;
use crate::workspace_ui::{Host, Intent};
use std::fs;

#[test]
fn phrase_preserves_rests_and_rounds_absolute_beat_edges() -> Result<()> {
    let phrase = notes("- 60 64 - 67", 48_000, 120.)?;
    assert_eq!(
        phrase
            .iter()
            .map(|n| (n.pitch, n.start, n.end))
            .collect::<Vec<_>>(),
        [
            (60, 24_000, 48_000),
            (64, 48_000, 72_000),
            (67, 96_000, 120_000)
        ]
    );
    let uneven = notes("36 84 60", 44_100, 123.)?;
    assert_eq!(uneven[2].end, 64_537);
    for rejected in ["", "- -", "60 x 62", "35", "85", "440", "0"] {
        assert!(notes(rejected, 48_000, 120.).is_err());
    }
    assert!(notes(&"60 ".repeat(60), 48_000, 120.).is_ok());
    assert!(notes(&"60 ".repeat(61), 48_000, 120.).is_err());
    assert!(notes(&"60 ".repeat(65), 48_000, 180.).is_err());
    Ok(())
}

#[test]
fn grain_phrase_accents_preserve_plain_velocity_and_rests() -> Result<()> {
    let phrase = notes("60:1 60:127 - 60 67:96", 48_000, 120.)?;
    assert_eq!(phrase.len(), 4);
    assert_eq!(phrase[0].velocity, 1. / 127.);
    assert_eq!(phrase[1].velocity, 1.);
    assert_eq!((phrase[2].start, phrase[2].velocity), (72_000, 0.65));
    assert_eq!((phrase[3].pitch, phrase[3].velocity), (67, 96. / 127.));
    for invalid in ["60:0", "60:128", "60:", "60:1:2", "-:96", "85:96"] {
        assert!(notes(invalid, 48_000, 120.).is_err(), "{invalid}");
    }
    Ok(())
}

fn selected_project() -> Result<Studio> {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/afterglow/Afterglow.rizz.json");
    mount(crate::Score::load(&path, true)?)
}

fn mount(song: crate::Score) -> Result<Studio> {
    mount_studio(Studio::new(song))
}

fn mount_studio(mut s: Studio) -> Result<Studio> {
    s.switch(crate::Page::Arrange);
    s.layout = Default::default();
    s.select_clip(0, 0);
    workspace::open(&mut s);
    s.emit(Intent::ActivateTab {
        tab: workspace::Panel::Grains.key().into(),
    });
    assert!(workspace::mounted(&s, workspace::Panel::Grains));
    super::super::reference(&mut s);
    let reference = s.grain_panel.revision;
    start(&mut s, reference, false)?;
    start(&mut s, reference, true)?;
    assert!(!s.grain_panel.instrument.busy());
    project::request(&mut s);
    let until = Instant::now() + Duration::from_secs(15);
    while s.grain_panel.loader.waiting() {
        project::poll(&mut s);
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    }
    Ok(s)
}

fn print_fixture(root: &Path) -> Result<Studio> {
    fixture_with(root, |_| 2048)
}

fn fixture_with(root: &Path, sample: impl Fn(i32) -> i16) -> Result<Studio> {
    fixture_frames(root, |i| [sample(i)])
}

fn fixture_frames<const N: usize>(root: &Path, frame: impl Fn(i32) -> [i16; N]) -> Result<Studio> {
    let path = crate::Controller::create(&root.join("Song.rizz"))?;
    let mut song = crate::Score::load(&path, true)?;
    let source = root.join("Source.wav");
    write_fixture_audio(&source, frame)?;
    let track = song.doc().tracks()[0].id();
    song.ctl.import_audio(&source, track, 0)?;
    song.reindex();
    let mut s = mount(song)?;
    s.grain_panel.instrument.phrase.text = "60".into();
    Ok(s)
}

fn write_fixture_audio<const N: usize>(
    source: &Path,
    frame: impl Fn(i32) -> [i16; N],
) -> Result<()> {
    let mut wav = hound::WavWriter::create(
        source,
        hound::WavSpec {
            channels: N.try_into()?,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )?;
    for i in 0..48_000 {
        for sample in frame(i) {
            wav.write_sample(sample)?;
        }
    }
    wav.finalize()?;
    Ok(())
}

fn finish_prepare(s: &mut Studio) -> Result<()> {
    let revision = s.grain_panel.revision;
    start(s, revision, false)?;
    let job = s
        .grain_panel
        .instrument
        .job
        .take()
        .context("Missing prepare job")?;
    finish(s, job)?;
    assert!(s.grain_panel.instrument.ready.is_some());
    Ok(())
}

fn grain_runtime(s: Studio) -> rune::Runtime<Studio> {
    let mut rt = rune::Runtime::new(
        s,
        |s, cx: &mut rune::Cx<Studio>| super::super::view(s, cx, 760., 520.),
        (760., 520.),
        rune::Env::new(true, 1.),
    );
    rt.frame(0.016);
    rt
}

// Studio adopts only the clean generation that it opened. Importing before
// constructing Studio would exercise the Save As chooser instead of Save.
fn save_fixture(root: &Path) -> Result<Studio> {
    let path = crate::Controller::create(&root.join("Song.rizz"))?;
    let mut s = Studio::new(crate::Score::load(&path, true)?);
    assert!(s.target.is_some());
    s.paths.local = root.join("profile");
    let source = root.join("Source.wav");
    write_fixture_audio(&source, |_| [2048])?;
    let track = s.song.doc().tracks()[0].id();
    s.song.ctl.import_audio(&source, track, 0)?;
    s.song.reindex();
    assert!(s.song.ctl.undo_stack().is_dirty());
    mount_studio(s)
}

fn fixture_at_rate(
    root: &Path,
    frames: usize,
    rate: u32,
    sample: impl Fn(usize) -> i16,
) -> Result<Studio> {
    let path = crate::Controller::create(&root.join("Song.rizz"))?;
    let mut song = crate::Score::load(&path, true)?;
    let source = root.join("Source.wav");
    let mut wav = hound::WavWriter::create(
        &source,
        hound::WavSpec {
            channels: 1,
            sample_rate: rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )?;
    for i in 0..frames {
        wav.write_sample(sample(i))?;
    }
    wav.finalize()?;
    let track = song.doc().tracks()[0].id();
    song.ctl.import_audio(&source, track, 0)?;
    song.reindex();
    let mut s = mount(song)?;
    s.grain_panel.instrument.phrase.text = "60".into();
    Ok(s)
}

fn print_job(s: &mut Studio) -> Result<Job> {
    let revision = s.grain_panel.revision;
    start(s, revision, true)?;
    s.grain_panel
        .instrument
        .job
        .take()
        .context("Missing print job")
}

#[test]
fn grain_print_velocity_scales_the_same_dry_cloud_without_retiming() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = print_fixture(folder.path())?;
    let mut render = |phrase: &str| -> Result<Vec<f32>> {
        s.grain_panel.instrument.phrase.text = phrase.into();
        let Output::Printed(file, _) = print_job(&mut s)?.handle.join().unwrap()? else {
            anyhow::bail!("Expected a published print");
        };
        let mut wav = hound::WavReader::open(file.import_path()?)?;
        Ok(wav
            .samples::<f32>()
            .collect::<std::result::Result<_, _>>()?)
    };
    let soft = render("60:48")?;
    let accent = render("60:96")?;
    assert_eq!(soft.len(), accent.len());
    assert!(soft.iter().any(|x| x.abs() > 1e-4));
    for (a, b) in soft.iter().zip(accent) {
        assert!((2. * a - b).abs() < 1e-6);
    }
    Ok(())
}

#[test]
fn fresh_studio_tap_sounds_about_50_ms_into_the_gate() -> Result<()> {
    // The constant crop isolates onset from silence in the source. Use the
    // actual keys worker so a panel override of the pack density is covered.
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = print_fixture(folder.path())?;
    let revision = s.grain_panel.revision;
    start(&mut s, revision, false)?;
    let job = s.grain_panel.instrument.job.take().unwrap();
    let Output::Prepared(mut voice) = job.handle.join().unwrap()? else {
        anyhow::bail!("Expected a prepared keys voice");
    };
    let rate = f64::from(job.stamp.rate);
    let frames = (GATE.as_secs_f64() * rate).round() as usize;
    let (mut left, mut right) = (vec![0.; frames], vec![0.; frames]);
    voice.note_on(60, VELOCITY);
    voice.render(&mut left, &mut right);
    let first = left
        .iter()
        .position(|&x| x.abs() > 1e-6)
        .context("Silent until key release")?;
    let ms = first as f64 * 1000. / rate;
    assert!((49.0..=51.0).contains(&ms), "First signal at {ms} ms");
    Ok(())
}

fn adjust(s: &mut Studio, field: Field, value: f32) {
    let revision = s.grain_panel.revision;
    texture::set(s, revision, field, value);
}

#[test]
fn grain_presets_recall_all_five_after_restart_and_retire_keys() -> Result<()> {
    use rune::{Cx, Env, Runtime};
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let launch = || -> Result<Runtime<Studio>> {
        let mut s = selected_project()?;
        s.paths.local = folder.path().join("profile");
        let mut rt = Runtime::new(
            s,
            |s, cx: &mut Cx<Studio>| super::super::view(s, cx, 760., 320.),
            (760., 320.),
            Env::new(true, 1.),
        );
        rt.frame(0.016);
        Ok(rt)
    };
    let values = |s: &Studio| {
        let c = s.grain_panel.capture.as_ref().unwrap();
        let Origin::Clip { texture, .. } = &c.origin else {
            unreachable!()
        };
        [
            texture.size_ms,
            texture.density,
            texture.pitch,
            c.preview.position,
            c.preview.spray,
        ]
    };
    let span = |s: &Studio| {
        let c = s.grain_panel.capture.as_ref().unwrap();
        let Origin::Clip { crop, .. } = &c.origin else {
            unreachable!()
        };
        crop.current
    };
    let mut rt = launch()?;
    let original = rt.state.song.doc().clone();
    let revision = rt.state.grain_panel.revision;
    start(&mut rt.state, revision, false)?;
    let job = rt.state.grain_panel.instrument.job.take().unwrap();
    rt.click("grain-preset-vocal");
    rt.frame(0.016);
    assert_eq!(values(&rt.state), [110., 18., 0., 0.45, 0.12]);
    assert_eq!(rt.state.grain_panel.revision, revision + 1);
    finish(&mut rt.state, job)?;
    assert!(rt.state.grain_panel.instrument.ready.is_none());
    rt.click("grain-preset-scatter");
    rt.frame(0.016);
    assert_eq!(values(&rt.state), [28., 32., 0., 0.02, 0.18]);
    rt.update(|s, _| adjust(s, Field::Pitch, -7.5));
    rt.frame(0.016);
    rt.click("grain-presets");
    rt.frame(0.016);
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("grain-preset-name"));
    rt.paste("Soft shards");
    rt.frame(0.016);
    rt.click("grain-preset-save");
    rt.frame(0.016);
    assert!(rt.find("grain-preset-load-0").is_some());
    assert!(std::sync::Arc::ptr_eq(&original, rt.state.song.doc()));
    drop(rt);

    let mut rt = launch()?;
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let original = span(&rt.state);
    rt.click("grain-start-more");
    rt.frame(0.016);
    let crop = span(&rt.state);
    assert_ne!(crop, original);
    let revision = rt.state.grain_panel.revision;
    start(&mut rt.state, revision, false)?;
    let job = rt.state.grain_panel.instrument.job.take().unwrap();
    finish(&mut rt.state, job)?;
    play(&mut rt.state, revision, 60)?;
    assert!(rt.state.grain_panel.instrument.gate.is_some());
    rt.click("grain-presets");
    rt.frame(0.016);
    rt.click("grain-preset-load-0");
    rt.frame(0.016);
    assert_eq!(values(&rt.state), [28., 32., -7.5, 0.02, 0.18]);
    assert_eq!(span(&rt.state), crop);
    assert!(rt.state.grain_panel.instrument.gate.is_none());
    assert!(rt.state.grain_panel.instrument.ready.is_none());
    rt.click("grain-preset-init");
    rt.frame(0.016);
    assert_eq!(values(&rt.state), [80., 20., 0., 0.5, 0.]);
    assert_eq!(span(&rt.state), crop);
    rt.click("grain-reset");
    rt.frame(0.016);
    assert_eq!(span(&rt.state), original);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
    rt.click("grain-reference");
    rt.frame(0.016);
    assert!(rt.find("grain-preset-bar").is_none());
    Ok(())
}

fn fresh_tap(s: &mut Studio, pitch: u8) -> Result<Vec<f32>> {
    let revision = s.grain_panel.revision;
    start(s, revision, false)?;
    let job = s
        .grain_panel
        .instrument
        .job
        .take()
        .context("Missing keys job")?;
    let Output::Prepared(mut voice) = job.handle.join().unwrap()? else {
        anyhow::bail!("Expected a keys voice");
    };
    let frames = job.stamp.rate as usize / 5;
    let (mut left, mut right) = (vec![0.; frames], vec![0.; frames]);
    voice.note_on(pitch, VELOCITY);
    voice.render(&mut left, &mut right);
    Ok(left)
}

#[test]
fn texture_worker_changes_onset_duration_and_pitch_in_keys_and_print() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    // Positive throughout to isolate spawn timing, varying to expose pitch.
    let mut s = fixture_with(folder.path(), |i| 1024 + (i % 64) as i16 * 32)?;
    let rate = s.song.ctl.render_rate() as usize;
    adjust(&mut s, Field::Density, 8.);
    adjust(&mut s, Field::Size, 20.);
    let unity = fresh_tap(&mut s, 60)?;
    let first = unity
        .iter()
        .position(|x| x.abs() > 1e-6)
        .context("No grain")?;
    let last = unity.iter().rposition(|x| x.abs() > 1e-6).unwrap();
    let ms = |i: usize| i as f64 * 1000. / rate as f64;
    assert!((124.0..=126.0).contains(&ms(first)), "onset {}", ms(first));
    assert!((144.0..=146.0).contains(&ms(last)), "end {}", ms(last));
    adjust(&mut s, Field::Pitch, 24.);
    let shifted = fresh_tap(&mut s, 60)?;
    assert_ne!(unity, shifted);
    assert_eq!(
        shifted,
        fresh_tap(&mut s, 72)?,
        "+36 should saturate at +24 st"
    );
    let job = print_job(&mut s)?;
    let Output::Printed(file, _) = job.handle.join().unwrap()? else {
        anyhow::bail!("Expected a published print");
    };
    let mut wav = hound::WavReader::open(file.import_path()?)?;
    let printed = wav
        .samples::<f32>()
        .step_by(2)
        .take(shifted.len())
        .collect::<std::result::Result<Vec<_>, _>>()?;
    assert_eq!(printed, shifted, "fresh monitor and dry print diverged");
    Ok(())
}

#[test]
fn texture_edit_preserves_gate_and_invalidates_old_jobs_and_reset_callbacks() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = print_fixture(folder.path())?;
    let doc = s.song.doc().clone();
    let revision = s.grain_panel.revision;
    start(&mut s, revision, false)?;
    let job = s.grain_panel.instrument.job.take().unwrap();
    finish(&mut s, job)?;
    play(&mut s, revision, 60)?;
    assert!(s.grain_panel.instrument.gate.is_some());
    let gate = s.grain_panel.instrument.gate;
    let epoch = s.grain_panel.instrument.monitor_epoch;
    adjust(&mut s, Field::Pitch, -12.);
    adjust(&mut s, Field::Size, 125.);
    adjust(&mut s, Field::Density, 40.);
    let values = s.grain_panel.instrument.published.unwrap();
    s.grain_panel.texture_edit = Some(texture::Edit::Drag(Field::Pitch, 8.));
    publish_controls(&mut s);
    assert_eq!(s.grain_panel.instrument.published.unwrap()[3], 8.);
    s.grain_panel.texture_edit = None;
    publish_controls(&mut s);
    assert_eq!(s.grain_panel.instrument.published, Some(values));
    assert_eq!([values[0], values[1], values[3]], [125., 40., -12.]);
    assert_eq!(s.grain_panel.instrument.gate, gate);
    assert_eq!(s.grain_panel.instrument.monitor_epoch, epoch);
    assert!(ready(&s));
    interrupt(&mut s);
    let revision = s.grain_panel.revision;
    start(&mut s, revision, false)?;
    adjust(&mut s, Field::Density, 4.);
    let job = s.grain_panel.instrument.job.take().unwrap();
    finish(&mut s, job)?;
    assert!(s.grain_panel.instrument.ready.is_none());
    let job = print_job(&mut s)?;
    adjust(&mut s, Field::Size, 500.);
    finish(&mut s, job)?;
    assert!(!s.song.ctl.browser_import_active());
    assert!(s.notice.contains("import skipped"));
    let stale = s.grain_panel.revision;
    super::super::reset(&mut s);
    texture::set(&mut s, stale, Field::Size, 1.);
    let capture = s.grain_panel.capture.as_ref().unwrap();
    let Origin::Clip { texture, .. } = &capture.origin else {
        unreachable!()
    };
    assert_eq!(
        (texture.size_ms, texture.density, texture.pitch),
        (80., 20., 0.)
    );
    assert!(capture.preview.voices.is_empty());
    assert!(std::sync::Arc::ptr_eq(&doc, s.song.doc()));
    Ok(())
}

fn narrow_tab(s: Studio, target: &str) -> rune::Runtime<Studio> {
    use rune::{AppSpec, Env, Key, KeyEvent};
    let before = s.song.doc().clone();
    let size = (760., 320.);
    let mut rt = AppSpec {
        on_key: Some(crate::studio_key),
        ..AppSpec::without_init("Studio", size, crate::view)
    }
    .with_state(s)
    .on_key_capture(crate::studio_key_capture)
    .modifier_keys()
    .headless_runtime(size, Env::new(true, 1.));
    rt.frame(0.);
    rt.settle_all();
    rt.update(|_, tx| tx.focus("wui-tab-grains", true));
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("wui-tab-grains"));
    let tab = KeyEvent::from(Key::Tab);
    rt.key(tab.clone());
    rt.key_up(tab);
    rt.frame(0.016);
    rt.settle_all();
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some(target));
    let prepare = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some("grain-prepare"))
        .unwrap();
    assert_eq!(prepare.disabled, target == "grain-phrase");
    assert!(workspace::mounted(&rt.state, workspace::Panel::Grains));
    assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
    rt
}

#[test]
fn narrow_compose_tab_enters_verified_grains_without_starting_a_job() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = print_fixture(folder.path())?;
    s.paths.local = folder.path().join("profile");
    let rt = narrow_tab(s, "grain-prepare");
    assert!(!rt.state.grain_panel.instrument.busy() && !ready(&rt.state));
    Ok(())
}

#[test]
fn narrow_tab_reveals_editable_phrase_when_output_is_lost() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = print_fixture(folder.path())?;
    s.paths.local = folder.path().join("profile");
    s.lost = true;
    s.grain_panel.instrument.phrase = TextEdit::default();
    let mut rt = narrow_tab(s, "grain-phrase");
    rt.paste("64 - 67");
    rt.frame(0.016);
    assert_eq!(rt.state.grain_panel.instrument.phrase.text, "64 - 67");
    assert!(!rt.state.grain_panel.instrument.busy() && !ready(&rt.state));
    assert!(
        rt.elements()
            .iter()
            .any(|e| !e.exiting && e.key.as_deref() == Some("grain-print") && !e.disabled)
    );
    Ok(())
}

#[test]
fn narrow_tab_enters_phrase_while_prepare_is_pending() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = print_fixture(folder.path())?;
    s.paths.local = folder.path().join("profile");
    let revision = s.grain_panel.revision;
    start(&mut s, revision, false)?;
    // No poll: the preparation still owns the worker slot even if finished.
    let mut rt = narrow_tab(s, "grain-phrase");
    let job = rt.state.grain_panel.instrument.job.take().unwrap();
    assert!(matches!(job.handle.join().unwrap()?, Output::Prepared(_)));
    assert!(!ready(&rt.state));
    Ok(())
}

#[test]
fn mounted_grains_load_audition_and_print_from_laptop_and_desktop() -> Result<()> {
    for size in [(1366., 768.), (1920., 1080.)] {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let mut s = print_fixture(folder.path())?;
        s.paths.local = folder.path().join("profile");
        s.grain_panel.instrument.phrase = TextEdit::default();
        // Poll mirrors the stopped transport into the editor. Let the null
        // driver acknowledge the seek before consuming the pending UI frames.
        s.seek(1920);
        let until = Instant::now() + Duration::from_secs(5);
        while s.song.ctl.telemetry().position_ticks != 1920 {
            ensure!(
                Instant::now() < until,
                "{size:?}: seek failed: {}",
                s.notice
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        let before = s.song.doc().clone();
        let mut rt = rune::Runtime::new(s, crate::view, size, rune::Env::new(true, 1.));
        rt.poll = Some(crate::poll);
        rt.frame(0.);
        rt.settle_all();
        rt.click("grain-sources");
        rt.frame(0.016);
        assert!(rt.find("grain-route").is_some());
        assert!(rt.state.grain_panel.capture.is_none());
        rt.click("grain-selected-clip");
        let deadline = Instant::now() + Duration::from_secs(20);
        let pump = |rt: &mut rune::Runtime<Studio>| {
            rt.frame(0.016);
            assert!(Instant::now() < deadline, "{size:?}: {}", rt.state.notice);
            std::thread::sleep(Duration::from_millis(4));
        };
        while rt.state.grain_panel.loader.waiting() {
            pump(&mut rt);
        }
        rt.frame(0.016);
        rt.settle_all();
        let disabled = |rt: &rune::Runtime<Studio>, key: &str| {
            rt.elements()
                .into_iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                .unwrap()
                .disabled
        };
        assert!(disabled(&rt, "grain-note-60"));
        assert!(disabled(&rt, "grain-print"));
        assert!(rt.elements().iter().any(|e| {
            e.key.as_deref() == Some("grain-print-status")
                && e.text
                    .as_deref()
                    .is_some_and(|t| t.contains("Example") && t.contains("new track at playhead"))
        }));
        rt.click("grain-prepare");
        while !ready(&rt.state) {
            pump(&mut rt);
        }
        rt.frame(0.016);
        rt.click("grain-note-60");
        assert!(rt.state.grain_panel.instrument.gate.is_some());
        assert!(!rt.state.playing);
        assert!(rt.state.grain_panel.instrument.phrase.text.is_empty());
        rt.click("grain-use-phrase");
        rt.frame(0.016);
        assert!(!disabled(&rt, "grain-print"));
        assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
        let playhead = rt
            .state
            .frame
            .as_ref()
            .context("Missing transport snapshot")?
            .position_ticks;
        assert_eq!(playhead, 1920, "{size:?}");
        assert_eq!(rt.state.position, playhead, "{size:?}");
        rt.click("grain-print");
        assert!(rt.state.grain_panel.instrument.printing());
        while super::super::print_pending(&rt.state) {
            pump(&mut rt);
        }
        assert_eq!(
            rt.state.song.doc().tracks().len(),
            before.tracks().len() + 1
        );
        assert_eq!(
            rt.state.selected().unwrap().start().get(),
            playhead,
            "{size:?}"
        );
        assert!(!rt.state.playing);
    }
    Ok(())
}

#[test]
fn mounted_phrase_fix_enables_print_without_preparing_keys() -> Result<()> {
    let mut rt = rune::Runtime::new(
        selected_project()?,
        |s, cx: &mut rune::Cx<Studio>| super::super::view(s, cx, 760., 320.),
        (760., 320.),
        rune::Env::new(true, 1.),
    );
    rt.frame(0.);
    rt.click("grain-phrase");
    rt.frame(0.016);
    rt.paste("60:");
    rt.frame(0.016);
    let print = |rt: &rune::Runtime<Studio>| {
        rt.elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some("grain-print"))
            .unwrap()
    };
    assert!(print(&rt).disabled);
    assert!(print(&rt).help.unwrap().contains("velocity"));
    rt.paste("96");
    rt.frame(0.016);
    assert_eq!(rt.state.grain_panel.instrument.phrase.text, "60:96");
    assert!(!print(&rt).disabled);
    assert!(!ready(&rt.state) && !rt.state.grain_panel.instrument.busy());
    Ok(())
}

#[test]
fn texture_compact_controls_support_drag_exact_entry_and_reset() -> Result<()> {
    use rune::{Cx, Env, Key, KeyEvent, Runtime};
    let mut rt = Runtime::new(
        selected_project()?,
        |s, cx: &mut Cx<Studio>| super::super::view(s, cx, 760., 320.),
        (760., 320.),
        Env::new(true, 1.),
    );
    rt.frame(0.016);
    let press = |rt: &mut Runtime<Studio>, key| {
        let event = KeyEvent::from(key);
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
    };
    let label = |rt: &Runtime<Studio>, key: &str| {
        rt.elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .and_then(|e| e.text)
            .unwrap_or_else(|| panic!("Missing {key}"))
    };
    for key in [
        "grain-size",
        "grain-density-value",
        "grain-pitch",
        "grain-reset",
        "grain-prepare",
        "grain-note-72",
        "grain-phrase",
        "grain-print",
        "grain-donor-next",
        "grain-donor-print",
        "grain-onset",
    ] {
        let [x, y, w, h] = rt.presented(key).unwrap().0;
        assert!(
            x >= 0. && y >= 0. && w > 0. && h > 0. && x + w <= 760. && y + h <= 320.,
            "{key}"
        );
    }
    let old = rt.state.grain_panel.revision;
    let [x, y, w, _] = rt.presented("grain-density").unwrap().0;
    rt.pointer_down(x + w / 2., y + 22.);
    rt.pointer_move(x + 1., y + 22.);
    rt.frame(0.016);
    assert_eq!(old, rt.state.grain_panel.revision);
    rt.pointer_up(x + 1., y + 22.);
    rt.frame(0.016);
    assert_eq!(label(&rt, "grain-density-readout"), "4 grains/s");
    assert!(label(&rt, "grain-onset").contains("250.0 ms"));
    rt.click("grain-pitch-value");
    rt.frame(0.016);
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("grain-pitch-entry"));
    rt.paste("-7.5 st");
    press(&mut rt, Key::Enter);
    assert_eq!(label(&rt, "grain-pitch-readout"), "-7.5 st");
    press(&mut rt, Key::Up);
    assert_eq!(label(&rt, "grain-pitch-readout"), "-6.5 st");
    press(&mut rt, Key::Enter);
    rt.frame(0.016);
    rt.paste("25");
    press(&mut rt, Key::Enter);
    assert!(rt.state.grain_panel.texture_edit.is_some());
    press(&mut rt, Key::Escape);
    assert_eq!(label(&rt, "grain-pitch-readout"), "-6.5 st");
    rt.click("grain-reset");
    rt.frame(0.016);
    assert_eq!(label(&rt, "grain-pitch-readout"), "0 st");
    assert!(label(&rt, "grain-onset").contains("50.0 ms"));
    rt.click("grain-reference");
    rt.frame(0.016);
    assert!(rt.find("grain-texture").is_none());
    Ok(())
}

fn assert_print_guard(s: &mut Studio, tx: &mut Tx) {
    let session = s.session_id;
    let epoch = s.grain_panel.instrument.monitor_epoch;
    s.request(crate::Transition::Open(s.song.ctl.source().to_owned()), tx);
    assert_eq!(session, s.session_id);
    assert!(s.prompt.is_none() && s.notice.contains("Grains print"));
    s.allow_close = true;
    assert!(matches!(
        crate::session::close_request(s, tx),
        rune::CloseResponse::Defer
    ));
    assert!(!s.allow_close);
    assert!(matches!(
        crate::session::quit_request(s, tx),
        rune::QuitResponse::Defer
    ));
    assert!(s.prompt.is_none());
    assert!(super::super::print_pending(s));
    assert_eq!(s.grain_panel.instrument.monitor_epoch, epoch);
}

#[test]
fn save_discloses_unprinted_grain_edits_and_keeps_the_preview_intact() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = save_fixture(folder.path())?;
    adjust(&mut s, Field::Size, 172.);
    s.grain_panel.instrument.phrase.text = "60 64 - 67".into();
    let original = s.song.doc().clone();
    let source = s.song.ctl.source().to_owned();
    let mut rt = rune::Runtime::new(s, crate::view, (1440., 900.), rune::Env::new(true, 1.));
    rt.frame(0.);
    assert!(rt.state.target.is_some(), "Save requires the opened target");
    rt.update(|s, tx| s.save_current(tx));
    crate::session::settle_save(&mut rt);
    assert!(
        rt.state.notice.contains("Grain preview is temporary"),
        "{}",
        rt.state.notice
    );
    assert!(rt.state.notice.contains("Print WAV"));
    assert!(std::sync::Arc::ptr_eq(&original, rt.state.song.doc()));
    assert_eq!(rt.state.grain_panel.instrument.phrase.text, "60 64 - 67");
    let reopened = crate::Score::load(&source, true)?;
    assert_eq!(reopened.doc().tracks().len(), original.tracks().len());
    assert_eq!(reopened.doc().media(), original.media());
    assert!(Recipe::recall(reopened.doc(), &reopened.doc().tracks()[0].clips()[0]).is_err());
    let saved = fs::read(&source)?;
    let sibling = folder.path().join("Session Copy.rizz");
    rt.update(|s, tx| assert!(crate::session::publish_as(s, tx, &sibling, false)));
    project::poll(&mut rt.state);
    assert!(rt.state.grain_preview_edited());
    assert_eq!(rt.state.grain_panel.instrument.phrase.text, "60 64 - 67");
    assert_eq!(fs::read(&source)?, saved);
    assert!(!rt.state.song.ctl.undo_stack().is_dirty());
    rt.update(|s, tx| s.request(crate::Transition::Close, tx));
    rt.frame(0.016);
    assert!(rt.find("grain-keep-editing").is_some());
    assert!(rt.find("grain-discard-preview").is_some());
    rt.click("grain-keep-editing");
    rt.frame(0.016);
    assert!(rt.state.prompt.is_none() && rt.state.grain_preview_edited());
    assert!(!rt.state.allow_close);
    Ok(())
}

#[test]
fn grain_copy_refusal_preserves_owner_and_blocks_publication_during_print() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = print_fixture(folder.path())?;
    s.paths.local = folder.path().join("profile");
    adjust(&mut s, Field::Size, 172.);
    s.grain_panel.instrument.phrase.text = "60 64 - 67".into();
    let before = s.song.doc().clone();
    let original = s.song.ctl.source().to_owned();
    let bytes = fs::read(&original)?;
    let occupied = folder.path().join("Other.rizz");
    let destination = folder.path().join("After Print.rizz");
    let other = crate::Controller::create(&occupied)?;
    let other_bytes = fs::read(&other)?;
    let mut rt = rune::Runtime::new(s, crate::view, (1280., 720.), rune::Env::new(true, 1.));

    // A failed picker choice must not adopt another file or discard the draft.
    rt.update(|s, tx| assert!(!crate::session::publish_as(s, tx, &occupied, false)));
    assert_eq!(fs::read(&other)?, other_bytes);
    assert_eq!(rt.state.song.ctl.source(), original);
    assert!(rt.state.grain_preview_edited());
    assert!(
        rt.state
            .grain_panel
            .capture
            .as_ref()
            .unwrap()
            .current(&rt.state)
    );

    // Hold the job in its normal slot. A fast worker may finish before the
    // second chooser returns, but only the Studio poll can consume it.
    let revision = rt.state.grain_panel.revision;
    start(&mut rt.state, revision, true)?;
    assert!(super::super::print_pending(&rt.state));
    rt.update(|s, tx| assert!(!crate::session::publish_as(s, tx, &destination, false)));
    assert!(rt.state.notice.contains("Wait for the Grain print"));
    assert!(!destination.exists());
    assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(fs::read(&original)?, bytes);

    let job = rt.state.grain_panel.instrument.job.take().unwrap();
    let done = finish_print_import(&mut rt.state, job)?;
    let printed = rt
        .state
        .song
        .doc()
        .tracks()
        .iter()
        .find_map(|t| t.clip(done.clip))
        .context("Missing printed take")?;
    let recipe = Recipe::recall(rt.state.song.doc(), printed)?;
    assert_eq!(recipe.size_ms, 172.);
    assert!(matches!(recipe.performance, Performance::Phrase(ref text) if text == "60 64 - 67"));
    assert_eq!(fs::read(&other)?, other_bytes);
    Ok(())
}

#[test]
fn stale_grain_save_as_cannot_publish_or_rebind_after_edit_and_undo() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = print_fixture(folder.path())?;
    s.paths.local = folder.path().join("profile");
    let original = s.song.ctl.source().to_owned();
    let bytes = fs::read(&original)?;
    let copy = folder.path().join("Stale Copy.rizz");
    let before = s.song.doc().clone();
    s.grain_panel.instrument.phrase.text = "60 64 - 67".into();
    assert!(super::super::save_as_blocker(&s).is_none());
    let mut rt = rune::Runtime::new(s, crate::view, (1280., 720.), rune::Env::new(true, 1.));
    // Another edit completes while the destination chooser owns focus.
    rt.state
        .song
        .ctl
        .rename_track(before.tracks()[0].id(), "Temporary")?;
    assert!(rt.state.song.ctl.undo()?);
    assert!(std::sync::Arc::ptr_eq(rt.state.song.doc(), &before));
    rt.update(|s, tx| assert!(!crate::session::publish_as(s, tx, &copy, false)));
    assert!(rt.state.notice.contains("Grain source changed"));
    assert_eq!(rt.state.song.ctl.source(), original);
    assert_eq!(fs::read(&original)?, bytes);
    assert!(!copy.exists());
    assert_eq!(rt.state.grain_panel.instrument.phrase.text, "60 64 - 67");
    assert!(rt.state.song.ctl.redo()?);
    Ok(())
}

#[test]
fn saving_during_new_requires_a_separate_grain_discard_decision() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = save_fixture(folder.path())?;
    let original = s.song.ctl.source().to_owned();
    let next = folder.path().join("Next.rizz");
    let session = s.session_id;
    s.grain_panel.instrument.phrase.text = "60 64 - 67".into();
    let size = (1280., 720.);
    let mut rt = crate::studio_input(crate::AppSpec::without_init("Studio", size, crate::view), s)
        .headless_runtime(size, rune::Env::new(true, 1.));
    rt.window_focus(true);
    rt.frame(0.);
    let action = crate::Transition::New(next.clone(), None);
    rt.update(|s, tx| s.request(action.clone(), tx));
    rt.frame(0.016);
    assert!(rt.find("save-and-continue").is_some());
    assert!(
        rt.state.target.is_some(),
        "Save before New must be in place"
    );
    rt.click("save-and-continue");
    rt.frame(0.016);
    assert!(!rt.state.song.ctl.undo_stack().is_dirty());
    assert!(rt.state.grain_preview_edited());
    assert!(rt.find("grain-discard-preview").is_some());
    assert!(!next.exists());
    let saved = fs::read(&original)?;
    rt.update(|s, tx| {
        assert!(matches!(
            crate::session::quit_request(s, tx),
            rune::QuitResponse::Defer
        ));
        assert!(s.prompt.as_ref() == Some(&action));
    });
    rt.key(rune::KeyEvent::from(rune::Key::Escape));
    rt.key_up(rune::KeyEvent::from(rune::Key::Escape));
    rt.frame(0.016);
    assert!(rt.state.prompt.is_none());
    assert_eq!(rt.state.session_id, session);
    assert_eq!(rt.state.grain_panel.instrument.phrase.text, "60 64 - 67");
    assert!(!next.exists());
    rt.update(|s, tx| s.request(action.clone(), tx));
    rt.frame(0.016);
    rt.click("grain-discard-preview");
    rt.frame(0.016);
    assert!(next.is_file());
    assert_ne!(rt.state.session_id, session);
    assert_eq!(fs::read(original)?, saved);
    assert!(!rt.state.grain_preview_edited());
    Ok(())
}

#[test]
fn grains_example_phrase_is_explicit_and_print_reopens_as_audio() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = print_fixture(folder.path())?;
    s.paths.local = folder.path().join("profile");
    s.grain_panel.instrument.phrase = TextEdit::default();
    s.position = 1920;
    let before = s.song.doc().clone();
    let mut rt = rune::Runtime::new(
        s,
        |s, cx: &mut rune::Cx<Studio>| super::super::view(s, cx, 760., 320.),
        (760., 320.),
        rune::Env::new(true, 1.),
    );
    rt.frame(0.016);
    rt.click("grain-use-phrase");
    rt.frame(0.016);
    assert_eq!(
        rt.state.grain_panel.instrument.phrase.text,
        "60:48 60:112 - 67"
    );
    assert!(!rt.state.grain_panel.instrument.busy() && !ready(&rt.state));
    assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
    rt.click("grain-print");
    assert!(rt.state.grain_panel.instrument.busy());
    let deadline = Instant::now() + Duration::from_secs(15);
    // Stop at the handoff so even a fast import can't elide this transition.
    rt.update(assert_print_guard);
    while rt.state.grain_panel.instrument.busy() {
        rt.update(|s, tx| {
            workspace::sync(s, tx);
        });
        assert!(Instant::now() < deadline, "{}", rt.state.notice);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(rt.state.song.ctl.browser_import_active());
    rt.state.switch(crate::Page::Tracks);
    rt.update(assert_print_guard);
    rt.poll = Some(crate::poll);
    while rt.state.song.ctl.browser_import_active() {
        rt.frame(0.016);
        assert!(Instant::now() < deadline, "{}", rt.state.notice);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        rt.state.song.doc().tracks().len(),
        before.tracks().len() + 1
    );
    let id = rt.state.selected().context("Expected printed clip")?.id();
    // A later browser job must not inherit the print's transition guard.
    browser::start_file_import(
        &mut rt.state,
        &folder.path().join("Source.wav"),
        None,
        0,
        browser::ImportDestination::Arrange,
    );
    assert!(rt.state.song.ctl.browser_import_active());
    rt.update(|s, tx| s.request(crate::Transition::Close, tx));
    assert!(matches!(rt.state.prompt, Some(crate::Transition::Close)));
    rt.state.song.ctl.cancel_browser_import();
    rt.state.prompt = None;
    let saved = folder.path().join("Printed.rizz");
    rt.state.song.ctl.save_as(&saved)?;
    drop(rt);
    let reopened = crate::Score::load(&saved, true)?;
    let clip = reopened
        .doc()
        .tracks()
        .iter()
        .find_map(|t| t.clip(id))
        .context("Missing print")?;
    assert_eq!(clip.start().get(), 1920);
    let pcm = reopened
        .ctl
        .native_audio(clip.media())
        .context("Offline print")?;
    assert!(pcm.channel(0).iter().any(|v| v.abs() > 0.001));
    Ok(())
}

fn finish_print_import(
    s: &mut Studio,
    job: Job,
) -> Result<rizzdaw_rune::controller::BrowserImportDone> {
    use rizzdaw_rune::controller::BrowserImportPoll;
    finish(s, job)?;
    let until = Instant::now() + Duration::from_secs(15);
    loop {
        match s.song.ctl.poll_browser_import() {
            BrowserImportPoll::Running => {
                assert!(Instant::now() < until);
                std::thread::sleep(Duration::from_millis(5));
            }
            BrowserImportPoll::Finished(result) => return result.map_err(anyhow::Error::msg),
            BrowserImportPoll::None => anyhow::bail!("No import: {}", s.notice),
        }
    }
}

fn recall_take(s: &mut Studio, id: ClipId) -> Result<()> {
    let track = s
        .song
        .doc()
        .tracks()
        .iter()
        .position(|t| t.clip(id).is_some())
        .context("Missing take")?;
    s.select_clip(track, 0);
    assert_eq!(s.selected().unwrap().id(), id);
    super::super::load(s);
    project::recall(s);
    let until = Instant::now() + Duration::from_secs(15);
    while s.grain_panel.loader.waiting() {
        project::poll(s);
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}

#[test]
fn collected_grain_recipe_reprints_exact_pcm_in_one_undoable_take() -> Result<()> {
    verify_moved_take(None)
}

#[test]
#[ignore = "requires the separately built pre-recipe CP4c witness"]
fn grain_recipe_survives_legacy_reader_edit() -> Result<()> {
    let reader = std::env::var_os("RIZZ_TEST_LEGACY_READER").context("explicit reader required")?;
    verify_moved_take(Some(Path::new(&reader)))
}

fn verify_moved_take(legacy: Option<&Path>) -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let original = folder.path().join("Original");
    fs::create_dir(&original)?;
    let mut s = fixture_with(&original, |i| 1024 + (i % 64) as i16 * 32)?;
    let source = s.song.doc().tracks()[0].clips()[0].id();
    let capture = s.grain_panel.capture.as_mut().context("Missing source")?;
    let Origin::Clip { crop, .. } = &mut capture.origin else {
        anyhow::bail!("Expected project source");
    };
    crop.current = Span {
        start: 2400,
        end: 38400,
    };
    capture.preview.position = 0.375;
    capture.preview.spray = 0.25;
    adjust(&mut s, Field::Pitch, 7.);
    adjust(&mut s, Field::Size, 55.);
    adjust(&mut s, Field::Density, 32.);
    s.grain_panel.instrument.phrase.text = "60:48 - 67:112 -".into();
    s.position = 1920;
    let job = print_job(&mut s)?;
    let done = finish_print_import(&mut s, job)?;
    let expected = [
        (source, 0, fs::read(original.join("Source.wav"))?),
        (done.clip, 1920, fs::read(&done.path)?),
    ];
    let printed = s
        .song
        .doc()
        .track(done.track)
        .unwrap()
        .clip(done.clip)
        .unwrap();
    let pcm = s
        .song
        .ctl
        .native_audio(printed.media())
        .context("Offline print")?;
    assert!(pcm.channel(0).iter().any(|v| v.abs() > 0.001));
    let channels = pcm.channels().to_vec();
    let rate = pcm.sample_rate();
    drop(pcm);
    let saved = original.join("Printed.rizz");
    s.song.ctl.save_as(&saved)?;
    drop(s);

    // Collect from disk, so an unsaved in-memory import cannot mask a bad save.
    let collected = crate::Score::load(&saved, true)?
        .ctl
        .collect_copy(folder.path())?;
    let moved = folder.path().join("Moved");
    fs::rename(collected.parent().unwrap(), &moved)?;
    fs::rename(&original, folder.path().join("Offline"))?;
    assert!(!collected.exists() && !done.path.exists());
    let mut input = moved.join(collected.file_name().unwrap());
    if let Some(reader) = legacy {
        ensure!(
            reader.is_absolute() && reader.is_file(),
            "Invalid legacy reader"
        );
        let result = std::process::Command::new(reader)
            .arg(&input)
            .arg("org.rizzdaw.grain.v1")
            .status()?;
        ensure!(result.success(), "Legacy edit failed");
        input = moved.join("LegacyResave.rizz");
    }
    let reopened = crate::Score::load(&input, true)?;
    for (id, start, bytes) in expected {
        let clip = reopened
            .doc()
            .tracks()
            .iter()
            .find_map(|t| t.clip(id))
            .context("Missing moved clip")?;
        assert_eq!(clip.start().get(), start);
        let media = &reopened.doc().media()[&clip.media()];
        let local = moved
            .join(media.path_relative().context("Missing relative path")?)
            .canonicalize()?;
        assert!(local.starts_with(moved.canonicalize()?));
        assert!(fs::read(local)? == bytes, "Collected WAV changed");
        let audio = reopened
            .ctl
            .native_audio(clip.media())
            .context("Offline moved clip")?;
        if id == done.clip {
            assert_eq!(audio.sample_rate(), rate);
            assert!(audio.channels() == channels.as_slice(), "Print PCM changed");
        }
    }

    // Reloading the verified source starts a fresh edit, not the printed recipe.
    let mut fresh = mount(reopened)?;
    assert!(fresh.grain_panel.instrument.phrase.text.is_empty());
    assert!(!ready(&fresh));
    let capture = fresh
        .grain_panel
        .capture
        .as_ref()
        .context("Source failed verification")?;
    let Origin::Clip { crop, texture, .. } = &capture.origin else {
        anyhow::bail!("Expected moved project source");
    };
    assert_eq!(
        crop.current,
        Span {
            start: 0,
            end: 48_000
        }
    );
    assert_eq!(*texture, Texture::default());
    let saved_tempo = fresh.song.doc().tempo().get();
    // A slower tempo overextends this full-length fixed clip. Exercise
    // that refusal, then make a legal tempo edit before recalling the take.
    let unchanged = fresh.song.doc().clone();
    let err = fresh.song.ctl.set_tempo(saved_tempo * 0.8).unwrap_err();
    assert!(err.to_string().contains("Fixed audio"), "{err}");
    assert!(std::sync::Arc::ptr_eq(&unchanged, fresh.song.doc()));
    fresh.song.ctl.set_tempo(saved_tempo * 1.25)?;
    assert_ne!(fresh.song.doc().tempo().get(), saved_tempo);
    let before = fresh.song.doc().clone();
    recall_take(&mut fresh, done.clip)?;
    assert!(
        !fresh.grain_preview_edited(),
        "a recalled, untouched print needs no discard decision"
    );
    let c = fresh
        .grain_panel
        .capture
        .as_ref()
        .context("Recipe failed verification")?;
    let Origin::Clip {
        crop,
        texture,
        selection,
        ..
    } = &c.origin
    else {
        anyhow::bail!("Expected recalled source")
    };
    assert_eq!(selection.recipe.as_ref().unwrap().tick, 1920);
    assert_eq!(
        crop.current,
        Span {
            start: 2400,
            end: 38400
        }
    );
    assert_eq!(
        (texture.pitch, texture.density, texture.size_ms),
        (7., 32., 55.)
    );
    assert_eq!((c.preview.position, c.preview.spray), (0.375, 0.25));
    assert_eq!(fresh.grain_panel.instrument.phrase.text, "60:48 - 67:112 -");
    assert_eq!(phrase_tempo(&fresh)?, saved_tempo);
    assert!(!ready(&fresh));
    assert!(std::sync::Arc::ptr_eq(&before, fresh.song.doc()));
    fresh.position = 3840;
    let job = print_job(&mut fresh)?;
    let take = finish_print_import(&mut fresh, job)?;
    assert_ne!(take.clip, done.clip);
    let after = fresh.song.doc().clone();
    let clip = after.track(take.track).unwrap().clip(take.clip).unwrap();
    assert_eq!(clip.start().get(), 3840);
    assert_eq!(Recipe::recall(&after, clip)?.source_clip, source);
    let audio = fresh
        .song
        .ctl
        .native_audio(clip.media())
        .context("Offline reprint")?;
    assert_eq!(audio.sample_rate(), rate);
    assert!(
        audio.channels() == channels.as_slice(),
        "Reprint changed PCM"
    );
    assert!(fresh.song.ctl.undo()?);
    assert!(std::sync::Arc::ptr_eq(&before, fresh.song.doc()));
    assert!(fresh.song.ctl.redo()?);
    assert!(std::sync::Arc::ptr_eq(&after, fresh.song.doc()));
    assert!(
        fresh
            .song
            .ctl
            .native_audio(clip.media())
            .unwrap()
            .channels()
            == channels.as_slice()
    );
    Ok(())
}

#[test]
fn mounted_grain_recall_edits_an_independent_take() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = print_fixture(folder.path())?;
    let job = print_job(&mut s)?;
    let first = finish_print_import(&mut s, job)?;
    s.song.reindex();
    let track = s
        .song
        .doc()
        .tracks()
        .iter()
        .position(|t| t.id() == first.track)
        .unwrap();
    s.select_clip(track, 0);
    super::super::load(&mut s);
    s.grain_panel.instrument.phrase = TextEdit::default();
    let mut rt = rune::Runtime::new(
        s,
        |s, cx: &mut rune::Cx<Studio>| super::super::view(s, cx, 760., 520.),
        (760., 520.),
        rune::Env::new(true, 1.),
    );
    rt.frame(0.016);
    assert!(rt.find("grain-recall").is_some());
    rt.click("grain-recall");
    let s = &mut rt.state;
    let until = Instant::now() + Duration::from_secs(15);
    while s.grain_panel.loader.waiting() {
        project::poll(s);
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(s.grain_panel.instrument.phrase.text, "60");
    adjust(s, Field::Pitch, 12.);
    s.grain_panel.instrument.phrase = TextEdit::new("60:32 - 62");
    let job = print_job(s)?;
    let second = finish_print_import(s, job)?;
    let doc = s.song.doc();
    let old = doc.track(first.track).unwrap().clip(first.clip).unwrap();
    let new = doc.track(second.track).unwrap().clip(second.clip).unwrap();
    assert_eq!(Recipe::recall(doc, old)?.pitch, 0.);
    assert_eq!(Recipe::recall(doc, new)?.pitch, 12.);
    assert_ne!(old.media(), new.media());
    assert!(
        s.song.ctl.native_audio(old.media()).unwrap().channels()
            != s.song.ctl.native_audio(new.media()).unwrap().channels()
    );
    Ok(())
}

#[test]
fn grain_orphan_source_collects_and_offline_recall_preserves_pcm() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let root = folder.path().join("Original");
    fs::create_dir(&root)?;
    let mut s = print_fixture(&root)?;
    let source = s.selected().unwrap().id();
    let media = s.selected().unwrap().media();
    let job = print_job(&mut s)?;
    let take = finish_print_import(&mut s, job)?;
    let print = s
        .song
        .doc()
        .track(take.track)
        .unwrap()
        .clip(take.clip)
        .unwrap()
        .media();
    let pcm = s.song.ctl.native_audio(print).unwrap().channels().to_vec();
    s.song.ctl.delete_clip(source)?;
    let copy = s.song.ctl.collect_copy(folder.path())?;
    drop(s);
    let moved = folder.path().join("Moved");
    fs::rename(copy.parent().unwrap(), &moved)?;
    fs::rename(root, folder.path().join("Offline"))?;
    let path = moved.join(copy.file_name().unwrap());
    let mut s = mount(crate::Score::load(&path, true)?)?;
    let local = moved.join(s.song.doc().media()[&media].path_relative().unwrap());
    recall_take(&mut s, take.clip)?;
    assert!(s.grain_panel.capture.is_some());
    drop(s);
    fs::rename(&local, moved.join("Quarantined.wav"))?;
    for wrong in [false, true] {
        if wrong {
            fs::write(&local, b"not the source")?;
        }
        let mut s = mount(crate::Score::load(&path, true)?)?;
        let before = s.song.doc().clone();
        recall_take(&mut s, take.clip)?;
        assert!(s.grain_panel.capture.is_none());
        assert!(s.grain_panel.loader.status().is_some());
        assert!(s.song.ctl.native_audio(media).is_none());
        assert!(s.song.ctl.native_audio(print).unwrap().channels() == pcm.as_slice());
        assert!(std::sync::Arc::ptr_eq(&before, s.song.doc()));
    }
    let original_project = fs::read(&path)?;
    let mut repair = rizzdaw_rune::controller::relink::Repair::inspect(&path)?
        .context("Missing recipe dependency must be repairable")?;
    assert_eq!(repair.issues().len(), 1);
    assert!(repair.locate(0, &local).is_err());
    repair.locate(0, &moved.join("Quarantined.wav"))?;
    fs::rename(moved.join("Quarantined.wav"), moved.join("Withheld.wav"))?;
    assert!(repair.publish(48_000).is_err());
    assert!(fs::read(&path)? == original_project);
    fs::rename(moved.join("Withheld.wav"), moved.join("Quarantined.wav"))?;
    let sibling = repair.publish(48_000)?;
    assert_ne!(sibling, path);
    let mut repaired = mount(crate::Score::load(&sibling, true)?)?;
    recall_take(&mut repaired, take.clip)?;
    assert!(repaired.grain_panel.capture.is_some());
    assert!(repaired.song.ctl.native_audio(print).unwrap().channels() == pcm.as_slice());
    assert!(fs::read(&path)? == original_project);
    drop(repaired);
    fs::rename(&local, moved.join("Rejected.wav"))?;
    fs::rename(moved.join("Quarantined.wav"), &local)?;
    let mut restored = mount(crate::Score::load(&path, true)?)?;
    recall_take(&mut restored, take.clip)?;
    assert!(restored.grain_panel.capture.is_some());
    assert!(restored.song.ctl.native_audio(print).unwrap().channels() == pcm.as_slice());
    Ok(())
}

#[test]
fn failed_grain_recall_after_source_replacement_preserves_prior_playable_state() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = print_fixture(folder.path())?;
    let print_job = print_job(&mut s)?;
    let done = finish_print_import(&mut s, print_job)?;
    let print_media = s
        .song
        .doc()
        .track(done.track)
        .and_then(|t| t.clip(done.clip))
        .context("Missing print")?
        .media();
    let printed_pcm = s
        .song
        .ctl
        .native_audio(print_media)
        .context("Offline print")?
        .channels()
        .to_vec();
    let printed_bytes = fs::read(&done.path)?;
    recall_take(&mut s, done.clip)?;
    finish_prepare(&mut s)?;
    assert!(ready(&s));
    let document = s.song.doc().clone();
    let undo_len = s.song.ctl.undo_stack().undo_len();
    let (recipe, crop_before, texture_before, phrase_before) = {
        let capture = s.grain_panel.capture.as_ref().context("Missing recall")?;
        let Origin::Clip {
            crop,
            texture,
            selection,
            ..
        } = &capture.origin
        else {
            anyhow::bail!("Expected recalled clip");
        };
        (
            selection.recipe.as_ref().unwrap().clone(),
            crop.current,
            *texture,
            s.grain_panel.instrument.phrase.text.clone(),
        )
    };

    let source = folder.path().join("Source.wav");
    let mut replaced = fs::read(&source)?;
    let last = replaced.len() - 1;
    replaced[last] ^= 0x5a;
    fs::write(&source, &replaced)?;
    project::recall(&mut s);
    let until = Instant::now() + Duration::from_secs(15);
    while s.grain_panel.loader.waiting() {
        project::poll(&mut s);
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(s.grain_panel.loader.status().is_some());

    let capture = s
        .grain_panel
        .capture
        .as_ref()
        .context("Failed recall destroyed the prior capture")?;
    let Origin::Clip {
        crop,
        texture,
        selection,
        ..
    } = &capture.origin
    else {
        anyhow::bail!("Expected recalled clip");
    };
    assert!(std::sync::Arc::ptr_eq(
        &recipe,
        selection.recipe.as_ref().unwrap()
    ));
    assert_eq!(crop.current, crop_before);
    assert_eq!(*texture, texture_before);
    assert_eq!(s.grain_panel.instrument.phrase.text, phrase_before);
    assert!(ready(&s), "failed recall destroyed the prepared keys");
    assert!(std::sync::Arc::ptr_eq(&document, s.song.doc()));
    assert_eq!(s.song.ctl.undo_stack().undo_len(), undo_len);
    assert!(s.song.ctl.native_audio(print_media).unwrap().channels() == printed_pcm.as_slice());
    assert_eq!(fs::read(&done.path)?, printed_bytes);
    Ok(())
}

#[test]
fn mounted_cancel_pending_recall_preserves_prior_sound_and_blocks_stale_worker() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = print_fixture(folder.path())?;
    let print_job = print_job(&mut s)?;
    let done = finish_print_import(&mut s, print_job)?;
    recall_take(&mut s, done.clip)?;
    finish_prepare(&mut s)?;
    assert!(ready(&s));
    let first_recipe = {
        let capture = s
            .grain_panel
            .capture
            .as_ref()
            .context("Missing first recall")?;
        let Origin::Clip { selection, .. } = &capture.origin else {
            anyhow::bail!("Expected recalled clip");
        };
        selection.recipe.as_ref().unwrap().clone()
    };
    let document = s.song.doc().clone();
    let undo_len = s.song.ctl.undo_stack().undo_len();
    let printed_pcm = s
        .song
        .ctl
        .native_audio(
            s.song
                .doc()
                .track(done.track)
                .and_then(|t| t.clip(done.clip))
                .context("Missing print")?
                .media(),
        )
        .context("Offline print")?
        .channels()
        .to_vec();
    let printed_bytes = fs::read(&done.path)?;
    let mut rt = grain_runtime(s);
    assert!(rt.find("grain-recall").is_some());
    rt.click("grain-recall");
    rt.frame(0.016);
    assert!(rt.state.grain_panel.loader.waiting());
    rt.update(|s, _| {
        project::poll(s);
    });
    assert!(rt.state.grain_panel.loader.waiting());
    assert!(ready(&rt.state));
    rt.click("grain-recall-cancel");
    rt.frame(0.016);
    assert!(!rt.state.grain_panel.loader.waiting());
    assert!(ready(&rt.state), "cancel retired the prepared keys");
    assert!(std::sync::Arc::ptr_eq(&document, rt.state.song.doc()));

    // Let the canceled decode finish before asking for a fresh recall. The
    // first fresh poll must discard that stale worker, not install it.
    std::thread::sleep(Duration::from_millis(100));
    rt.click("grain-recall");
    rt.frame(0.016);
    rt.update(|s, _| {
        project::poll(s);
    });
    assert!(rt.state.grain_panel.loader.waiting());
    assert!(ready(&rt.state), "stale canceled recall replaced the sound");
    {
        let capture = rt
            .state
            .grain_panel
            .capture
            .as_ref()
            .context("Missing preserved capture")?;
        let Origin::Clip { selection, .. } = &capture.origin else {
            anyhow::bail!("Expected recalled clip");
        };
        assert!(std::sync::Arc::ptr_eq(
            &first_recipe,
            selection.recipe.as_ref().unwrap()
        ));
    }

    rt.update(|s, _| {
        project::poll(s);
    });
    let until = Instant::now() + Duration::from_secs(15);
    while rt.state.grain_panel.loader.waiting() {
        rt.update(|s, _| {
            project::poll(s);
        });
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    }
    let capture = rt
        .state
        .grain_panel
        .capture
        .as_ref()
        .context("Missing fresh recall")?;
    let Origin::Clip { selection, .. } = &capture.origin else {
        anyhow::bail!("Expected recalled clip");
    };
    assert!(!std::sync::Arc::ptr_eq(
        &first_recipe,
        selection.recipe.as_ref().unwrap()
    ));
    assert!(rt.state.grain_panel.instrument.ready.is_none());
    assert!(std::sync::Arc::ptr_eq(&document, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), undo_len);
    assert!(
        rt.state
            .song
            .ctl
            .native_audio(
                rt.state
                    .song
                    .doc()
                    .track(done.track)
                    .and_then(|t| t.clip(done.clip))
                    .context("Missing print")?
                    .media(),
            )
            .unwrap()
            .channels()
            == printed_pcm.as_slice()
    );
    assert_eq!(fs::read(&done.path)?, printed_bytes);
    Ok(())
}

#[test]
fn successful_grain_recall_replaces_prior_state_only_after_verification() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = print_fixture(folder.path())?;
    let first_job = print_job(&mut s)?;
    let first = finish_print_import(&mut s, first_job)?;
    recall_take(&mut s, first.clip)?;
    finish_prepare(&mut s)?;
    assert!(ready(&s));
    let first_recipe = {
        let capture = s
            .grain_panel
            .capture
            .as_ref()
            .context("Missing first recall")?;
        let Origin::Clip { selection, .. } = &capture.origin else {
            anyhow::bail!("Expected recalled clip");
        };
        selection.recipe.as_ref().unwrap().clone()
    };
    let document = s.song.doc().clone();
    let undo_len = s.song.ctl.undo_stack().undo_len();
    let first_bytes = fs::read(&first.path)?;

    project::recall(&mut s);
    assert!(s.grain_panel.loader.waiting());
    project::poll(&mut s);
    assert!(s.grain_panel.loader.waiting());
    let pending_capture = s
        .grain_panel
        .capture
        .as_ref()
        .context("Verified replacement hid the prior capture")?;
    let Origin::Clip { selection, .. } = &pending_capture.origin else {
        anyhow::bail!("Expected recalled clip");
    };
    assert!(std::sync::Arc::ptr_eq(
        &first_recipe,
        selection.recipe.as_ref().unwrap()
    ));
    assert!(ready(&s), "verified replacement hid the prepared keys");

    let until = Instant::now() + Duration::from_secs(15);
    while s.grain_panel.loader.waiting() {
        project::poll(&mut s);
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(s.grain_panel.loader.status().is_none());
    let capture = s
        .grain_panel
        .capture
        .as_ref()
        .context("Missing replacement")?;
    let Origin::Clip { selection, .. } = &capture.origin else {
        anyhow::bail!("Expected recalled clip");
    };
    assert_eq!(selection.clip, first.clip);
    assert!(!std::sync::Arc::ptr_eq(
        &first_recipe,
        selection.recipe.as_ref().unwrap()
    ));
    assert!(
        s.grain_panel.instrument.ready.is_none(),
        "replacement inherited the prior prepared keys"
    );
    assert!(std::sync::Arc::ptr_eq(&document, s.song.doc()));
    assert_eq!(s.song.ctl.undo_stack().undo_len(), undo_len);
    assert_eq!(fs::read(&first.path)?, first_bytes);
    Ok(())
}

#[test]
fn grain_legacy_future_and_corrupt_recipes_keep_the_wav_on_resave() -> Result<()> {
    use print::recipe::KEY;
    use rizz_persist::container;
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = print_fixture(folder.path())?;
    let job = print_job(&mut s)?;
    let take = finish_print_import(&mut s, job)?;
    let track = s
        .song
        .doc()
        .tracks()
        .iter()
        .position(|t| t.id() == take.track)
        .unwrap();
    let media = s.song.doc().tracks()[track].clips()[0].media();
    let pcm = s.song.ctl.native_audio(media).unwrap().channels().to_vec();
    let saved = folder.path().join("Take.rizz");
    s.song.ctl.save_as(&saved)?;
    drop(s);
    let bytes = container::decode(&fs::read(saved)?)?;
    for case in ["legacy", "future", "corrupt"] {
        let mut wire: serde_json::Value = serde_json::from_slice(&bytes)?;
        let clip = &mut wire["project"]["tracks"][track]["clips"][0];
        assert_eq!(clip[KEY]["schema"], 1);
        match case {
            "legacy" => {
                clip.as_object_mut().unwrap().remove(KEY);
            }
            "future" => {
                clip[KEY] = serde_json::json!({"schema":42,"opaque":[1,"keep"]});
            }
            _ => clip[KEY]["recipe"]["pitch"] = 11.into(),
        }
        let expected = clip.get(KEY).cloned();
        let test = folder.path().join(format!("{case}.rizz"));
        fs::write(&test, container::encode(&serde_json::to_vec(&wire)?)?)?;
        let mut song = crate::Score::load(&test, true)?;
        let clip = &song.doc().tracks()[track].clips()[0];
        assert!(Recipe::recall(song.doc(), clip).is_err());
        assert!(song.ctl.native_audio(media).unwrap().channels() == pcm.as_slice());
        let resaved = folder.path().join(format!("{case}-saved.rizz"));
        song.ctl.save_as(&resaved)?;
        let wire: serde_json::Value =
            serde_json::from_slice(&container::decode(&fs::read(resaved)?)?)?;
        assert_eq!(
            wire["project"]["tracks"][track]["clips"][0].get(KEY),
            expected.as_ref()
        );
    }
    Ok(())
}

#[test]
fn grain_saved_midi_snapshot_reprints_after_donor_deletion() -> Result<()> {
    use rizzdaw_rune::controller::MidiNote;
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = print_fixture(folder.path())?;
    let owner = s.song.ctl.add_track("Notes")?;
    let id = s.song.ctl.record_midi(
        owner,
        0,
        vec![MidiNote {
            start: 240,
            duration: 480,
            key: 62,
            velocity: 93,
        }],
    )?;
    s.song.reindex();
    let mut s = mount(s.song)?;
    let revision = s.grain_panel.revision;
    donor::choose(&mut s, revision);
    assert_eq!(donor::target(&s), Some((owner, id)));
    start_for(&mut s, revision, Some(PrintSource::Region(owner, id)))?;
    let job = s
        .grain_panel
        .instrument
        .job
        .take()
        .context("Missing donor job")?;
    let take = finish_print_import(&mut s, job)?;
    let print = s
        .song
        .doc()
        .track(take.track)
        .unwrap()
        .clip(take.clip)
        .unwrap()
        .media();
    let pcm = s.song.ctl.native_audio(print).unwrap().channels().to_vec();
    s.song.ctl.delete_clip(id)?;
    let saved = folder.path().join("Snapshot.rizz");
    s.song.ctl.save_as(&saved)?;
    drop(s);
    let mut s = mount(crate::Score::load(&saved, true)?)?;
    recall_take(&mut s, take.clip)?;
    assert_eq!(donor::target(&s), Some((owner, id)));
    assert!(donor::snapshot(&s).is_some());
    let revision = s.grain_panel.revision;
    start_for(&mut s, revision, Some(PrintSource::Region(owner, id)))?;
    let job = s
        .grain_panel
        .instrument
        .job
        .take()
        .context("Missing snapshot job")?;
    let take = finish_print_import(&mut s, job)?;
    let second = s
        .song
        .doc()
        .track(take.track)
        .unwrap()
        .clip(take.clip)
        .unwrap()
        .media();
    assert_ne!(second, print);
    assert!(s.song.ctl.native_audio(second).unwrap().channels() == pcm.as_slice());
    Ok(())
}

#[test]
fn printed_wav_imports_from_family_folder_at_captured_playhead() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = print_fixture(folder.path())?;
    let legacy = folder.path().join("Grain Prints");
    fs::write(&legacy, b"reserved")?;
    let before = s.song.doc().clone();
    s.position = 1920;
    let job = print_job(&mut s)?;
    s.position = 7680;
    let done = finish_print_import(&mut s, job)?;
    assert!(done.created_track);
    let clip = s
        .song
        .doc()
        .track(done.track)
        .unwrap()
        .clip(done.clip)
        .unwrap();
    assert_eq!(clip.start().get(), 1920);
    let media = &s.song.doc().media()[&clip.media()];
    let rel = media.path_relative().unwrap();
    assert!(rel.starts_with(&format!("Rune Media {}/Grain ", before.meta().id)));
    assert_eq!(done.path, folder.path().join(rel).canonicalize()?);
    assert_eq!(fs::read(legacy)?, b"reserved");
    assert!(s.song.ctl.undo()?);
    assert!(std::sync::Arc::ptr_eq(s.song.doc(), &before));
    assert!(done.path.is_file());
    Ok(())
}

#[test]
fn mounted_grain_print_rejects_unresolved_forge_draft_before_render() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = print_fixture(folder.path())?;
    let track = s.song.ctl.add_forge_track("Gold Finch")?;
    s.song.reindex();
    crate::forge::open_first_editor(&mut s);
    crate::forge::stop_audition(&mut s);
    assert!(crate::forge::select_for_editor(&mut s, track, "Ballast"));
    let mut rt = reload_grain_panel(s)?;
    // Adding Forge writes its own compatibility pattern to the same family
    // folder. A rejected print must neither publish nor disturb existing files.
    let dir = folder
        .path()
        .join(format!("Rune Media {}", rt.state.song.doc().meta().id));
    let inventory = || -> std::io::Result<std::collections::BTreeMap<_, _>> {
        fs::read_dir(&dir)?
            .map(|entry| {
                let entry = entry?;
                Ok((entry.file_name(), fs::read(entry.path())?))
            })
            .collect()
    };
    let before = inventory()?;
    assert!(crate::forge::pending(&rt.state));
    assert_print_blocked(&mut rt, "Forge")?;
    assert!(crate::forge::pending(&rt.state));
    let after = inventory()?;
    assert_eq!(
        before.keys().collect::<Vec<_>>(),
        after.keys().collect::<Vec<_>>()
    );
    for (name, bytes) in before {
        assert!(bytes == after[&name], "Blocked print changed {name:?}");
    }
    Ok(())
}

fn reload_grain_panel(mut s: Studio) -> Result<rune::Runtime<Studio>> {
    s.switch(crate::Page::Arrange);
    workspace::open(&mut s);
    workspace::activate_editor(&mut s, workspace::Panel::Grains);
    assert!(workspace::mounted(&s, workspace::Panel::Grains));
    s.select_clip(0, 0);
    project::request(&mut s);
    let until = Instant::now() + Duration::from_secs(15);
    while s.grain_panel.loader.waiting() {
        project::poll(&mut s);
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    }
    ensure!(
        s.grain_panel
            .capture
            .as_ref()
            .is_some_and(|c| c.current(&s)),
        "Audio source failed to reload"
    );
    let mut rt = rune::Runtime::new(
        s,
        |s, cx: &mut rune::Cx<Studio>| super::super::view(s, cx, 760., 320.),
        (760., 320.),
        rune::Env::new(true, 1.),
    );
    rt.frame(0.);
    Ok(rt)
}

fn assert_print_blocked(rt: &mut rune::Runtime<Studio>, owner: &str) -> Result<()> {
    let before = rt.state.song.doc().clone();
    let button = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some("grain-print"))
        .context("Missing print button")?;
    assert!(button.disabled && button.help.is_some_and(|h| h.contains(owner)));
    // A stale enabled callback must also refuse the action.
    let revision = rt.state.grain_panel.revision;
    assert!(
        start(&mut rt.state, revision, true)
            .unwrap_err()
            .to_string()
            .contains(owner)
    );
    if let Some((track, clip)) = donor::target(&rt.state) {
        let button = rt
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some("grain-donor-print"))
            .context("Missing region print button")?;
        assert!(button.disabled && button.help.is_some_and(|h| h.contains(owner)));
        let request = PrintSource::Region(track, clip);
        assert!(
            start_for(&mut rt.state, revision, Some(request))
                .unwrap_err()
                .to_string()
                .contains(owner)
        );
    }
    assert!(!rt.state.grain_panel.instrument.busy());
    assert!(!rt.state.song.ctl.browser_import_active());
    assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[test]
fn mounted_grain_print_keeps_published_wav_if_strings_draft_appears() -> Result<()> {
    check_strings_handoff(false)
}

#[test]
fn mounted_grain_region_checks_strings_at_handoff_and_retry() -> Result<()> {
    check_strings_handoff(true)
}

fn check_strings_handoff(region: bool) -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = print_fixture(folder.path())?;
    if region {
        let midi = s.song.ctl.add_track("Donor")?;
        s.song.ctl.record_midi(
            midi,
            0,
            vec![rizzdaw_rune::controller::MidiNote {
                start: 0,
                duration: 960,
                key: 60,
                velocity: 96,
            }],
        )?;
    }
    let snapshot = s.song.doc().clone();
    let track = s.song.ctl.add_manifold_track(&snapshot)?;
    s.song.reindex();
    let before = s.song.doc().clone();
    let lane = before
        .tracks()
        .iter()
        .position(|t| t.id() == track)
        .unwrap();
    let mut rt = reload_grain_panel(s)?;
    if region {
        rt.click("grain-donor-next");
        rt.frame(0.016);
        rt.click("grain-donor-print");
        assert!(rt.state.grain_panel.instrument.printing_region());
    } else {
        rt.click("grain-print");
    }
    // No worker poll until the draft is staged and the same clip reselected.
    // Neither the revision nor the handoff stamp alone detects this conflict.
    rt.update(|s, tx| {
        s.select_track(lane);
        crate::native_part::discovery::stage(s, "Glass Bow").unwrap();
        s.select_clip(0, 0);
        assert!(crate::native_part::draft_pending(s));
        assert!(
            s.grain_panel
                .instrument
                .job
                .as_ref()
                .unwrap()
                .stamp
                .current(s)
        );
        tx.instant();
    });
    let until = Instant::now() + Duration::from_secs(15);
    while rt.state.grain_panel.instrument.busy() {
        rt.update(|s, tx| {
            poll_job(s, tx);
            tx.instant();
        });
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    }
    rt.frame(0.016);
    let notice = &rt.state.notice;
    assert!(
        notice.contains("Rune Media")
            && notice.contains("import skipped")
            && notice.contains("Strings"),
        "{notice}"
    );
    let dir = folder
        .path()
        .join(format!("Rune Media {}", before.meta().id));
    assert!(
        fs::read_dir(dir)?
            .filter_map(|entry| entry.ok())
            .any(|e| e.path().extension().is_some_and(|x| x == "wav"))
    );
    assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
    assert!(rt.state.grain_panel.importing_print.is_none());
    assert_print_blocked(&mut rt, "Strings")?;
    assert!(crate::native_part::draft_pending(&rt.state));
    Ok(())
}

#[test]
fn grain_import_after_handoff_preserves_a_new_draft_and_releases_the_browser_slot() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = print_fixture(folder.path())?;
    let snapshot = s.song.doc().clone();
    let track = s.song.ctl.add_manifold_track(&snapshot)?;
    s.song.reindex();
    let before = s.song.doc().clone();
    let depth = s.song.ctl.undo_stack().undo_len();
    let lane = before
        .tracks()
        .iter()
        .position(|t| t.id() == track)
        .unwrap();
    let mut rt = reload_grain_panel(s)?;
    let job = print_job(&mut rt.state)?;
    finish(&mut rt.state, job)?;
    assert!(rt.state.song.ctl.grain_import_active());
    assert!(!crate::tracks::can_create(&mut rt.state));
    rt.update(|s, tx| {
        s.select_track(lane);
        crate::native_part::discovery::stage(s, "Glass Bow").unwrap();
        s.select_clip(0, 0);
        browser::poll(s, tx);
    });
    assert!(rt.state.notice.contains("Rune Media") && rt.state.notice.contains("Strings"));
    assert!(!rt.state.song.ctl.browser_import_active());
    assert!(!super::super::print_pending(&rt.state));
    assert!(crate::native_part::draft_pending(&rt.state));
    assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    Ok(())
}

#[test]
fn changed_crop_during_decode_keeps_the_wav_without_selecting_a_new_track() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = print_fixture(folder.path())?;
    s.paths.local = folder.path().join("profile");
    let before = s.song.doc().clone();
    let depth = s.song.ctl.undo_stack().undo_len();
    let job = print_job(&mut s)?;
    finish(&mut s, job)?;
    assert!(s.song.ctl.grain_import_active());
    let mut rt = rune::Runtime::new(s, crate::view, (1280., 720.), rune::Env::new(true, 1.));
    // Hold off UI collection until the user has changed the crop. The
    // controller revision and the selected project clip remain identical.
    let capture = rt.state.grain_panel.capture.as_mut().unwrap();
    let Origin::Clip { crop, .. } = &mut capture.origin else {
        unreachable!()
    };
    crop.current.start += 100;
    rt.poll = Some(crate::poll);
    rt.frame(0.016);
    assert!(!rt.state.song.ctl.browser_import_active());
    assert!(
        rt.state.notice.contains("import skipped"),
        "{}",
        rt.state.notice
    );
    assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    assert_eq!((rt.state.track, rt.state.clip), (0, 0));
    let dir = folder
        .path()
        .join(format!("Rune Media {}", before.meta().id));
    let files: Vec<_> = fs::read_dir(dir)?
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "wav"))
        .collect();
    assert_eq!(files.len(), 1);
    let mut wav = hound::WavReader::open(&files[0])?;
    assert_eq!(wav.spec().channels, 2);
    let mut peak = 0.0_f32;
    for sample in wav.samples::<f32>() {
        let value = sample?;
        assert!(value.is_finite());
        peak = peak.max(value.abs());
    }
    assert!(peak > 0.001);
    Ok(())
}

#[test]
fn stale_print_discloses_kept_wav_and_skips_import() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = print_fixture(folder.path())?;
    s.paths.local = folder.path().join("profile");
    let before = s.song.doc().clone();
    let revision = s.grain_panel.revision;
    start(&mut s, revision, true)?;
    s.emit(Intent::ActivateTab {
        tab: workspace::Panel::Notes.key().into(),
    });
    assert!(!workspace::mounted(&s, workspace::Panel::Grains));
    let mut rt = rune::Runtime::new(s, crate::view, (1920., 1080.), rune::Env::new(true, 1.));
    rt.update(assert_print_guard);
    rt.poll = Some(crate::poll);
    let until = Instant::now() + Duration::from_secs(15);
    while rt.state.grain_panel.instrument.busy() {
        rt.frame(0.016);
        assert!(Instant::now() < until, "hidden print never retired");
        std::thread::sleep(Duration::from_millis(5));
    }
    let s = &rt.state;
    assert!(std::sync::Arc::ptr_eq(&before, s.song.doc()));
    assert!(rt.elements().iter().any(|e| !e.exiting
        && e.key.as_deref() == Some("footer-message")
        && e.text.as_deref() == Some(s.notice.as_str())));
    assert!(s.notice.contains("Rune Media") && s.notice.contains("target changed, import skipped"));
    assert!(!s.song.ctl.browser_import_active());
    let dir = folder
        .path()
        .join(format!("Rune Media {}", s.song.doc().meta().id));
    assert_eq!(fs::read_dir(dir)?.count(), 2); // owner and completed print
    Ok(())
}

#[test]
fn replaced_output_between_worker_and_handoff_never_starts_browser_import() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = print_fixture(folder.path())?;
    let job = print_job(&mut s)?;
    let until = Instant::now() + Duration::from_secs(15);
    while !job.handle.is_finished() {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    }
    let dir = folder
        .path()
        .join(format!("Rune Media {}", s.song.doc().meta().id));
    let output = fs::read_dir(dir)?
        .filter_map(|item| item.ok().map(|e| e.path()))
        .find(|p| p.extension().is_some_and(|ext| ext == "wav"))
        .context("Missing published grain WAV")?;
    fs::rename(&output, folder.path().join("Moved.wav"))?;
    fs::copy(folder.path().join("Source.wav"), &output)?;
    assert!(
        finish(&mut s, job)
            .unwrap_err()
            .to_string()
            .contains("import skipped")
    );
    assert!(!s.song.ctl.browser_import_active());
    assert_eq!(
        fs::read(output)?,
        fs::read(folder.path().join("Source.wav"))?
    );
    Ok(())
}

#[test]
fn replaced_source_after_crop_selection_cannot_print_or_import() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = print_fixture(folder.path())?;
    fs::write(folder.path().join("Source.wav"), b"replaced")?;
    let job = print_job(&mut s)?;
    assert!(finish(&mut s, job).is_err());
    assert!(!s.song.ctl.browser_import_active());
    assert!(
        !folder
            .path()
            .join(format!("Rune Media {}", s.song.doc().meta().id))
            .exists()
    );
    Ok(())
}

#[test]
fn reference_is_inert_and_superseded_preparation_never_installs() -> Result<()> {
    let mut s = selected_project()?;
    let revision = s.grain_panel.revision;
    assert!(!s.grain_panel.instrument.busy());
    start(&mut s, revision, false)?;
    assert!(!super::super::print_pending(&s));
    let first = s
        .grain_panel
        .instrument
        .job
        .as_ref()
        .unwrap()
        .handle
        .thread()
        .id();
    start(&mut s, revision, false)?;
    let mut job = s.grain_panel.instrument.job.take().unwrap();
    assert_eq!(first, job.handle.thread().id());
    assert!(job.stamp.current(&s));
    job.stamp.rate += 1;
    assert!(!job.stamp.current(&s));
    job.stamp.rate -= 1;
    let original = s.session_id;
    s.session_id = rizz_core::ProjectId::new();
    assert!(!job.stamp.current(&s));
    s.session_id = original;
    assert!(job.stamp.current(&s));
    super::super::interrupt(&mut s);
    assert!(!job.stamp.current(&s));
    finish(&mut s, job)?;
    assert!(s.grain_panel.instrument.ready.is_none());
    assert!(s.grain_panel.instrument.gate.is_none());
    Ok(())
}

fn prepared_panel(root: &Path) -> Result<rune::Runtime<Studio>> {
    use rune::{Cx, Env, Runtime};
    // Real stereo PCM: a swapped, summed or duplicated channel cannot pass.
    let mut s = fixture_frames(root, |_| [16_384, -8_192])?;
    s.paths.local = root.join("profile");
    let mut rt = Runtime::new(
        s,
        |s, cx: &mut Cx<Studio>| {
            let (w, h) = cx.window_size();
            super::super::view(s, cx, w, h)
        },
        (760., 320.),
        Env::new(true, 1.),
    );
    rt.poll = Some(crate::poll);
    rt.frame(0.016);
    assert!(!ready(&rt.state));
    rt.click("grain-prepare");
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        rt.frame(0.016);
        if ready(&rt.state) {
            break;
        }
        assert!(
            Instant::now() < until,
            "prepare: {}",
            rt.state.grain_panel.instrument.message
        );
        std::thread::sleep(Duration::from_millis(4));
    }
    assert!(rt.find("wui-cuec-grain").is_none());
    assert!(!rt.state.playing);
    Ok(rt)
}

#[test]
fn mounted_grain_pad_down_sounds_and_expires_while_held_without_up_retrigger() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut rt = prepared_panel(folder.path())?;
    let position = rt.state.position;
    let (x, y) = rt.find("grain-note-60").unwrap();
    rt.pointer_move(x, y);
    let down = Instant::now();
    rt.pointer_down(x, y);
    rt.frame(0.016);
    let gate_frame = Instant::now();
    let (pitch, end) = rt
        .state
        .grain_panel
        .instrument
        .gate
        .context("pointer-down did not start C4")?;
    assert_eq!(pitch, 60);
    assert!((down..=Instant::now()).contains(&(end - Duration::from_millis(450))));
    assert!(
        rt.next_wake()
            .is_some_and(|d| d <= Duration::from_millis(33)),
        "a stationary pointer must not leave the monitor waiting for input"
    );

    // No pointer movement or forced redraw: the main poll must bring a real
    // callback to the screen, release the key and age out the last reading.
    let mut live = None;
    let mut released = None;
    let mut stale = None;
    loop {
        rt.frame(0.016);
        let frame = Instant::now();
        let state = &rt.state.grain_panel.instrument;
        if let Some((_, deadline)) = state.gate {
            assert_eq!(deadline, end, "holding the pad extended its gate");
            if let CueLevels::Live([l, r]) = state.levels(true)
                && l > 0.005
            {
                assert!((r - 0.5 * l).abs() < 1e-6);
                assert!(rt.find("wui-cuec-grain-bar-l").is_some());
                assert!(rt.find("wui-cuec-grain-bar-r").is_some());
                live.get_or_insert(frame);
            }
        } else if let Some((_, at)) = state.peaks {
            assert!(at < end, "post-gate read renewed the cue");
            released.get_or_insert(frame);
            if state.stale {
                assert!(rt.elements().iter().any(|e| !e.exiting
                    && e.key.as_deref() == Some("wui-cuec-grain-state")
                    && e.text.as_deref() == Some("stale")));
                stale.get_or_insert((frame, at));
            }
        } else {
            break;
        }
        assert!(
            Instant::now() < end + Duration::from_secs(1),
            "cue failed to expire"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let live = live.context("no live stereo cue while held")?;
    let released = released.context("no post-gate reading")?;
    let (stale, last_read) = stale.context("no stale indication")?;
    assert!(rt.find("wui-cuec-grain").is_none());
    let retired = Instant::now();
    assert!(released >= end);
    assert!(stale >= last_read + Duration::from_millis(120));
    assert!(retired >= last_read + Duration::from_millis(500));
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert!(rt.state.grain_panel.instrument.gate.is_none());
    assert!(rt.find("wui-cuec-grain").is_none());
    assert!(ready(&rt.state));
    assert!(!rt.state.playing);
    assert_eq!(rt.state.position, position);
    // RE2: observed mounted frames against a monotonic clock. The meter is
    // read by Studio's poll, not a timestamp from a physical audio device.
    let us = |at: Instant| at.duration_since(down).as_micros();
    println!(
        "rw25_grains rate_hz={} gate_frame_us={} live_us={} last_read_us={} release_us={} stale_us={} retired_us={}",
        rt.state.song.ctl.render_rate(),
        us(gate_frame),
        us(live),
        us(last_read),
        us(released),
        us(stale),
        us(retired),
    );
    Ok(())
}

fn reload_selected_grain_source(s: &mut Studio) -> Result<()> {
    s.select_clip(0, 0);
    project::request(s);
    let until = Instant::now() + Duration::from_secs(15);
    while s.grain_panel.loader.waiting() {
        project::poll(s);
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    }
    ensure!(
        s.grain_panel.capture.as_ref().is_some_and(|c| c.current(s)),
        "Audio source failed to reload: {}",
        s.notice
    );
    Ok(())
}

fn pump_until(
    rt: &mut rune::Runtime<Studio>,
    what: &str,
    mut done: impl FnMut(&Studio) -> bool,
) -> Result<()> {
    let until = Instant::now() + Duration::from_secs(15);
    while !done(&rt.state) {
        rt.frame(0.016);
        assert!(Instant::now() < until, "{what}: {}", rt.state.notice);
        std::thread::sleep(Duration::from_millis(4));
    }
    rt.frame(0.016);
    Ok(())
}

#[test]
fn mounted_late_grain_retirement_preserves_a_held_forge_note() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = print_fixture(folder.path())?;
    s.paths.local = folder.path().join("profile");
    let track = s.song.ctl.add_forge_track("Floor Pillow")?;
    s.song.reindex();
    reload_selected_grain_source(&mut s)?;
    let doc = s.song.doc().clone();
    let mut rt = rune::Runtime::new(s, crate::view, (1440., 900.), rune::Env::new(true, 1.));
    rt.poll = Some(crate::poll);
    rt.window_focus(true);
    rt.frame(0.);
    rt.click("grain-prepare");
    pump_until(&mut rt, "Grain preparation", ready)?;
    // Hold the old UI stamp across the handoff to reproduce a late focus
    // notification after the typing worker has installed its own voice.
    let old = rt.state.grain_panel.instrument.ready.take().unwrap();
    rt.update(|s, tx| {
        crate::forge::open_first_playable(s);
        tx.instant();
    });
    pump_until(&mut rt, "Forge preparation", crate::typing::ready)?;
    assert_eq!(rt.state.song.doc().tracks()[rt.state.track].id(), track);
    assert!(!rt.state.playing);
    let (x, y) = rt
        .find("forge-keybed-key-60")
        .context("Missing Forge key")?;
    rt.pointer_down(x, y);
    let audible = |s: &Studio| {
        s.frame.as_ref().is_some_and(|frame| {
            frame
                .tracks
                .get(&track)
                .is_some_and(|m| m.peak_l.max(m.peak_r) > 0.001)
                && frame.master.is_some_and(|m| m.peak_l.max(m.peak_r) > 0.001)
        })
    };
    pump_until(&mut rt, "held Forge attack", audible)?;
    assert_eq!(old.selection.session, rt.state.session_id);
    rt.state.grain_panel.instrument.ready = Some(old);
    let epoch = rt.state.grain_panel.instrument.monitor_epoch;
    assert!(rt.state.retire_grain_audition());
    assert!(!rt.state.retire_grain_audition());
    let state = &rt.state.grain_panel.instrument;
    assert_eq!(state.monitor_epoch, epoch.wrapping_add(1));
    assert!(state.ready.is_none() && state.cue.is_none() && state.gate.is_none());
    // Discard the first drain (queued peaks and any panic fade). Require
    // fresh audio from the original held key, without a second attack.
    let serial = rt.state.frame.as_ref().unwrap().meter_serial;
    pump_until(&mut rt, "Forge sustain after Grain retirement", |s| {
        s.frame
            .as_ref()
            .is_some_and(|f| f.meter_serial.wrapping_sub(serial) >= 3)
            && audible(s)
    })?;
    assert!(crate::typing::ready(&rt.state));
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
    Ok(())
}

#[test]
fn mounted_empty_phrase_and_forge_instrument_switch_retire_grain_monitor_without_stuck_retrigger()
-> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    // The cue reports only the latest block. At 2048, velocity, voice and cue
    // gains leave just 0.00508 before windowing. Use half-scale mono for both taps.
    let mut s = fixture_with(folder.path(), |_| 16_384)?;
    s.grain_panel.instrument.phrase = TextEdit::default();
    let forge_track = s.song.ctl.add_forge_track("Gold Finch")?;
    s.song.reindex();
    reload_selected_grain_source(&mut s)?;
    let forge_lane = s
        .song
        .doc()
        .tracks()
        .iter()
        .position(|t| t.id() == forge_track)
        .context("Missing Forge lane")?;
    let switched_baseline = s.song.doc().clone();

    // Full Studio mount: the Grain pads first, then the playable Forge surface,
    // use the same null-output monitor callback as production tests.
    let mut rt = rune::Runtime::new(s, crate::view, (1440., 900.), rune::Env::new(true, 1.));
    rt.poll = Some(crate::poll);
    rt.window_focus(true);
    rt.frame(0.);
    assert!(
        rt.find("grain-prepare").is_some(),
        "Grain panel not mounted"
    );

    // Empty phrase is a disabled mounted control and a refused stale activation:
    // no job, browser import, document mutation, or media write can start.
    let print = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some("grain-print"))
        .context("Missing print button")?;
    assert!(print.disabled);
    assert!(
        print
            .help
            .as_deref()
            .is_some_and(|h| h.contains("Type a phrase or choose Example")),
        "{:?}",
        print.help
    );
    let revision = rt.state.grain_panel.revision;
    let before = rt.state.song.doc().clone();
    let err = start(&mut rt.state, revision, true).unwrap_err();
    assert!(
        err.to_string().contains("Enter at least one note"),
        "{err:#}"
    );
    assert!(!rt.state.grain_panel.instrument.busy());
    assert!(!rt.state.song.ctl.browser_import_active());
    assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));

    // Arm Grain and prove a real null-callback peak before switching instruments.
    rt.click("grain-prepare");
    pump_until(&mut rt, "Grain preparation", |s| ready(s))?;
    rt.click("grain-note-60");
    rt.frame(0.016);
    assert_eq!(
        rt.state.grain_panel.instrument.gate.map(|(p, _)| p),
        Some(60)
    );
    pump_until(&mut rt, "Grain null-output peak", |s| {
        s.grain_panel
            .instrument
            .peaks
            .is_some_and(|(peak, _)| peak[0] > 0.005)
    })?;

    // Switching to the playable Forge instrument prepares the shared monitor for
    // its new owner. Grain must retire immediately and must not revive while the
    // Forge surface is mounted or played.
    rt.update(|s, tx| {
        crate::forge::open_first_playable(s);
        assert_eq!(s.track, forge_lane);
        tx.instant();
    });
    rt.frame(0.016);
    assert!(crate::forge::keybed::eligible(&rt.state));
    pump_until(&mut rt, "Forge monitor preparation", |s| {
        crate::typing::ready(s)
    })?;
    let state = &rt.state.grain_panel.instrument;
    assert!(
        state.ready.is_none(),
        "Grain monitor survived instrument switch"
    );
    assert!(
        state.gate.is_none(),
        "Grain key gate stuck after instrument switch"
    );
    assert!(state.cue.is_none(), "Grain cue survived instrument switch");
    assert!(
        rt.find("forge-keybed-key-60").is_some(),
        "Forge keybed not mounted"
    );
    rt.click("forge-keybed-key-60");
    for _ in 0..4 {
        rt.frame(0.016);
        assert!(rt.state.grain_panel.instrument.ready.is_none());
        assert!(rt.state.grain_panel.instrument.gate.is_none());
    }
    assert!(crate::typing::ready(&rt.state));
    assert!(std::sync::Arc::ptr_eq(
        &switched_baseline,
        rt.state.song.doc()
    ));

    // Returning to the Grain source requires a fresh verified load and produces a
    // fresh nonzero null-callback peak; nothing from the retired monitor resumes.
    rt.update(|s, tx| {
        s.switch(crate::Page::Arrange);
        workspace::open(s);
        workspace::activate_editor(s, workspace::Panel::Grains);
        s.select_clip(0, 0);
        project::request(s);
        tx.instant();
    });
    pump_until(&mut rt, "Grain source reload", |s| {
        !s.grain_panel.loader.waiting()
            && s.grain_panel.capture.as_ref().is_some_and(|c| c.current(s))
    })?;
    pump_until(&mut rt, "Forge monitor retirement", |s| {
        !crate::typing::ready(s) && !crate::typing::warming(s)
    })?;
    assert!(
        rt.find("grain-prepare").is_some(),
        "Grain panel did not remount"
    );
    rt.click("grain-prepare");
    pump_until(&mut rt, "Grain re-preparation", |s| ready(s))?;
    rt.click("grain-note-60");
    pump_until(&mut rt, "Grain replay null-output peak", |s| {
        s.grain_panel
            .instrument
            .peaks
            .is_some_and(|(peak, _)| peak[0] > 0.005)
    })?;
    assert!(std::sync::Arc::ptr_eq(
        &switched_baseline,
        rt.state.song.doc()
    ));
    Ok(())
}

#[test]
fn mounted_texture_escape_does_not_revive_pending_key_preparation() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut rt = prepared_panel(folder.path())?;
    // Replay a queued Prepare action after the previous worker installed.
    let revision = rt.state.grain_panel.revision;
    start(&mut rt.state, revision, false)?;
    assert!(!rt.state.grain_panel.instrument.busy());
    rt.poll = None;
    rt.click("grain-prepare"); // Stop keys
    rt.frame(0.016);
    rt.click("grain-prepare");
    rt.frame(0.016);
    assert!(rt.state.grain_panel.instrument.busy());
    rt.click("grain-pitch-value");
    rt.frame(0.016);
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("grain-pitch-entry"));
    let esc = rune::KeyEvent::from(rune::Key::Escape);
    rt.key(esc.clone());
    rt.key_up(esc);
    rt.frame(0.016);
    assert!(rt.state.grain_panel.texture_edit.is_none());
    assert_eq!(rt.state.grain_panel.revision, revision);
    rt.poll = Some(crate::poll);
    let until = Instant::now() + Duration::from_secs(10);
    while rt.state.grain_panel.instrument.busy() {
        rt.frame(0.016);
        assert!(Instant::now() < until, "prepare worker never retired");
        std::thread::sleep(Duration::from_millis(4));
    }
    assert!(!ready(&rt.state));
    assert!(rt.state.grain_panel.instrument.cue.is_none());
    assert!(rt.find("wui-cuec-grain").is_none());
    Ok(())
}

#[test]
fn mounted_held_stop_and_print_cannot_transfer_to_an_edited_crop() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut rt = prepared_panel(folder.path())?;
    rt.poll = None;
    for (key, pitch) in [("grain-prepare", 1.), ("grain-print", 2.)] {
        let (x, y) = rt.find(key).unwrap();
        rt.pointer_down(x, y);
        rt.frame(0.016);
        rt.update(|s, tx| {
            adjust(s, Field::Pitch, pitch);
            tx.instant();
        });
        rt.frame(0.016);
        assert_eq!(rt.find(key), Some((x, y)));
        rt.pointer_up(x, y);
        rt.frame(0.016);
        assert!(!rt.state.grain_panel.instrument.busy(), "late {key}");
        assert!(!ready(&rt.state));
    }
    assert!(!rt.state.song.ctl.browser_import_active());
    Ok(())
}

#[test]
fn mounted_double_down_restarts_after_overdue_gate_and_source_change_cancels() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut rt = prepared_panel(folder.path())?;
    let (x, y) = rt.find("grain-note-60").unwrap();
    rt.pointer_down(x, y);
    rt.frame(0.016);
    let first = rt.state.grain_panel.instrument.gate.unwrap();
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert_eq!(rt.state.grain_panel.instrument.gate, Some(first));
    rt.pointer_down(x, y);
    rt.frame(0.016);
    let second = rt.state.grain_panel.instrument.gate.unwrap();
    assert_eq!(second.0, 60);
    assert!(second.1 > first.1);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert_eq!(rt.state.grain_panel.instrument.gate, Some(second));

    let measured = loop {
        rt.frame(0.016);
        if let Some(([l, _], at)) = rt.state.grain_panel.instrument.peaks
            && l > 0.005
        {
            break at;
        }
        assert!(Instant::now() < second.1, "no live callback");
        std::thread::sleep(Duration::from_millis(4));
    };
    // A redraw and a third down both arrive *before* the overdue service
    // poll. Neither can make the previous gate's reading fresh again.
    rt.poll = None;
    let expired = measured + Duration::from_millis(500);
    std::thread::sleep(expired.saturating_duration_since(Instant::now()));
    rt.update(|_, tx| tx.instant());
    rt.frame(0.016);
    assert_eq!(rt.state.grain_panel.instrument.gate, Some(second));
    assert!(rt.find("wui-cuec-grain").is_none());
    let (x, y) = rt.find("grain-note-67").unwrap();
    rt.pointer_down(x, y);
    rt.frame(0.016);
    let state = &rt.state.grain_panel.instrument;
    assert_eq!(state.gate.unwrap().0, 67);
    assert!(state.peaks.is_none());
    assert!(rt.find("wui-cuec-grain-bars-empty").is_some());
    rt.update(|s, tx| {
        super::super::load(s);
        tx.instant();
    });
    rt.poll = Some(crate::poll);
    rt.frame(0.016);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    let state = &rt.state.grain_panel.instrument;
    assert!(state.gate.is_none() && state.ready.is_none() && state.cue.is_none());
    assert!(state.peaks.is_none() && state.next_read.is_none());
    assert!(rt.find("grain-note-67").is_none());
    assert!(rt.find("wui-cuec-grain").is_none());
    assert!(!rt.state.playing);
    Ok(())
}

#[test]
fn mounted_grain_pad_down_late_poll_does_not_revive_an_unread_block() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut rt = prepared_panel(folder.path())?;
    // Suspend the UI service only. The real null driver continues rendering
    // into the mailbox until the UI sends note-off on its overdue poll.
    rt.poll = None;
    let (x, y) = rt.find("grain-note-60").unwrap();
    rt.pointer_down(x, y);
    rt.frame(0.016);
    let (_, end) = rt
        .state
        .grain_panel
        .instrument
        .gate
        .context("no gate on down")?;
    std::thread::sleep(end.saturating_duration_since(Instant::now()));
    rt.poll = Some(crate::poll);
    rt.frame(0.016);
    let state = &rt.state.grain_panel.instrument;
    assert!(state.gate.is_none());
    assert!(state.peaks.is_none(), "late poll renewed an expired gate");
    assert!(rt.find("wui-cuec-grain").is_none());
    assert!(
        state.cue.as_ref().unwrap().take().is_some(),
        "no callback block arrived"
    );
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert!(rt.state.grain_panel.instrument.gate.is_none());
    Ok(())
}

#[test]
fn mounted_grain_pad_down_short_click_keeps_deadline_and_enter_retriggers() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut rt = prepared_panel(folder.path())?;
    let (x, y) = rt.find("grain-note-60").unwrap();
    rt.pointer_down(x, y);
    rt.frame(0.016);
    let gate = rt
        .state
        .grain_panel
        .instrument
        .gate
        .context("no gate on down")?;
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert_eq!(rt.state.grain_panel.instrument.gate, Some(gate));

    rt.update(|_, tx| tx.focus("grain-note-67", true));
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("grain-note-67"));
    let enter = rune::KeyEvent::from(rune::Key::Enter);
    rt.key(enter.clone());
    rt.key_up(enter);
    rt.frame(0.016);
    assert_eq!(rt.state.grain_panel.instrument.gate.unwrap().0, 67);
    rt.click("grain-prepare");
    rt.frame(0.016);
    assert!(rt.state.grain_panel.instrument.gate.is_none());
    assert!(rt.find("wui-cuec-grain").is_none());
    assert!(!rt.state.playing);
    Ok(())
}

#[test]
fn mounted_grain_cue_distinguishes_gate_release_and_measured_silence() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut rt = prepared_panel(folder.path())?;
    rt.poll = None;
    rt.update(|_, tx| tx.focus("grain-note-67", true));
    rt.frame(0.016);
    let enter = rune::KeyEvent::from(rune::Key::Enter);
    rt.key(enter.clone());
    rt.key_up(enter);
    rt.frame(0.016);
    assert_eq!(rt.state.grain_panel.instrument.gate.unwrap().0, 67);
    let line = |rt: &rune::Runtime<Studio>, suffix: &str| {
        let key = format!("wui-cuec-grain-{suffix}");
        rt.elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key.as_str()))
            .and_then(|e| e.text)
            .unwrap()
    };
    assert_eq!(line(&rt, "state"), "unavailable");
    assert!(line(&rt, "line").contains("Gate 67"));
    rt.update(|s, _| {
        s.grain_panel.instrument.peaks = Some(([0.; 2], Instant::now()));
    });
    rt.frame(0.016);
    assert_eq!(line(&rt, "state"), "silence");
    rt.update(|s, _| {
        release(s).unwrap();
        s.grain_panel.instrument.peaks = Some(([0.; 2], Instant::now() - FRESH));
    });
    rt.frame(0.016);
    assert_eq!(line(&rt, "state"), "stale");
    assert!(line(&rt, "line").contains("Released"));
    Ok(())
}

#[test]
fn mounted_grain_cue_follows_null_callback_across_repeated_pad_presses() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut rt = prepared_panel(folder.path())?;
    let pad = rt.presented("grain-note-60").unwrap().0;
    rt.click("grain-note-60");
    // Drive the normal Studio poll and invalidation, without injecting a
    // peak, consuming the mailbox in the test, or forcing a view rebuild.
    let until = Instant::now() + Duration::from_secs(5);
    let (pair, measured) = loop {
        rt.frame(0.016);
        let state = &rt.state.grain_panel.instrument;
        if let Some((pair, at)) = state.peaks
            && pair[0] > 0.005
            && !state.stale
            && state.gate.is_some()
        {
            break (pair, at);
        }
        assert!(
            Instant::now() < until,
            "no live callback: {:?}, {}",
            state.peaks,
            state.message
        );
        std::thread::sleep(Duration::from_millis(4));
    };
    assert!((pair[1] - 0.5 * pair[0]).abs() < 1e-6, "{pair:?}");
    // A redraw before a delayed poll must respect the last real reading's
    // age even if neither the gate nor the stale flag has been serviced.
    let state = &rt.state.grain_panel.instrument;
    assert_eq!(
        state.cue_at(measured + Duration::from_millis(119)),
        Some(CueLevels::Live(pair))
    );
    assert_eq!(
        state.cue_at(measured + Duration::from_millis(120)),
        Some(CueLevels::Stale(pair))
    );
    assert_eq!(state.cue_at(measured + Duration::from_millis(500)), None);
    assert_eq!(rt.presented("grain-note-60").unwrap().0, pad);
    let line = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some("wui-cuec-grain-line"))
        .and_then(|e| e.text)
        .context("No mounted stereo readout")?;
    assert!(
        line.contains(&format!(
            "L{:+.1} R{:+.1} dBFS",
            20. * pair[0].log10(),
            20. * pair[1].log10()
        )),
        "{line}"
    );
    for ch in ["l", "r"] {
        let [x, y, w, h] = rt
            .presented(&format!("wui-cuec-grain-bar-{ch}-fill"))
            .unwrap()
            .0;
        assert!(x >= 0. && y >= 0. && w > 0. && h > 0. && x + w <= 760. && y + h <= 320.);
    }

    // Isolate two UI presses between reads. Neither may blank the previous
    // callback's display or renew its freshness in lieu of another block.
    rt.poll = None;
    for pitch in [60, 67] {
        rt.click(&format!("grain-note-{pitch}"));
        rt.frame(0.016);
        let state = &rt.state.grain_panel.instrument;
        assert_eq!(state.gate.unwrap().0, pitch);
        assert_eq!(state.peaks, Some((pair, measured)));
        assert!(rt.find("wui-cuec-grain-bar-r").is_some());
    }
    rt.poll = Some(crate::poll);
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        rt.frame(0.016);
        if rt
            .state
            .grain_panel
            .instrument
            .peaks
            .is_some_and(|(p, t)| t > measured && p[1] > 0.)
        {
            break;
        }
        assert!(Instant::now() < until, "no new reading after retrigger");
        std::thread::sleep(Duration::from_millis(4));
    }
    rt.click("grain-prepare");
    rt.frame(0.016);
    assert!(!ready(&rt.state));
    assert!(rt.state.grain_panel.instrument.cue.is_none());
    assert!(rt.find("wui-cuec-grain").is_none());
    Ok(())
}

#[test]
fn narrow_grain_pads_stay_put_and_show_cue_during_print() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = print_fixture(folder.path())?;
    let revision = s.grain_panel.revision;
    start(&mut s, revision, false)?;
    let job = s.grain_panel.instrument.job.take().unwrap();
    finish(&mut s, job)?;
    // Hold the print result for the normal poll. The armed dry monitor
    // remains playable, even when the print thread has already returned.
    let mut rt = rune::Runtime::new(
        s,
        |s, cx: &mut rune::Cx<Studio>| super::super::view(s, cx, 304., 900.),
        (304., 900.),
        rune::Env::new(true, 1.),
    );
    rt.frame(0.016);
    let pad = rt.presented("grain-note-60").unwrap().0;
    for key in ["grain-donor-next", "grain-donor-print"] {
        let [x, y, w, h] = rt.presented(key).unwrap().0;
        assert!(x >= 0. && x + w <= 304. && y + h <= 320., "{key}");
    }
    rt.click("grain-print");
    rt.frame(0.016);
    rt.click("grain-note-60");
    rt.frame(0.016);
    assert!(rt.state.grain_panel.instrument.busy());
    assert!(rt.state.grain_panel.instrument.gate.is_some());
    assert_eq!(rt.presented("grain-note-60").unwrap().0, pad);
    assert!(rt.find("wui-cuec-grain").is_some());
    assert!(rt.find("wui-cuec-grain-bars-empty").is_some());
    rt.click("grain-prepare"); // Stop keys leaves the independent print running.
    rt.frame(0.016);
    assert!(!ready(&rt.state));
    assert!(rt.find("wui-cuec-grain").is_none());
    let job = rt.state.grain_panel.instrument.job.take().unwrap();
    assert!(job.stamp.current(&rt.state));
    assert!(matches!(job.handle.join().unwrap()?, Output::Printed(..)));
    interrupt(&mut rt.state);
    Ok(())
}

#[test]
fn measured_stereo_cue_expires_then_retires_without_a_new_block() -> Result<()> {
    let s = selected_project()?;
    let mut rt = rune::Runtime::new(s, crate::view, (1440., 900.), rune::Env::new(true, 1.));
    rt.update(|s, tx| {
        let state = &mut s.grain_panel.instrument;
        assert_eq!(state.levels(true), CueLevels::Unavailable);
        state.peaks = Some(([0.; 2], Instant::now()));
        assert_eq!(state.levels(true), CueLevels::MeasuredSilence);
        let lr = [0.75, 0.125];
        state.peaks = Some((lr, Instant::now() - FRESH));
        assert_eq!(state.levels(true), CueLevels::Live(lr));
        assert_eq!(state.levels(false), CueLevels::Unavailable);
        poll(s, tx);
        assert_eq!(s.grain_panel.instrument.levels(true), CueLevels::Stale(lr));
        s.grain_panel.instrument.peaks = Some((lr, Instant::now() - FORGET));
        poll(s, tx);
        assert_eq!(
            s.grain_panel.instrument.levels(true),
            CueLevels::Unavailable
        );
    });
    Ok(())
}

#[test]
fn preparation_is_silent_and_a_tap_expires_without_key_up() -> Result<()> {
    let mut s = selected_project()?;
    let revision = s.grain_panel.revision;
    start(&mut s, revision, false)?;
    let job = s.grain_panel.instrument.job.take().unwrap();
    finish(&mut s, job)?;
    assert!(ready(&s));
    assert!(s.grain_panel.instrument.gate.is_none());
    play(&mut s, revision, 60)?;
    let (pitch, deadline) = s.grain_panel.instrument.gate.as_mut().unwrap();
    assert_eq!(*pitch, 60);
    *deadline = Instant::now();
    let mut rt = rune::Runtime::new(s, crate::view, (1440., 900.), rune::Env::new(true, 1.));
    rt.update(|s, tx| {
        poll(s, tx);
    });
    assert!(rt.state.grain_panel.instrument.gate.is_none());
    assert!(ready(&rt.state));
    play(&mut rt.state, revision, 67)?;
    rt.state.select_clip(0, 1);
    project::poll(&mut rt.state);
    assert!(rt.state.grain_panel.instrument.ready.is_none());
    assert!(rt.state.grain_panel.instrument.gate.is_none());
    Ok(())
}

#[test]
fn grain_duplicated_and_split_takes_remain_recallable_and_keep_offline_open() -> Result<()> {
    use print::recipe::{KEY, Recipe};
    use rizz_persist::container;
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let orig = folder.path().join("Orig");
    fs::create_dir(&orig)?;
    let mut s = print_fixture(&orig)?;
    let source_clip = s.song.doc().tracks()[0].clips()[0].id();
    let job = print_job(&mut s)?;
    let take = finish_print_import(&mut s, job)?;

    let dup = s.song.ctl.duplicate_clip(take.clip)?;
    let start = s
        .song
        .doc()
        .track(take.track)
        .unwrap()
        .clip(take.clip)
        .unwrap()
        .start();
    let split_right = s.song.ctl.split_clip(take.clip, start.get() + 480)?;
    let dup_clip = s.song.doc().track(take.track).unwrap().clip(dup).unwrap();
    let dup_media = dup_clip.media();
    let right_clip = s
        .song
        .doc()
        .track(take.track)
        .unwrap()
        .clip(split_right)
        .unwrap();
    assert!(Recipe::recall(s.song.doc(), dup_clip).is_ok());
    assert!(Recipe::recall(s.song.doc(), right_clip).is_ok());

    // Also verify corrupt/future recipes do NOT render the grain-recall button.
    {
        let base = orig.join("BaseUI.rizz");
        s.song.ctl.save_as(&base)?;
        let lane = s
            .song
            .doc()
            .tracks()
            .iter()
            .position(|t| t.id() == take.track)
            .unwrap();
        let mut wire: serde_json::Value =
            serde_json::from_slice(&container::decode(&fs::read(&base)?)?)?;
        wire["project"]["tracks"][lane]["clips"][0][KEY] = serde_json::json!({"schema": 99});
        let future_path = orig.join("FutureUI.rizz");
        fs::write(
            &future_path,
            container::encode(&serde_json::to_vec(&wire)?)?,
        )?;
        let future_s = mount(crate::Score::load(&future_path, true)?)?;
        let mut rt = reload_grain_panel(future_s)?;
        rt.update(|s, tx| {
            s.select_clip(lane, 0);
            tx.instant();
        });
        rt.frame(0.016);
        assert!(rt.find("grain-recall").is_none());
    }

    // Delete original source clip + original take + split half, leaving only the duplicate.
    s.song.ctl.delete_clip(source_clip)?;
    s.song.ctl.delete_clip(take.clip)?;
    s.song.ctl.delete_clip(split_right)?;
    let copy = s.song.ctl.collect_copy(folder.path())?;
    let source_media = s
        .song
        .doc()
        .media()
        .keys()
        .copied()
        .find(|id| *id != dup_media)
        .context("missing orphan source media")?;
    drop(s);

    // Move original folder offline and delete collected orphan source WAV -> project MUST still open.
    let rel = {
        let tmp = crate::Score::load(&copy, true)?;
        tmp.doc().media()[&source_media]
            .path_relative()
            .context("missing collected rel path")?
            .to_owned()
    };
    fs::rename(&orig, folder.path().join("Offline"))?;
    let local = copy.parent().unwrap().join(rel);
    assert!(local.exists());
    fs::remove_file(&local)?;
    let reopened = crate::Score::load(&copy, true)?;
    assert!(reopened.ctl.native_audio(dup_media).is_some());
    Ok(())
}

#[test]
fn grain_offline_recipe_source_allows_save_and_save_as_for_unrelated_edits() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let orig = folder.path().join("Orig");
    fs::create_dir(&orig)?;
    let mut s = print_fixture(&orig)?;
    let source_clip = s.song.doc().tracks()[0].clips()[0].id();
    let source_media = s.song.doc().tracks()[0].clips()[0].media();
    let job = print_job(&mut s)?;
    let take = finish_print_import(&mut s, job)?;
    let print_media = s
        .song
        .doc()
        .track(take.track)
        .unwrap()
        .clip(take.clip)
        .unwrap()
        .media();
    let pcm = s
        .song
        .ctl
        .native_audio(print_media)
        .unwrap()
        .channels()
        .to_vec();
    s.song.ctl.delete_clip(source_clip)?;
    let copy = s.song.ctl.collect_copy(folder.path())?;
    drop(s);

    let moved = folder.path().join("Moved");
    fs::rename(copy.parent().unwrap(), &moved)?;
    fs::rename(&orig, folder.path().join("Offline"))?;
    let path = moved.join(copy.file_name().unwrap());
    let rel = {
        let tmp = crate::Score::load(&path, true)?;
        tmp.doc().media()[&source_media]
            .path_relative()
            .context("missing rel")?
            .to_owned()
    };
    let local = moved.join(rel);
    fs::rename(&local, moved.join("Quarantined.wav"))?;

    for (label, corrupt) in [("missing", false), ("mismatched", true)] {
        if corrupt {
            fs::write(&local, b"not the original source")?;
        }
        let mut s = mount(crate::Score::load(&path, true)?)?;
        let extra = s.song.ctl.add_track(label)?;
        s.song.ctl.set_mute(extra, true)?;
        let out = moved.join(format!("Saved_{label}.rizz"));
        s.target = s.song.ctl.save_as_verified(&out)?;
        assert!(s.target.is_some());
        s.song.ctl.set_mute(extra, false)?;
        s.save();
        drop(s);

        let reopened = crate::Score::load(&out, true)?;
        assert!(reopened.ctl.native_audio(print_media).unwrap().channels() == pcm.as_slice());
        assert!(reopened.doc().track(extra).is_some());
        // Still repairable with the quarantined original source.
        let mut repair = rizzdaw_rune::controller::relink::Repair::inspect(&out)?
            .context("Saved offline project must remain repairable")?;
        repair.locate(0, &moved.join("Quarantined.wav"))?;
        let sibling = repair.publish(48_000)?;
        let mut repaired = mount(crate::Score::load(&sibling, true)?)?;
        recall_take(&mut repaired, take.clip)?;
        assert!(repaired.grain_panel.capture.is_some());
    }
    Ok(())
}

#[test]
fn mounted_grain_print_keeps_capture_live_for_consecutive_reprints() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = fixture_with(folder.path(), |i| 1024 + (i % 64) as i16 * 32)?;
    s.grain_panel.instrument.phrase.text = "60:96".into();
    let mut rt = reload_grain_panel(s)?;
    rt.poll = Some(crate::poll);
    rt.frame(0.016);
    let tracks_before = rt.state.song.doc().tracks().len();

    // First print via mounted UI button.
    rt.click("grain-print");
    let deadline = Instant::now() + Duration::from_secs(15);
    while rt.state.song.doc().tracks().len() == tracks_before {
        assert!(
            Instant::now() < deadline,
            "first print timed out: {}",
            rt.state.notice
        );
        rt.frame(0.016);
        std::thread::sleep(Duration::from_millis(5));
    }
    rt.frame(0.016);
    assert!(
        rt.state.grain_panel.capture.is_some(),
        "capture must stay live after own print import"
    );
    let first_take = rt.state.selected().context("first take selected")?.id();

    // Immediately adjust pitch and print a second take without re-recalling.
    adjust(&mut rt.state, Field::Pitch, 7.);
    rt.frame(0.016);
    rt.click("grain-print");
    let deadline = Instant::now() + Duration::from_secs(15);
    while rt.state.song.doc().tracks().len() == tracks_before + 1 {
        assert!(
            Instant::now() < deadline,
            "second print timed out: {}",
            rt.state.notice
        );
        rt.frame(0.016);
        std::thread::sleep(Duration::from_millis(5));
    }
    let second_take = rt.state.selected().context("second take selected")?.id();
    assert_ne!(first_take, second_take);
    assert!(
        rt.state
            .song
            .doc()
            .tracks()
            .iter()
            .any(|t| t.clip(first_take).is_some()),
        "first take must remain preserved"
    );
    Ok(())
}

#[test]
fn interrupted_save_as_preserves_last_good_bytes_and_granular_recall() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let orig = folder.path().join("Original");
    fs::create_dir_all(&orig)?;
    let mut s = print_fixture(&orig)?;
    let job = print_job(&mut s)?;
    let take = finish_print_import(&mut s, job)?;
    let print_media = s
        .song
        .doc()
        .tracks()
        .iter()
        .find_map(|t| t.clip(take.clip))
        .context("missing printed clip")?
        .media();
    let pcm = s
        .song
        .ctl
        .native_audio(print_media)
        .unwrap()
        .channels()
        .to_vec();
    let copy = s.song.ctl.collect_copy(folder.path())?;
    drop(s);

    let good_dir = copy.parent().unwrap().to_path_buf();
    let good_bytes = fs::read(&copy)?;

    // Attempt Save As onto an existing project path (fails at atomic publication).
    let mut s = mount(crate::Score::load(&copy, true)?)?;
    let unsaved = s.song.ctl.add_track("Unsaved")?;
    assert!(s.song.ctl.undo_stack().is_dirty());
    assert!(
        s.song.ctl.save_as_verified(&copy).is_err(),
        "Save As must refuse to overwrite an existing project at publication"
    );
    assert_eq!(
        fs::read(&copy)?,
        good_bytes,
        "last good .rizz bytes must remain byte-for-byte untouched"
    );
    assert!(
        s.song.ctl.undo_stack().is_dirty(),
        "failed Save As must keep session dirty"
    );
    let leftover_stages: Vec<_> = fs::read_dir(&good_dir)?
        .filter_map(|e| e.ok())
        .filter(|e| {
            e.file_name()
                .to_str()
                .is_some_and(|n| n.starts_with(".rune-"))
        })
        .collect();
    assert!(
        leftover_stages.is_empty(),
        "failed Save As must clean up its private staging folder"
    );

    // Simulate an interrupted private stage left on disk before public hard_link.
    let interrupted_dir = good_dir.join(format!(".rune-{}", rizz_core::ProjectId::new()));
    fs::create_dir(&interrupted_dir)?;
    let interrupted_file = interrupted_dir.join("verified.rizz");
    fs::write(&interrupted_file, &good_bytes)?;
    let interrupted_score = crate::Score::load(&interrupted_file, true)?;
    assert!(
        rizzdaw_rune::controller::save::SaveTarget::adopt(&interrupted_score.ctl).is_err(),
        "interrupted stage verified.rizz must never be adopted for in-place Save"
    );
    drop(interrupted_score);

    // Last good project still opens cold with exact printed PCM and working recall.
    let mut reopened = mount(crate::Score::load(&copy, true)?)?;
    assert!(reopened.song.doc().track(unsaved).is_none());
    assert!(
        reopened
            .song
            .ctl
            .native_audio(print_media)
            .unwrap()
            .channels()
            == pcm.as_slice()
    );
    recall_take(&mut reopened, take.clip)?;
    assert!(reopened.grain_panel.capture.is_some());
    drop(reopened);

    // Fresh sibling Save As succeeds after the failed publication and recalls cleanly.
    let published = good_dir.join("Published.rizz");
    assert!(s.song.ctl.save_as_verified(&published)?.is_some());
    drop(s);
    let mut reopened_pub = mount(crate::Score::load(&published, true)?)?;
    assert!(reopened_pub.song.doc().track(unsaved).is_some());
    assert!(
        reopened_pub
            .song
            .ctl
            .native_audio(print_media)
            .unwrap()
            .channels()
            == pcm.as_slice()
    );
    recall_take(&mut reopened_pub, take.clip)?;
    assert!(reopened_pub.grain_panel.capture.is_some());
    Ok(())
}

#[test]
fn print_owner_captures_playhead_survives_cancel_retry_and_refuses_stale_project_switch()
-> Result<()> {
    use rizzdaw_rune::controller::BrowserImportPoll;

    let hash_file =
        |p: &Path| -> Result<String> { Ok(blake3::hash(&fs::read(p)?).to_hex().to_string()) };
    let list_wavs = |dir: &Path| -> Result<Vec<std::path::PathBuf>> {
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let mut files: Vec<_> = fs::read_dir(dir)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|ext| ext == "wav"))
            .collect();
        files.sort();
        Ok(files)
    };

    let reload_capture = |s: &mut Studio| {
        project::request(s);
        let until = Instant::now() + Duration::from_secs(15);
        while s.grain_panel.loader.waiting() {
            project::poll(s);
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        }
    };

    let folder_a = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = print_fixture(folder_a.path())?;
    s.paths.local = folder_a.path().join("profile");
    let before_a = s.song.doc().clone();
    let base_tracks = before_a.tracks().len();
    let base_undo = s.song.ctl.undo_stack().undo_len();
    let media_dir_a = folder_a
        .path()
        .join(format!("Rune Media {}", before_a.meta().id));

    // 1. Move playhead during render: verify captured frame, single import, clip ID, retained WAV hash, and single undo.
    let captured_tick = 1920_i64;
    let map = rizz_core::ConstantTempoMap::new(before_a.tempo(), s.song.ctl.render_rate())?;
    let captured_frame =
        rizz_core::TimeMap::ticks_to_samples(&map, rizz_core::Ticks(captured_tick)).get();
    s.position = captured_tick;
    let job_1 = print_job(&mut s)?;
    s.position = 7680;
    finish(&mut s, job_1)?;
    assert!(s.grain_panel.importing_print.is_some());
    let until = Instant::now() + Duration::from_secs(15);
    let done_1 = loop {
        match s.song.ctl.poll_browser_import() {
            BrowserImportPoll::Running => {
                assert!(Instant::now() < until);
                std::thread::sleep(Duration::from_millis(5));
            }
            BrowserImportPoll::Finished(result) => break result.map_err(anyhow::Error::msg)?,
            BrowserImportPoll::None => anyhow::bail!("No import #1: {}", s.notice),
        }
    };
    assert!(!crate::grain_panel::guard_import(&mut s));
    assert!(s.grain_panel.importing_print.is_none());
    assert!(done_1.created_track);
    assert_eq!(s.song.doc().tracks().len(), base_tracks + 1);
    assert_eq!(s.song.ctl.undo_stack().undo_len(), base_undo + 1);
    let clip_1 = s
        .song
        .doc()
        .track(done_1.track)
        .unwrap()
        .clip(done_1.clip)
        .unwrap();
    assert_eq!(clip_1.start().get(), captured_tick);
    assert_eq!(
        rizz_core::TimeMap::ticks_to_samples(&map, clip_1.start()).get(),
        captured_frame
    );
    let wav_1 = done_1.path.clone();
    let hash_1 = hash_file(&wav_1)?;
    let wavs_after_1 = list_wavs(&media_dir_a)?;
    assert_eq!(wavs_after_1.len(), 1);
    assert!(s.song.ctl.undo()?);
    s.song.reindex();
    assert!(std::sync::Arc::ptr_eq(s.song.doc(), &before_a));
    assert_eq!(hash_file(&wav_1)?, hash_1);
    reload_capture(&mut s);

    // 2. Cancel during import handoff: retain WAV #2 without overwriting WAV #1, clear owner, then retry cleanly.
    s.position = 3840;
    let job_2 = print_job(&mut s)?;
    finish(&mut s, job_2)?;
    assert!(s.song.ctl.grain_import_active());
    assert!(s.grain_panel.importing_print.is_some());
    s.song.ctl.cancel_browser_import();
    assert!(!crate::grain_panel::guard_import(&mut s));
    assert!(s.grain_panel.importing_print.is_none());
    assert!(std::sync::Arc::ptr_eq(s.song.doc(), &before_a));
    assert_eq!(s.song.ctl.undo_stack().undo_len(), base_undo);
    let wavs_after_2 = list_wavs(&media_dir_a)?;
    assert_eq!(wavs_after_2.len(), 2);
    let wav_2 = wavs_after_2
        .iter()
        .find(|p| p.canonicalize().ok().as_ref() != Some(&wav_1))
        .cloned()
        .unwrap()
        .canonicalize()?;
    assert_ne!(wav_2, wav_1);
    let hash_2 = hash_file(&wav_2)?;
    assert_eq!(hash_file(&wav_1)?, hash_1);

    // Retry print #3 at a new playhead and verify distinct clip ID, distinct WAV #3, and single undo.
    let retry_tick = 5760_i64;
    s.position = retry_tick;
    let job_3 = print_job(&mut s)?;
    s.position = 9600;
    finish(&mut s, job_3)?;
    let until = Instant::now() + Duration::from_secs(15);
    let done_3 = loop {
        match s.song.ctl.poll_browser_import() {
            BrowserImportPoll::Running => {
                assert!(Instant::now() < until);
                std::thread::sleep(Duration::from_millis(5));
            }
            BrowserImportPoll::Finished(result) => break result.map_err(anyhow::Error::msg)?,
            BrowserImportPoll::None => anyhow::bail!("No import #3: {}", s.notice),
        }
    };
    assert!(!crate::grain_panel::guard_import(&mut s));
    assert_ne!(done_3.clip, done_1.clip);
    assert_ne!(done_3.path, wav_1);
    assert_ne!(done_3.path, wav_2);
    let clip_3 = s
        .song
        .doc()
        .track(done_3.track)
        .unwrap()
        .clip(done_3.clip)
        .unwrap();
    assert_eq!(clip_3.start().get(), retry_tick);
    let wav_3 = done_3.path.clone();
    let hash_3 = hash_file(&wav_3)?;
    assert_eq!(hash_file(&wav_1)?, hash_1);
    assert_eq!(hash_file(&wav_2)?, hash_2);
    assert!(s.song.ctl.undo()?);
    s.song.reindex();
    assert!(std::sync::Arc::ptr_eq(s.song.doc(), &before_a));
    reload_capture(&mut s);

    // 3. Deliver stale completion after switching to Project B: zero wrong-project import, WAV #4 retained in A.
    let job_4 = print_job(&mut s)?;
    let until = Instant::now() + Duration::from_secs(15);
    while !job_4.handle.is_finished() {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    }
    let folder_b = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path_b = crate::Controller::create(&folder_b.path().join("Other.rizz"))?;
    let song_b = crate::Score::load(&path_b, true)?;
    let before_b = song_b.doc().clone();
    let media_dir_b = folder_b
        .path()
        .join(format!("Rune Media {}", before_b.meta().id));
    s.song = song_b;
    s.session_id = rizz_core::ProjectId::new();

    finish(&mut s, job_4)?;
    assert!(!s.song.ctl.browser_import_active());
    assert!(s.grain_panel.importing_print.is_none());
    assert!(std::sync::Arc::ptr_eq(s.song.doc(), &before_b));
    assert!(list_wavs(&media_dir_b)?.is_empty());

    let wavs_after_4 = list_wavs(&media_dir_a)?;
    assert_eq!(wavs_after_4.len(), 4);
    assert_eq!(hash_file(&wav_1)?, hash_1);
    assert_eq!(hash_file(&wav_2)?, hash_2);
    assert_eq!(hash_file(&wav_3)?, hash_3);
    Ok(())
}

#[test]
fn cancel_after_wav_publication_before_import_recovers_independent_wav_without_overwrite()
-> Result<()> {
    let read_bytes = |p: &Path| -> Result<Vec<u8>> { Ok(std::fs::read(p)?) };
    let list_wavs = |dir: &Path| -> Result<Vec<std::path::PathBuf>> {
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let mut out: Vec<_> = std::fs::read_dir(dir)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("wav"))
            .collect();
        out.sort();
        Ok(out)
    };

    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = fixture_with(folder.path(), |i| {
        ((std::f32::consts::TAU * 220.0 * (i as f32 / 48_000.0)).sin() * 14000.0) as i16
    })?;
    s.grain_panel.instrument.phrase.text = "60:96 64:90".into();
    let media_dir = folder
        .path()
        .join(format!("Rune Media {}", s.song.doc().meta().id));
    let before = s.song.doc().clone();
    let depth = s.song.ctl.undo_stack().undo_len();
    let track = s.song.doc().tracks()[0].id();

    // 1. Start print and wait until the worker has ALREADY published the WAV on disk,
    //    strictly before poll/import runs.
    let rev = s.grain_panel.revision;
    start(&mut s, rev, true)?;
    let until = Instant::now() + Duration::from_secs(15);
    while !s
        .grain_panel
        .instrument
        .job
        .as_ref()
        .is_some_and(|j| j.handle.is_finished())
    {
        assert!(Instant::now() < until, "print worker did not finish");
        std::thread::sleep(Duration::from_millis(5));
    }
    let published_wavs = list_wavs(&media_dir)?;
    assert_eq!(
        published_wavs.len(),
        1,
        "expected 1 published WAV before cancel"
    );
    let independent_wav = published_wavs[0].clone();
    let independent_bytes = read_bytes(&independent_wav)?;

    // 2. Cancel via grain_panel::interrupt AFTER WAV publication, BEFORE import.
    crate::grain_panel::interrupt(&mut s);
    let job = s
        .grain_panel
        .instrument
        .job
        .take()
        .context("cancelled print job must still be drained cleanly")?;
    finish(&mut s, job)?;

    // Import is skipped, document/history untouched, and notice points to Rune Media.
    assert!(
        s.notice.contains("Rune Media") && s.notice.contains("target changed, import skipped"),
        "unexpected cancel notice: {}",
        s.notice
    );
    assert!(!s.song.ctl.browser_import_active());
    assert!(s.grain_panel.importing_print.is_none());
    assert!(std::sync::Arc::ptr_eq(&before, s.song.doc()));
    assert_eq!(s.song.ctl.undo_stack().undo_len(), depth);

    // 3. Verify the published WAV is a valid, independent audio file with nonzero PCM,
    //    and recover it directly into the project at tick 960.
    let published_pcm: Vec<f32> = hound::WavReader::open(&independent_wav)?
        .samples::<f32>()
        .collect::<std::result::Result<_, _>>()?;
    assert!(!published_pcm.is_empty());
    assert!(published_pcm.iter().all(|v| v.is_finite()));
    assert!(published_pcm.iter().any(|v| v.abs() > 1e-4));

    let recovered_clip = s.song.ctl.import_audio(&independent_wav, track, 960)?;
    s.song.reindex();
    let clip = s
        .song
        .doc()
        .track(track)
        .unwrap()
        .clip(recovered_clip)
        .unwrap();
    assert_eq!(clip.start().get(), 960);
    let media = s
        .song
        .doc()
        .media()
        .get(&clip.media())
        .context("recovered media missing")?;
    let recovered_pcm: Vec<f32> = hound::WavReader::open(media.path_absolute())?
        .samples::<f32>()
        .collect::<std::result::Result<_, _>>()?;
    assert_eq!(recovered_pcm, published_pcm);
    assert_eq!(read_bytes(&independent_wav)?, independent_bytes);

    // 4. Subsequent fresh print publishes a second unique WAV without overwriting the recovered file.
    s.select_clip(0, 0);
    crate::grain_panel::project::request(&mut s);
    let until = Instant::now() + Duration::from_secs(15);
    while s.grain_panel.loader.waiting() {
        crate::grain_panel::project::poll(&mut s);
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    }
    let job_2 = print_job(&mut s)?;
    let Output::Printed(file_2, _) = job_2.handle.join().unwrap()? else {
        anyhow::bail!("expected second published print");
    };
    let wav_2 = file_2.import_path()?.to_path_buf();
    assert_ne!(wav_2, independent_wav);
    assert_eq!(list_wavs(&media_dir)?.len(), 2);
    assert_eq!(read_bytes(&independent_wav)?, independent_bytes);
    Ok(())
}

#[test]
fn texture_controls_verify_units_endpoints_reset_one_at_a_time_pcm_deltas_monitor_and_empty_source()
-> Result<()> {
    let rms_max_delta = |a: &[f32], b: &[f32]| -> (f32, f32) {
        let len = a.len().min(b.len()).max(1);
        let mut sum_sq = 0.0_f64;
        let mut max_abs = 0.0_f32;
        for (&x, &y) in a.iter().zip(b.iter()) {
            let d = (x - y).abs();
            max_abs = max_abs.max(d);
            sum_sq += f64::from(d) * f64::from(d);
        }
        ((sum_sq / len as f64).sqrt() as f32, max_abs)
    };

    // Fixed generated asymmetric stereo source (48 kHz, 1 second):
    // First half: low-frequency harmonic tone (220 Hz L / 330 Hz R, rising envelope).
    // Second half: high-frequency asymmetric tone (770 Hz L / 1110 Hz R, falling envelope).
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = fixture_frames(folder.path(), |i| {
        let t = i as f32 / 48_000.0;
        if i < 24_000 {
            let env = 0.25 + 0.55 * (i as f32 / 24_000.0);
            let l = (std::f32::consts::TAU * 220.0 * t).sin() * env;
            let r = (std::f32::consts::TAU * 330.0 * t).sin() * env * 0.7;
            [(l * 16000.0) as i16, (r * 16000.0) as i16]
        } else {
            let env = 0.85 - 0.5 * ((i - 24_000) as f32 / 24_000.0);
            let l = (std::f32::consts::TAU * 770.0 * t).sin() * env * 0.6;
            let r = (std::f32::consts::TAU * 1110.0 * t).sin() * env;
            [(l * 16000.0) as i16, (r * 16000.0) as i16]
        }
    })?;
    s.grain_panel.instrument.phrase.text = "60".into();

    // 1. Verify empty-source refusal cleanly without panic.
    assert!(GrainVoice::prepare(Vec::new(), 48_000, 48_000).is_err());

    // 2. Verify endpoints, units readback, and Delete reset for Size, Density, Pitch, Position, and Spray.
    let mut rt = rune::Runtime::new(
        s,
        |s: &Studio, cx: &mut rune::Cx<Studio>| super::super::view(s, cx, 760., 460.),
        (760., 460.),
        rune::Env::new(true, 1.),
    );
    rt.frame(0.);
    let has_text = |rt: &rune::Runtime<Studio>, needle: &str| {
        rt.elements()
            .iter()
            .any(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.contains(needle)))
    };
    assert!(has_text(&rt, "80 ms"));
    assert!(has_text(&rt, "20 grains/s"));
    assert!(has_text(&rt, "0 st"));

    for (field, key, below, min, above, max, default, unit) in [
        (
            Field::Size,
            "grain-size",
            0.1,
            1.0,
            999.0,
            500.0,
            80.0,
            "ms",
        ),
        (
            Field::Density,
            "grain-density",
            1.0,
            4.0,
            250.0,
            100.0,
            20.0,
            "grains/s",
        ),
        (
            Field::Pitch,
            "grain-pitch",
            -48.0,
            -24.0,
            48.0,
            24.0,
            0.0,
            "st",
        ),
    ] {
        rt.update(|s, tx| {
            adjust(s, field, below);
            tx.instant();
        });
        rt.frame(0.016);
        assert!(has_text(&rt, &format!("{min} {unit}")));
        rt.update(|s, tx| {
            adjust(s, field, above);
            tx.instant();
        });
        rt.frame(0.016);
        assert!(has_text(&rt, &format!("{max} {unit}")));
        rt.update(|_, tx| tx.focus(key, true));
        rt.frame(0.016);
        let del = rune::KeyEvent::from(rune::Key::Delete);
        rt.key(del.clone());
        rt.key_up(del);
        rt.frame(0.016);
        assert!(has_text(&rt, &format!("{default} {unit}")));
    }

    // Position and Spray endpoints & default reset.
    let s = &mut rt.state;
    {
        let cap = s.grain_panel.capture.as_mut().unwrap();
        cap.preview.position = 0.0;
        cap.preview.spray = 0.0;
        assert_eq!((cap.preview.position, cap.preview.spray), (0.0, 0.0));
        cap.preview.position = 1.0;
        cap.preview.spray = 1.0;
        assert_eq!((cap.preview.position, cap.preview.spray), (1.0, 1.0));
        cap.preview.position = 0.5;
        cap.preview.spray = 0.15;
    }

    // 3. Dry PCM repeat floor vs one-at-a-time control deltas on the fixed asymmetric source.
    let render_dry = |s: &mut Studio| -> Result<Vec<f32>> {
        let Output::Printed(file, _) = print_job(s)?.handle.join().unwrap()? else {
            anyhow::bail!("Expected a published print");
        };
        let mut wav = hound::WavReader::open(file.import_path()?)?;
        Ok(wav
            .samples::<f32>()
            .collect::<std::result::Result<_, _>>()?)
    };
    let set_all = |s: &mut Studio, size: f32, density: f32, pitch: f32, pos: f32, spray: f32| {
        adjust(s, Field::Size, size);
        adjust(s, Field::Density, density);
        adjust(s, Field::Pitch, pitch);
        let cap = s.grain_panel.capture.as_mut().unwrap();
        cap.preview.position = pos;
        cap.preview.spray = spray;
    };

    set_all(s, 80., 20., 0., 0.5, 0.15);
    let base_a = render_dry(s)?;
    let base_b = render_dry(s)?;
    let (floor_rms, floor_max) = rms_max_delta(&base_a, &base_b);
    assert!(floor_max < 1e-6, "repeat floor too high: {floor_max}");

    let cases: [(&str, [f32; 5]); 5] = [
        ("size", [220., 20., 0., 0.5, 0.15]),
        ("density", [80., 60., 0., 0.5, 0.15]),
        ("pitch", [80., 20., 7., 0.5, 0.15]),
        ("position", [80., 20., 0., 0.15, 0.15]),
        ("spray", [80., 20., 0., 0.5, 0.85]),
    ];
    for (name, [sz, dn, pt, po, sp]) in cases {
        set_all(s, sz, dn, pt, po, sp);
        let rendered = render_dry(s)?;
        assert!(rendered.iter().all(|x| x.is_finite()));
        let (rms, max_abs) = rms_max_delta(&base_a, &rendered);
        eprintln!(
            "I12_DRY_DELTA {name}: rms={rms:.6} max_abs={max_abs:.6} floor_max={floor_max:.6}"
        );
        assert!(
            rms > floor_rms + 1e-3 && max_abs > floor_max + 1e-2,
            "{name} delta too small: rms={rms} max_abs={max_abs}"
        );
    }

    // 4. Separate live monitor evidence (keys path).
    set_all(s, 80., 20., 0., 0.5, 0.15);
    let mon_base = fresh_tap(s, 60)?;
    set_all(s, 80., 20., 12., 0.5, 0.15);
    let mon_pitch = fresh_tap(s, 60)?;
    set_all(s, 80., 20., 0., 0.15, 0.15);
    let mon_pos = fresh_tap(s, 60)?;
    let (mon_pitch_rms, mon_pitch_max) = rms_max_delta(&mon_base, &mon_pitch);
    let (mon_pos_rms, mon_pos_max) = rms_max_delta(&mon_base, &mon_pos);
    eprintln!(
        "I12_MON_DELTA pitch: rms={mon_pitch_rms:.6} max_abs={mon_pitch_max:.6} | position: rms={mon_pos_rms:.6} max_abs={mon_pos_max:.6}"
    );
    assert!(mon_pitch_rms > 1e-3 && mon_pitch_max > 1e-2);
    assert!(mon_pos_rms > 1e-3 && mon_pos_max > 1e-2);
    Ok(())
}

fn grain_focus_panel(root: &Path) -> Result<rune::Runtime<Studio>> {
    use rune::{Cx, Env, Runtime, el};
    let s = print_fixture(root)?;
    let mut rt = Runtime::new(
        s,
        |s, cx: &mut Cx<Studio>| {
            col()
                .size(800., 400.)
                .on_window_focus(|s: &mut Studio, focused, _| crate::typing::focus(s, focused))
                .child(
                    el().key("outside-control")
                        .role("button")
                        .label("Outside")
                        .size(80., 28.)
                        .focusable(true),
                )
                .child(super::super::view(s, cx, 800., 360.))
        },
        (800., 400.),
        Env::new(true, 1.),
    );
    rt.window_focus(true);
    rt.frame(0.);
    Ok(rt)
}

#[test]
fn mounted_grain_dirty_close_quit_cancel_retires_gate_and_pending_prepare() -> Result<()> {
    for (quit, native, pending) in [
        (false, true, false),
        (true, true, true),
        (true, false, false),
        (false, false, true),
    ] {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let mut s = print_fixture(folder.path())?;
        s.paths.local = folder.path().join("profile");
        let session = s.session_id;
        let doc = s.song.doc().clone();
        let revision = s.grain_panel.revision;
        assert!(s.song.ctl.undo_stack().is_dirty());
        let size = (1440., 900.);
        let mut rt =
            crate::studio_input(crate::AppSpec::without_init("Studio", size, crate::view), s)
                .headless_runtime(size, rune::Env::new(true, 1.));
        // No poll: neither gate expiry nor worker completion can mask the transition.
        rt.poll = None;
        rt.window_focus(true);
        rt.frame(0.);
        assert!(rt.find("grain-prepare").is_some());
        start(&mut rt.state, revision, false)?;
        if !pending {
            let job = rt.state.grain_panel.instrument.job.take().unwrap();
            finish(&mut rt.state, job)?;
            rt.update(|_, tx| tx.instant());
            rt.frame(0.016);
            rt.click("grain-note-60");
            assert!(rt.state.grain_panel.instrument.gate.is_some());
        }
        let epoch = rt.state.grain_panel.instrument.monitor_epoch;
        rt.update(|s, tx| {
            match (native, quit) {
                (true, false) => assert!(matches!(
                    crate::session::close_request(s, tx),
                    rune::CloseResponse::Defer
                )),
                (true, true) => assert!(matches!(
                    crate::session::quit_request(s, tx),
                    rune::QuitResponse::Defer
                )),
                (false, false) => s.request(crate::Transition::Close, tx),
                (false, true) => s.request(crate::Transition::Quit, tx),
            }
            assert!(matches!(
                (quit, &s.prompt),
                (true, Some(crate::Transition::Quit)) | (false, Some(crate::Transition::Close))
            ));
            // Must already be retired before the modal can move keyboard focus.
            let state = &s.grain_panel.instrument;
            assert_eq!(state.monitor_epoch, epoch.wrapping_add(1));
            assert!(state.ready.is_none() && state.gate.is_none() && state.cue.is_none());
            assert_eq!(state.busy(), pending);
            assert!(!prepare_enabled(s));
        });
        rt.frame(0.016);
        rt.frame(0.016);
        assert!(rt.find("unsaved").is_some());
        rt.click("cancel-discard");
        rt.frame(0.016);
        assert!(rt.state.prompt.is_none() && !rt.state.allow_close);
        if pending {
            let stale = rt.state.grain_panel.instrument.job.take().unwrap();
            assert!(!stale.stamp.current(&rt.state));
            finish(&mut rt.state, stale)?;
        }
        let state = &rt.state.grain_panel.instrument;
        assert_eq!(state.monitor_epoch, epoch.wrapping_add(1));
        assert!(state.ready.is_none() && state.gate.is_none() && state.cue.is_none());
        assert_eq!(rt.state.session_id, session);
        assert!(std::sync::Arc::ptr_eq(rt.state.song.doc(), &doc));
        assert!(rt.state.song.ctl.undo_stack().is_dirty());
        assert_eq!(rt.state.grain_panel.revision, revision);
        assert!(prepare_enabled(&rt.state));
        start(&mut rt.state, revision, false)?;
        let fresh = rt.state.grain_panel.instrument.job.take().unwrap();
        finish(&mut rt.state, fresh)?;
        assert!(ready(&rt.state));
    }
    Ok(())
}

#[test]
fn grain_prepare_waits_one_worker_slot_and_never_revives_a_cancelled_request() -> Result<()> {
    for outcome in ["drain", "blur", "timeout"] {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let mut rt = grain_focus_panel(folder.path())?;
        rt.poll = None;
        rt.click("grain-prepare");
        let until = Instant::now() + Duration::from_secs(15);
        while !rt
            .state
            .grain_panel
            .instrument
            .job
            .as_ref()
            .unwrap()
            .handle
            .is_finished()
        {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(1));
        }
        let start = Instant::now();
        for ms in [0, 12, 249] {
            rt.update(|s, tx| {
                assert!(!poll_completion(
                    s,
                    tx,
                    start + Duration::from_millis(ms),
                    |_| false
                ));
            });
            assert!(rt.state.grain_panel.instrument.busy() && !ready(&rt.state));
        }
        if outcome == "blur" {
            rt.window_focus(false);
            rt.frame(0.016);
            rt.window_focus(true);
            rt.frame(0.016);
        }
        rt.update(|s, tx| {
            let ms = if outcome == "timeout" { 250 } else { 249 };
            assert!(poll_completion(
                s,
                tx,
                start + Duration::from_millis(ms),
                |_| {
                    assert_ne!(outcome, "blur", "stale worker queried monitor");
                    outcome == "drain"
                }
            ));
        });
        let state = &rt.state.grain_panel.instrument;
        assert!(!state.busy() && state.gate.is_none());
        assert_eq!(ready(&rt.state), outcome == "drain");
        assert_eq!(state.cue.is_some(), outcome == "drain");
        assert_eq!(
            rt.state
                .notice
                .contains("Finish the current keyboard block first"),
            outcome == "timeout"
        );
    }
    Ok(())
}

#[test]
fn grain_focus_pending_prepare_cannot_install_after_exit_and_return() -> Result<()> {
    for window_blur in [false, true] {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let mut rt = grain_focus_panel(folder.path())?;
        // Withhold polling so even a finished decode still occupies its slot.
        rt.poll = None;
        rt.update(|_, tx| tx.focus("grain-prepare", true));
        rt.frame(0.016);
        assert_eq!(rt.presented_focus_key(), Some("grain-prepare"));
        let revision = rt.state.grain_panel.revision;
        let epoch = rt.state.grain_panel.instrument.monitor_epoch;
        start(&mut rt.state, revision, false)?;
        rt.update(|_, tx| tx.focus("grain-phrase", true));
        rt.frame(0.016);
        assert_eq!(rt.presented_focus_key(), Some("grain-phrase"));
        assert_eq!(rt.state.grain_panel.instrument.monitor_epoch, epoch);
        assert!(rt.state.grain_panel.instrument.busy());
        if window_blur {
            rt.window_focus(false);
        } else {
            rt.update(|_, tx| tx.focus("outside-control", true));
        }
        rt.frame(0.016);
        assert_ne!(rt.state.grain_panel.instrument.monitor_epoch, epoch);
        assert!(rt.state.grain_panel.instrument.busy());
        if window_blur {
            rt.window_focus(true);
        }
        rt.update(|_, tx| tx.focus("grain-phrase", true));
        rt.frame(0.016);
        let job = rt.state.grain_panel.instrument.job.take().unwrap();
        assert!(!job.stamp.current(&rt.state));
        finish(&mut rt.state, job)?;
        let state = &rt.state.grain_panel.instrument;
        assert!(state.ready.is_none() && state.gate.is_none() && state.cue.is_none());
        assert_eq!(rt.state.grain_panel.revision, revision);
        // A fresh request still works with exactly the same crop.
        start(&mut rt.state, revision, false)?;
        let fresh = rt.state.grain_panel.instrument.job.take().unwrap();
        finish(&mut rt.state, fresh)?;
        assert!(ready(&rt.state));
    }
    Ok(())
}

#[cfg(any(unix, windows))]
#[test]
fn grain_exit_to_pan_rejects_late_prepare_and_quit_rechecks_newer_edits() -> Result<()> {
    use rune::{AppSpec, Cx, Env, Key, KeyEvent, Mods, el};

    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = folder.path().join("Mixer.rizz");
    // Reopen the imported fixture so both the crop and the in-place save
    // target belong to the same clean generation.
    drop(
        print_fixture(folder.path())?
            .song
            .ctl
            .save_as_verified(&path)?,
    );
    let mut s = mount(crate::Score::load(&path, true)?)?;
    s.paths.local = folder.path().join("profile");
    assert!(s.target.is_some());
    let id = s.song.doc().tracks()[0].id();
    let size = (1100., 900.);
    let spec = AppSpec::without_init("Studio", size, |s: &Studio, cx: &mut Cx<Studio>| {
        let tree = el()
            .size(1100., 900.)
            .child(super::super::view(s, cx, 1100., 360.).absolute(0., 0.))
            .child(crate::mix::view(s, 1100., 540.).absolute(0., 360.));
        let p = crate::Palette::new(s.style, 1100., 900., 1.);
        crate::session::project_overlay(s, &p, 1100., 900., tree)
    });
    let mut rt = crate::studio_input(spec, s).headless_runtime(size, Env::new(true, 1.));
    // Hold both completions until their respective focus/quit boundaries.
    rt.poll = None;
    rt.window_focus(true);
    rt.frame(0.);
    rt.update(|_, tx| tx.focus("grain-prepare", true));
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("grain-prepare"));
    let revision = rt.state.grain_panel.revision;
    start(&mut rt.state, revision, false)?;
    let epoch = rt.state.grain_panel.instrument.monitor_epoch;
    let field = format!("mix-entry-pan-{id}");
    rt.click(&format!("mix-readout-pan-{id}"));
    rt.frame(0.016);
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some(field.as_str()));
    assert_ne!(rt.state.grain_panel.instrument.monitor_epoch, epoch);
    let job = rt.state.grain_panel.instrument.job.take().unwrap();
    assert!(!job.stamp.current(&rt.state));
    finish(&mut rt.state, job)?;
    assert!(!ready(&rt.state));

    let press = |rt: &mut rune::Runtime<Studio>, event: KeyEvent| {
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
    };
    let quit = KeyEvent {
        key: Key::Command('q'),
        mods: Mods::CMD
            | if cfg!(target_os = "macos") {
                Mods::LOGO
            } else {
                Mods::CTRL
            },
    };
    for ch in ["2", "5", "R"] {
        press(&mut rt, KeyEvent::from(Key::Text(ch.into())));
    }
    press(&mut rt, quit.clone());
    assert!(rt.state.prompt.is_none() && !rt.state.allow_close);
    assert_eq!(rt.presented_focus_key(), Some(field.as_str()));
    press(&mut rt, KeyEvent::from(Key::Enter));
    assert_eq!(rt.presented_focus_key(), Some("mix-bank"));
    assert_eq!(rt.state.song.doc().track(id).unwrap().pan(), 0.25);
    rt.update(Studio::save_current);
    assert!(rt.state.saving.is_some());
    rt.state.song.ctl.rename_track(id, "Newer edit")?;
    press(&mut rt, quit.clone());
    assert!(rt.state.notice.contains("Save in progress"));
    assert!(rt.state.prompt.is_none() && !rt.state.allow_close);
    crate::session::settle_save(&mut rt);
    assert!(rt.state.target.is_some() && rt.state.song.ctl.undo_stack().is_dirty());
    assert!(rt.state.prompt.is_none() && !rt.state.allow_close);
    press(&mut rt, quit);
    assert!(matches!(
        rt.state.prompt,
        Some(crate::session::Transition::Quit)
    ));
    rt.click("cancel-discard");
    rt.frame(0.016);
    assert!(rt.state.prompt.is_none() && !rt.state.allow_close);
    assert_eq!(rt.state.song.doc().track(id).unwrap().name(), "Newer edit");
    let saved = crate::Controller::open_preserving(&path, true)?;
    assert_eq!(saved.project().track(id).unwrap().pan(), 0.25);
    assert_ne!(saved.project().track(id).unwrap().name(), "Newer edit");
    Ok(())
}

#[test]
fn grain_focus_exit_through_phrase_stops_armed_pad() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut rt = grain_focus_panel(folder.path())?;
    rt.poll = None;
    let revision = rt.state.grain_panel.revision;
    start(&mut rt.state, revision, false)?;
    let job = rt.state.grain_panel.instrument.job.take().unwrap();
    finish(&mut rt.state, job)?;
    rt.frame(0.016);
    rt.update(|_, tx| tx.focus("grain-note-60", true));
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("grain-note-60"));
    play(&mut rt.state, revision, 60)?;
    let epoch = rt.state.grain_panel.instrument.monitor_epoch;
    rt.update(|_, tx| tx.focus("grain-phrase", true));
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("grain-phrase"));
    assert_eq!(rt.state.grain_panel.instrument.monitor_epoch, epoch);
    assert!(ready(&rt.state) && rt.state.grain_panel.instrument.gate.is_some());
    rt.update(|_, tx| tx.focus("outside-control", true));
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("outside-control"));
    let state = &rt.state.grain_panel.instrument;
    assert!(state.ready.is_none() && state.gate.is_none() && state.cue.is_none());
    assert_ne!(state.monitor_epoch, epoch);
    Ok(())
}

#[test]
fn grain_audition_stops_on_window_and_panel_focus_loss_while_keeping_intra_instrument_focus()
-> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut rt = grain_focus_panel(folder.path())?;
    rt.poll = Some(crate::poll);

    // 1. Prepare keys and tap C4; moving focus within grain-instrument keeps audition armed.
    let prepare_and_tap = |rt: &mut rune::Runtime<Studio>| -> Result<()> {
        rt.click("grain-prepare");
        let until = Instant::now() + Duration::from_secs(15);
        while !ready(&rt.state) {
            assert!(Instant::now() < until, "{}", rt.state.notice);
            rt.frame(0.016);
            std::thread::sleep(Duration::from_millis(5));
        }
        rt.update(|_, tx| tx.focus("grain-note-60", true));
        rt.frame(0.016);
        let enter = rune::KeyEvent::from(rune::Key::Enter);
        rt.key(enter.clone());
        rt.key_up(enter);
        rt.frame(0.016);
        assert!(ready(&rt.state));
        assert!(rt.state.grain_panel.instrument.gate.is_some());
        Ok(())
    };

    prepare_and_tap(&mut rt)?;
    let epoch_before = rt.state.grain_panel.instrument.monitor_epoch;
    rt.update(|_, tx| tx.focus("grain-note-64", true));
    rt.frame(0.016);
    assert!(
        ready(&rt.state),
        "intra-instrument focus move must keep audition armed"
    );
    assert_eq!(rt.state.grain_panel.instrument.monitor_epoch, epoch_before);

    let pad = rt.presented("grain-note-60").unwrap().0;
    rt.click("grain-hold");
    rt.frame(0.016);
    assert!(rt.state.grain_panel.instrument.hold);
    rt.click("grain-note-60");
    rt.frame(0.016);
    assert!(rt.state.grain_panel.instrument.gate.is_none());
    let before = Instant::now();
    rt.click("grain-note-60");
    rt.frame(0.016);
    let gate = rt.state.grain_panel.instrument.gate;
    let (pitch, end) = gate.unwrap();
    assert_eq!(pitch, 60);
    assert!((before..=Instant::now()).contains(&(end - Duration::from_secs(30))));
    assert_eq!(rt.presented("grain-note-60").unwrap().0, pad);
    rt.update(|_, tx| tx.focus("grain-pitch", true));
    rt.frame(0.016);
    let up = rune::KeyEvent::from(rune::Key::Up);
    rt.key(up.clone());
    rt.key_up(up);
    rt.frame(0.016);
    assert_eq!(live_controls(&rt.state).unwrap()[3], 1.);
    assert_eq!(rt.state.grain_panel.instrument.gate, gate);
    assert_eq!(rt.state.grain_panel.instrument.monitor_epoch, epoch_before);
    assert!(ready(&rt.state));

    rt.click("grain-hold");
    rt.frame(0.016);
    assert!(!rt.state.grain_panel.instrument.hold);
    assert!(rt.state.grain_panel.instrument.gate.is_none());
    rt.click("grain-hold");
    rt.frame(0.016);
    rt.click("grain-note-60");
    rt.frame(0.016);
    rt.state.grain_panel.instrument.gate.as_mut().unwrap().1 = Instant::now();
    rt.frame(0.016);
    assert!(rt.state.grain_panel.instrument.gate.is_none());
    rt.click("grain-note-60");
    rt.frame(0.016);
    assert!(rt.state.grain_panel.instrument.gate.is_some());

    // 2. Moving focus outside the panel stops audition immediately.
    rt.update(|_, tx| tx.focus("outside-control", true));
    rt.frame(0.016);
    assert!(
        !ready(&rt.state),
        "panel focus loss must stop Granular audition"
    );
    assert!(rt.state.grain_panel.instrument.gate.is_none());
    assert!(rt.state.grain_panel.instrument.cue.is_none());
    assert_ne!(rt.state.grain_panel.instrument.monitor_epoch, epoch_before);

    // 3. Window deactivation stops audition immediately too.
    prepare_and_tap(&mut rt)?;
    let epoch_window = rt.state.grain_panel.instrument.monitor_epoch;
    rt.window_focus(false);
    rt.frame(0.016);
    assert!(
        !ready(&rt.state),
        "window focus loss must stop Granular audition"
    );
    assert!(rt.state.grain_panel.instrument.gate.is_none());
    assert!(rt.state.grain_panel.instrument.cue.is_none());
    assert_ne!(rt.state.grain_panel.instrument.monitor_epoch, epoch_window);
    Ok(())
}

#[test]
fn mounted_44k1_trimmed_crop_prints_with_exact_native_region_and_render_rate() -> Result<()> {
    use rizzdaw_rune::controller::manifold::grain_voice::print::recipe::Recipe;

    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = fixture_at_rate(folder.path(), 44_100, 44_100, |i| {
        if i < 22_050 { -10_000 } else { 10_000 }
    })?;
    let source_clip = s.selected().context("missing 44.1 kHz source")?.id();
    s.song
        .ctl
        .trim_clip(source_clip, rizz_core::edit::TrimEdge::Start, 960)?;
    s.song.reindex();

    let mut rt = reload_grain_panel(s)?;
    rt.poll = Some(crate::poll);
    let crop_of = |s: &Studio| match &s.grain_panel.capture.as_ref().unwrap().origin {
        Origin::Clip { crop, .. } => (crop.bounds, crop.current),
        Origin::Reference { .. } => panic!("expected clip origin"),
    };
    let (bounds, _) = crop_of(&rt.state);
    assert_eq!(
        bounds,
        Span {
            start: 22_050,
            end: 44_100
        }
    );
    let exact = Span {
        start: 23_111,
        end: 35_777,
    };
    rt.update(|s, tx| {
        let capture = s.grain_panel.capture.as_mut().unwrap();
        let Origin::Clip { crop, .. } = &mut capture.origin else {
            panic!("expected clip origin")
        };
        assert!(crop.set(exact));
        tx.instant();
    });
    rt.frame(0.016);
    assert_eq!(crop_of(&rt.state).1, exact);

    let clips_before: std::collections::HashSet<_> = rt
        .state
        .song
        .doc()
        .tracks()
        .iter()
        .flat_map(|t| t.clips().iter().map(|c| c.id()))
        .collect();
    rt.click("grain-print");
    pump_until(&mut rt, "44.1 kHz trimmed crop print", |s| {
        !s.song.ctl.browser_import_active()
            && s.song
                .doc()
                .tracks()
                .iter()
                .flat_map(|t| t.clips().iter())
                .any(|c| !clips_before.contains(&c.id()))
    })?;
    let printed = rt
        .state
        .song
        .doc()
        .tracks()
        .iter()
        .flat_map(|t| t.clips().iter())
        .find(|c| !clips_before.contains(&c.id()))
        .context("missing printed 44.1 kHz take")?;
    let recipe = Recipe::recall(rt.state.song.doc(), printed)?;
    assert_eq!(recipe.rate, rt.state.song.ctl.render_rate());
    assert_eq!(recipe.source.rate(), 44_100);
    assert_eq!(recipe.bounds, bounds.start..bounds.end);
    assert_eq!(recipe.source.region(), exact.start..exact.end);

    let audio = rt
        .state
        .song
        .ctl
        .native_audio(printed.media())
        .context("printed WAV is offline")?;
    assert_eq!(audio.sample_rate(), rt.state.song.ctl.render_rate());
    assert_eq!(audio.num_channels(), 2);
    assert!(audio.frames() > 0);
    assert!(
        audio
            .channels()
            .iter()
            .any(|ch| ch.iter().any(|x| x.abs() > 1e-4))
    );
    Ok(())
}

#[test]
fn grain_44k1_final_frame_tick_rounding_is_deterministic_on_reload() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = crate::Controller::create(&folder.path().join("Rounding.rizz"))?;
    let mut song = crate::Score::load(&path, true)?;
    for (name, frames) in [("Exact4410.wav", 4_410), ("Rounded4411.wav", 4_411)] {
        let source = folder.path().join(name);
        let mut wav = hound::WavWriter::create(
            &source,
            hound::WavSpec {
                channels: 1,
                sample_rate: 44_100,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )?;
        for i in 0..frames {
            wav.write_sample((8_000 + i as i16 % 128).min(12_000))?;
        }
        wav.finalize()?;
        let track = if frames == 4_410 {
            song.doc().tracks()[0].id()
        } else {
            song.ctl.add_track("Rounded tail")?
        };
        song.ctl.import_audio(&source, track, 0)?;
    }
    song.reindex();
    let exact_clip = song.doc().tracks()[0].clips()[0].id();
    let rounded_clip = song.doc().tracks()[1].clips()[0].id();
    for clip in [exact_clip, rounded_clip] {
        let (_, region) = song.ctl.sampler_region(clip)?;
        assert_eq!(region, 0..4_410);
    }
    assert_eq!(
        song.doc().tracks()[0].clips()[0].length(),
        song.doc().tracks()[1].clips()[0].length()
    );
    assert_eq!(
        song.doc().media()[&song.doc().tracks()[1].clips()[0].media()].length_frames(),
        4_411
    );

    let saved = folder.path().join("RoundingSaved.rizz");
    song.ctl.save_as(&saved)?;
    drop(song);
    let reopened = crate::Score::load(&saved, true)?;
    for clip in [exact_clip, rounded_clip] {
        let (_, region) = reopened.ctl.sampler_region(clip)?;
        assert_eq!(region, 0..4_410);
    }

    let mut s = mount(reopened)?;
    let bounds = match &s.grain_panel.capture.as_ref().unwrap().origin {
        Origin::Clip { crop, .. } => crop.bounds,
        Origin::Reference { .. } => panic!("expected clip origin"),
    };
    assert_eq!(
        bounds,
        Span {
            start: 0,
            end: 4_410
        }
    );

    s.select_clip(1, 0);
    project::request(&mut s);
    let until = Instant::now() + Duration::from_secs(15);
    while s.grain_panel.loader.waiting() {
        project::poll(&mut s);
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    }
    let capture = s
        .grain_panel
        .capture
        .as_ref()
        .context("rounded 44.1 kHz source failed to load")?;
    assert_eq!(capture.sample_rate, 44_100);
    match &capture.origin {
        Origin::Clip { crop, .. } => assert_eq!(
            crop.bounds,
            Span {
                start: 0,
                end: 4_410
            }
        ),
        Origin::Reference { .. } => panic!("expected clip origin"),
    }
    assert_eq!(
        s.song.doc().media()[&s.selected().unwrap().media()].length_frames(),
        4_411
    );
    Ok(())
}

fn write_test_wav(
    path: &Path,
    frames: usize,
    rate: u32,
    sample: impl Fn(usize) -> i16,
) -> Result<()> {
    let mut wav = hound::WavWriter::create(
        path,
        hound::WavSpec {
            channels: 1,
            sample_rate: rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )?;
    for i in 0..frames {
        wav.write_sample(sample(i))?;
    }
    wav.finalize()?;
    Ok(())
}

fn mounted_grain_runtime(s: Studio) -> rune::Runtime<Studio> {
    let mut rt = rune::Runtime::new(
        s,
        |s, cx: &mut rune::Cx<Studio>| super::super::view(s, cx, 760., 460.),
        (760., 460.),
        rune::Env::new(true, 1.),
    );
    rt.frame(0.);
    rt
}

fn crop_bounds(s: &Studio) -> (Span, Span) {
    match &s.grain_panel.capture.as_ref().unwrap().origin {
        Origin::Clip { crop, .. } => (crop.bounds, crop.current),
        Origin::Reference { .. } => panic!("expected clip origin"),
    }
}

#[test]
fn mounted_captured_audio_trim_undo_during_decode_refuses_stale_result_and_requires_reload()
-> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = print_fixture(folder.path())?;
    let original_doc = s.song.doc().clone();
    let original_bounds = crop_bounds(&s).0;
    let source_clip = s.selected().context("missing source clip")?.id();

    // Start a fresh asynchronous verification, then trim the same clip before
    // the worker result can be consumed.
    project::request(&mut s);
    assert!(s.grain_panel.capture.is_none());
    project::poll(&mut s);
    assert!(s.grain_panel.loader.waiting());
    let undo_before = s.song.ctl.undo_stack().undo_len();
    s.song
        .ctl
        .trim_clip(source_clip, rizz_core::edit::TrimEdge::Start, 960)?;
    assert!(!std::sync::Arc::ptr_eq(&original_doc, s.song.doc()));
    assert_eq!(s.song.ctl.undo_stack().undo_len(), undo_before + 1);

    let mut rt = mounted_grain_runtime(s);
    rt.poll = None;
    rt.frame(0.016);
    assert!(rt.state.grain_panel.loader.waiting());

    // The first service after the trim refuses the pending selection. No
    // capture from the old revision may land, and the only document edit is
    // the explicit trim itself.
    assert!(project::poll(&mut rt.state));
    assert!(!rt.state.grain_panel.loader.waiting());
    assert!(rt.state.grain_panel.capture.is_none());
    assert_eq!(
        rt.state.grain_panel.loader.status(),
        Some("Project or selection changed. Load a clip to start again.")
    );
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), undo_before + 1);

    // Undo restores the original document bytes/identity, but not the stale
    // Grain capture or worker authorization. Give the detached worker time to
    // finish; it still cannot land or mutate the document.
    rt.update(|s, tx| {
        assert!(s.song.ctl.undo().unwrap());
        s.song.reindex();
        tx.instant();
    });
    rt.frame(0.016);
    assert!(std::sync::Arc::ptr_eq(&original_doc, rt.state.song.doc()));
    rt.poll = Some(crate::poll);
    for _ in 0..8 {
        rt.frame(0.016);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(rt.state.grain_panel.capture.is_none());
    assert!(std::sync::Arc::ptr_eq(&original_doc, rt.state.song.doc()));
    assert!(!rt.state.song.ctl.browser_import_active());

    // Explicitly loading the now-current clip is the only recovery path.
    rt.click("grain-selected-clip");
    pump_until(&mut rt, "reload after trim undo", |s| {
        s.grain_panel.capture.as_ref().is_some_and(|c| c.current(s))
    })?;
    assert_eq!(crop_bounds(&rt.state).0, original_bounds);
    assert!(std::sync::Arc::ptr_eq(&original_doc, rt.state.song.doc()));
    Ok(())
}

#[test]
fn mounted_nonzero_source_offset_uses_absolute_crop_frames_through_prepare_and_print() -> Result<()>
{
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = crate::Controller::create(&folder.path().join("NonzeroOffset.rizz"))?;
    let mut song = crate::Score::load(&path, true)?;
    let source = folder.path().join("OffsetStep.wav");
    write_test_wav(&source, 48_000, 48_000, |i| {
        if i < 24_000 { -12_000 } else { 12_000 }
    })?;
    let track = song.ctl.add_track("Offset Source")?;
    let clip = song.ctl.import_audio(&source, track, 0)?;
    song.ctl
        .trim_clip(clip, rizz_core::edit::TrimEdge::Start, 960)?;
    song.reindex();
    let lane = song
        .doc()
        .tracks()
        .iter()
        .position(|t| t.id() == track)
        .context("missing offset lane")?;
    assert_eq!(
        song.doc().track(track).unwrap().clips()[0]
            .source_offset()
            .get(),
        24_000
    );

    let mut s = Studio::new(song);
    s.switch(crate::Page::Arrange);
    s.layout = Default::default();
    workspace::open(&mut s);
    workspace::activate_editor(&mut s, crate::workspace::Panel::Grains);
    s.select_clip(lane, 0);
    s.grain_panel.instrument.phrase.text = "60".into();
    let before = s.song.doc().clone();
    let mut rt = mounted_grain_runtime(s);
    rt.poll = Some(crate::poll);
    rt.click("grain-selected-clip");
    pump_until(&mut rt, "nonzero source load", |s| {
        s.grain_panel.capture.as_ref().is_some_and(|c| c.current(s))
    })?;

    let (bounds, current) = crop_bounds(&rt.state);
    assert_eq!(
        bounds,
        Span {
            start: 24_000,
            end: 48_000
        }
    );
    assert_eq!(current, bounds);
    let capture = rt.state.grain_panel.capture.as_ref().unwrap();
    assert!(
        capture
            .original
            .peaks
            .iter()
            .all(|(low, high)| *low > 0. && *high > 0.),
        "nonzero-offset waveform included pre-offset negative PCM"
    );
    assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));

    // Exact entry remains absolute native frames, not zero-based crop frames.
    rt.update(|_, tx| tx.focus("grain-value-start", true));
    rt.frame(0.016);
    let enter = rune::KeyEvent::from(rune::Key::Enter);
    rt.key(enter.clone());
    rt.key_up(enter);
    rt.frame(0.016);
    rt.paste("24040");
    rt.frame(0.016);
    let enter = rune::KeyEvent::from(rune::Key::Enter);
    rt.key(enter.clone());
    rt.key_up(enter);
    rt.frame(0.016);
    assert_eq!(crop_bounds(&rt.state).1.start, 24_040);

    // Prepare and print the cropped nonzero-offset window; the stored recipe
    // must retain exactly that absolute native-frame region.
    rt.click("grain-prepare");
    pump_until(&mut rt, "nonzero source prepare", |s| ready(s))?;
    let printed_span = crop_bounds(&rt.state).1;
    let clips_before: std::collections::HashSet<_> = rt
        .state
        .song
        .doc()
        .tracks()
        .iter()
        .flat_map(|t| t.clips().iter().map(|c| c.id()))
        .collect();
    rt.click("grain-print");
    pump_until(&mut rt, "nonzero source print", |s| {
        !s.song.ctl.browser_import_active()
            && s.song
                .doc()
                .tracks()
                .iter()
                .flat_map(|t| t.clips().iter())
                .any(|c| !clips_before.contains(&c.id()))
    })?;
    let take = rt
        .state
        .song
        .doc()
        .tracks()
        .iter()
        .find_map(|t| t.clips().iter().find(|c| !clips_before.contains(&c.id())))
        .context("missing printed take")?;
    let recipe = Recipe::recall(rt.state.song.doc(), take)?;
    assert_eq!(recipe.source.region(), printed_span.start..printed_span.end);
    Ok(())
}

#[test]
fn mounted_exact_sixteen_frame_source_loads_and_fifteen_frame_source_refuses() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = crate::Controller::create(&folder.path().join("ShortBoundary.rizz"))?;
    let mut song = crate::Score::load(&path, true)?;
    let fifteen = folder.path().join("Fifteen.wav");
    let sixteen = folder.path().join("Sixteen.wav");
    write_test_wav(&fifteen, 15, 8_000, |_| 8_000)?;
    write_test_wav(&sixteen, 16, 8_000, |_| 8_000)?;
    let fifteen_track = song.ctl.add_track("Fifteen")?;
    let sixteen_track = song.ctl.add_track("Sixteen")?;
    song.ctl.import_audio(&fifteen, fifteen_track, 0)?;
    song.ctl.import_audio(&sixteen, sixteen_track, 0)?;
    song.reindex();
    let lane = |song: &crate::Score, track| {
        song.doc()
            .tracks()
            .iter()
            .position(|t| t.id() == track)
            .unwrap()
    };
    let fifteen_lane = lane(&song, fifteen_track);
    let sixteen_lane = lane(&song, sixteen_track);

    let mut s = Studio::new(song);
    s.switch(crate::Page::Arrange);
    s.layout = Default::default();
    workspace::open(&mut s);
    workspace::activate_editor(&mut s, crate::workspace::Panel::Grains);
    let before = s.song.doc().clone();
    let before_depth = s.song.ctl.undo_stack().undo_len();
    let mut rt = mounted_grain_runtime(s);
    rt.poll = Some(crate::poll);

    // Fifteen native frames is below the inclusive admission floor. The
    // mounted control is disabled as the safe refusal; a direct request also
    // fails cleanly in the loader without capture or document mutation.
    rt.update(|s, tx| {
        s.select_clip(fifteen_lane, 0);
        tx.instant();
    });
    rt.frame(0.016);
    assert!(
        rt.elements()
            .iter()
            .any(|e| !e.exiting && e.key.as_deref() == Some("grain-selected-clip") && e.disabled)
    );
    rt.update(|s, tx| {
        project::request(s);
        tx.instant();
    });
    rt.frame(0.016);
    pump_until(&mut rt, "fifteen-frame refusal", |s| {
        !s.grain_panel.loader.waiting()
    })?;
    assert!(rt.state.grain_panel.capture.is_none());
    assert_eq!(
        rt.state.grain_panel.loader.status(),
        Some("Choose unlocked audio at 8–192 kHz trimmed to 16–1,440,000 frames.")
    );
    assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), before_depth);

    // Exactly sixteen native frames is admitted and becomes a 0..16 absolute
    // crop without changing the project document.
    rt.update(|s, tx| {
        s.select_clip(sixteen_lane, 0);
        tx.instant();
    });
    rt.frame(0.016);
    rt.click("grain-selected-clip");
    pump_until(&mut rt, "sixteen-frame load", |s| {
        s.grain_panel.capture.as_ref().is_some_and(|c| c.current(s))
    })?;
    assert_eq!(crop_bounds(&rt.state).0, Span { start: 0, end: 16 });
    assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), before_depth);
    Ok(())
}

#[test]
fn mounted_delete_undo_and_project_replacement_refuse_held_print_without_document_mutation()
-> Result<()> {
    // Deletion → undo while Print is held: undo may restore the same clip ID,
    // but the held activation remains stale and cannot print or mutate.
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut rt = prepared_panel(folder.path())?;
    rt.poll = None;
    let original_doc = rt.state.song.doc().clone();
    let undo_before = rt.state.song.ctl.undo_stack().undo_len();
    let source_clip = rt.state.selected().context("missing source clip")?.id();
    let (x, y) = rt.find("grain-print").context("missing grain-print")?;
    rt.pointer_down(x, y);
    rt.frame(0.016);
    assert!(!rt.state.grain_panel.instrument.busy());
    rt.update(|s, tx| {
        s.song.ctl.delete_clip(source_clip).unwrap();
        tx.instant();
    });
    rt.frame(0.016);
    assert!(rt.find("grain-print").is_none());
    rt.update(|s, tx| {
        assert!(s.song.ctl.undo().unwrap());
        s.song.reindex();
        tx.instant();
    });
    rt.frame(0.016);
    assert!(std::sync::Arc::ptr_eq(&original_doc, rt.state.song.doc()));
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert!(!rt.state.grain_panel.instrument.busy());
    assert!(!rt.state.song.ctl.browser_import_active());
    assert!(!rt.state.song.ctl.grain_import_active());
    assert!(std::sync::Arc::ptr_eq(&original_doc, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), undo_before);
    rt.poll = Some(crate::poll);
    rt.frame(0.016);
    assert!(rt.state.grain_panel.capture.is_none());
    assert_eq!(
        rt.state.grain_panel.loader.status(),
        Some("Project or selection changed. Load a clip to start again.")
    );

    // Replacement project while Print is held: even a deliberately minimal
    // same-state swap cannot transfer the activation or mutate the new song.
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut rt = prepared_panel(folder.path())?;
    rt.poll = None;
    let other_path = crate::Controller::create(&folder.path().join("Other.rizz"))?;
    let other_song = crate::Score::load(&other_path, true)?;
    let other_doc = other_song.doc().clone();
    let (x, y) = rt.find("grain-print").context("missing grain-print")?;
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.update(|s, tx| {
        s.song = other_song;
        s.session_id = rizz_core::ProjectId::new();
        crate::workspace::interrupt(s);
        tx.instant();
    });
    rt.frame(0.016);
    assert!(rt.find("grain-print").is_none());
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert!(std::sync::Arc::ptr_eq(&other_doc, rt.state.song.doc()));
    assert!(!rt.state.grain_panel.instrument.busy());
    assert!(!rt.state.song.ctl.browser_import_active());
    assert!(!rt.state.song.ctl.grain_import_active());
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), 0);
    rt.poll = Some(crate::poll);
    rt.frame(0.016);
    assert!(rt.state.grain_panel.capture.is_none());
    Ok(())
}

#[test]
fn mounted_delete_undo_and_project_replacement_refuse_held_selected_clip_activation() -> Result<()>
{
    // Deletion → undo while the selected-clip load button is held: restoring
    // the same clip ID must not make the stale activation eligible again.
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = print_fixture(folder.path())?;
    let original_doc = s.song.doc().clone();
    let undo_before = s.song.ctl.undo_stack().undo_len();
    let source_clip = s.selected().context("missing source clip")?.id();
    s.grain_panel.capture = None;
    let mut rt = mounted_grain_runtime(s);
    rt.poll = None;
    let (x, y) = rt
        .find("grain-selected-clip")
        .context("missing grain-selected-clip")?;
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.update(|s, tx| {
        s.song.ctl.delete_clip(source_clip).unwrap();
        tx.instant();
    });
    rt.frame(0.016);
    rt.update(|s, tx| {
        assert!(s.song.ctl.undo().unwrap());
        s.song.reindex();
        tx.instant();
    });
    rt.frame(0.016);
    assert!(std::sync::Arc::ptr_eq(&original_doc, rt.state.song.doc()));
    rt.pointer_up(x, y);
    rt.frame(0.016);
    rt.poll = Some(crate::poll);
    for _ in 0..10 {
        rt.frame(0.016);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(rt.state.grain_panel.capture.is_none());
    assert!(!rt.state.grain_panel.loader.waiting());
    assert!(std::sync::Arc::ptr_eq(&original_doc, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), undo_before);

    // Replacement while the same control is held: the new project's document
    // and empty loader remain untouched after release.
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = print_fixture(folder.path())?;
    s.grain_panel.capture = None;
    let other_path = crate::Controller::create(&folder.path().join("Other.rizz"))?;
    let other_song = crate::Score::load(&other_path, true)?;
    let other_doc = other_song.doc().clone();
    let mut rt = mounted_grain_runtime(s);
    rt.poll = None;
    let (x, y) = rt
        .find("grain-selected-clip")
        .context("missing grain-selected-clip")?;
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.update(|s, tx| {
        s.song = other_song;
        s.session_id = rizz_core::ProjectId::new();
        crate::workspace::interrupt(s);
        tx.instant();
    });
    rt.frame(0.016);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    rt.poll = Some(crate::poll);
    for _ in 0..10 {
        rt.frame(0.016);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(rt.state.grain_panel.capture.is_none());
    assert!(!rt.state.grain_panel.loader.waiting());
    assert!(std::sync::Arc::ptr_eq(&other_doc, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), 0);
    Ok(())
}

#[test]
fn header_play_stop_preserves_preparation_for_first_same_pad_attack() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = fixture_frames(folder.path(), |_| [16_384, -8_192])?;
    s.paths.local = folder.path().join("profile");
    // The panel-only Stop regression bypasses the header's pointer and
    // focus handling. Exercise both real controls and both gesture edges.
    let size = (1440., 900.);
    let mut rt = crate::studio_input(crate::AppSpec::without_init("Studio", size, crate::view), s)
        .headless_runtime(size, rune::Env::new(true, 1.));
    rt.poll = Some(crate::poll);
    rt.window_focus(true);
    rt.frame(0.);
    rt.click("grain-prepare");
    pump_until(&mut rt, "prepare before transport", ready)?;
    rt.click("grain-hold");
    rt.frame(0.016);
    assert!(rt.state.grain_panel.instrument.hold);
    rt.click("grain-note-60");
    rt.frame(0.016);
    let snapshot = |rt: &rune::Runtime<Studio>| {
        let state = &rt.state.grain_panel.instrument;
        (
            ready(&rt.state),
            state.monitor_epoch,
            state.gate.map(|gate| gate.0),
        )
    };
    let initial = snapshot(&rt);
    assert!(initial.0 && initial.2 == Some(60));
    let mut trace = Vec::new();
    for button in ["play", "stop"] {
        let (x, y) = rt.find(button).context("missing transport button")?;
        rt.pointer_down(x, y);
        rt.frame(0.016);
        trace.push((
            button,
            "down",
            rt.presented_focus_key().map(str::to_owned),
            snapshot(&rt),
        ));
        rt.pointer_up(x, y);
        rt.frame(0.016);
        if button == "play" {
            pump_until(&mut rt, "Play acknowledgement", |s| s.playing)?;
        } else {
            pump_until(&mut rt, "Stop acknowledgement", |s| !s.playing)?;
        }
        trace.push((
            button,
            "up",
            rt.presented_focus_key().map(str::to_owned),
            snapshot(&rt),
        ));
    }
    let stopped = snapshot(&rt);
    let (x, y) = rt.find("grain-note-60").context("missing C4 after Stop")?;
    rt.pointer_down(x, y);
    rt.frame(0.016);
    let fresh = snapshot(&rt);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert_eq!(
        stopped,
        (true, initial.1, None),
        "transport edges: {trace:?}; fresh={fresh:?}"
    );
    assert_eq!(
        fresh,
        (true, initial.1, Some(60)),
        "transport edges: {trace:?}"
    );
    assert_eq!(
        snapshot(&rt),
        fresh,
        "pointer-up must not toggle Hold again"
    );
    rt.window_focus(false);
    rt.frame(0.016);
    assert!(!ready(&rt.state) && snapshot(&rt).2.is_none());
    Ok(())
}

#[test]
fn global_stop_in_place_clears_grain_gate_and_accepts_first_fresh_press() -> Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut rt = prepared_panel(folder.path())?;
    rt.click("grain-hold");
    rt.frame(0.016);
    assert!(rt.state.grain_panel.instrument.hold);
    rt.update(|_, tx| tx.focus("grain-note-60", true));
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("grain-note-60"));
    let key = rune::KeyEvent::from(rune::Key::Enter);
    rt.key(key.clone());
    rt.key_up(key.clone());
    rt.frame(0.016);
    assert_eq!(rt.state.grain_panel.instrument.gate.map(|x| x.0), Some(60));
    rt.state.stop_transport();
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("grain-note-60"));
    assert!(ready(&rt.state));
    let cleared = rt.state.grain_panel.instrument.gate.is_none();
    rt.key(key.clone());
    rt.key_up(key);
    rt.frame(0.016);
    let pitch = rt.state.grain_panel.instrument.gate.map(|x| x.0);
    assert_eq!(
        (cleared, pitch),
        (true, Some(60)),
        "global Stop and fresh pad attack"
    );
    assert!(rt.state.grain_panel.instrument.hold);
    // Also cancel a queued attack before the next service poll, twice.
    let rev = rt.state.grain_panel.revision;
    rt.state.stop_transport();
    play(&mut rt.state, rev, 60)?;
    rt.state.stop_transport();
    rt.state.stop_transport();
    assert!(rt.state.grain_panel.instrument.gate.is_none());
    play(&mut rt.state, rev, 60)?;
    assert_eq!(rt.state.grain_panel.instrument.gate.map(|x| x.0), Some(60));
    rt.state.stop_at(0);
    assert!(rt.state.grain_panel.instrument.gate.is_none());
    Ok(())
}
