//! Inject only at the capture worker's delivery boundary. The controller verifies
//! and imports the WAVs, builds the comp, saves the project and renders the mix.
use super::*;
use rizz_audio_io::fake::{FakeBackend, FakeDevice};
use std::fs;

struct Sandbox(PathBuf);

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// At 120 BPM and 48 kHz, each tick is 25 frames. Punch 967..1159 starts
// at frame 24_175; picking 1015..1111 replaces local frames 1200..3600.
const FILES: [&str; 2] = ["first.wav", "second.wav"];
type Stereo = [f32; 2];

fn markers() -> [Vec<Stereo>; 2] {
    let mut a = vec![[0.; 2]; 4800];
    let mut b = a.clone();
    a[0][1] = -0.125;
    a[1199][0] = 0.25;
    a[1200][0] = -0.5;
    a[3599][1] = 0.75;
    a[3600][1] = -0.25;
    a[4799][0] = 0.375;
    b[0][0] = 0.5;
    b[1199][1] = -0.375;
    b[1200][1] = 0.125;
    b[3599][0] = 0.25;
    b[3600][0] = -0.75;
    b[4799][1] = -0.5;
    [a, b]
}

struct MarkerInput(Option<Delivery>);

impl Input for MarkerInput {
    fn stop(&mut self) {}

    fn poll(&mut self) -> Option<Delivery> {
        self.0.take()
    }

    fn progress(&self, _: f64) -> Option<Progress> {
        None
    }
}

fn start_punch(ctl: &mut Controller, input: &[Vec<Stereo>; 2]) -> Result<Capture> {
    let track = ctl.project().tracks()[0].id();
    start_punch_on(ctl, track, 48_000, FILES, input)
}

fn start_punch_on<const N: usize>(
    ctl: &mut Controller,
    track: TrackId,
    sample_rate: u32,
    names: [&str; N],
    input: &[Vec<Stereo>; N],
) -> Result<Capture> {
    start_delivery(
        ctl,
        track,
        u16::try_from(N)?,
        sample_rate,
        |folder, tick, spec| {
            let mut passes = Vec::new();
            for (name, pcm) in names.into_iter().zip(input) {
                passes.push(write_pass(folder.join(name), tick, spec, pcm)?);
            }
            Ok(Ok(passes))
        },
    )
}

fn write_pass(path: PathBuf, tick: i64, spec: hound::WavSpec, pcm: &[Stereo]) -> Result<Pass> {
    let mut wav = hound::WavWriter::create(&path, spec)?;
    for &sample in pcm.iter().flatten() {
        wav.write_sample(sample)?;
    }
    wav.finalize()?;
    Ok(Pass {
        path,
        tick,
        spec,
        frames: u32::try_from(pcm.len())?,
    })
}

// Fixture setup errors fail start; the synthetic worker result arrives on poll.
fn start_delivery(
    ctl: &mut Controller,
    track: TrackId,
    passes: u16,
    sample_rate: u32,
    deliver: impl FnOnce(&Path, i64, hound::WavSpec) -> Result<Delivery>,
) -> Result<Capture> {
    let mut capture = Capture::default();
    capture.arm(ctl, track)?;
    let (start, end) = ctl
        .project()
        .loop_range()
        .context("missing fixture punch")?;
    let plan = Settings {
        stereo: true,
        length: Length::PunchLoop,
        passes,
        ..Default::default()
    }
    .plan(ctl)?;
    assert_eq!(plan.duration, Some(end.get() - start.get()));
    capture.start_plan(ctl, plan, |folder, bpm, tick| {
        assert_eq!((bpm, tick), (120., start.get()));
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        Ok(Box::new(MarkerInput(Some(deliver(&folder, tick, spec)?))))
    })?;
    Ok(capture)
}

fn check_mix(ctl: &Controller, expected: &[Stereo]) -> Result<()> {
    let mix = rizz_media::decode_file(&ctl.export_wav()?)?.buffer;
    assert_eq!(
        (mix.sample_rate(), mix.num_channels(), mix.frames()),
        (48_000, 2, 28_975)
    );
    for ch in 0..2 {
        let (lead, take) = mix.channel(ch).split_at(24_175);
        assert!(lead.iter().all(|&x| x == 0.), "early audio on channel {ch}");
        assert_eq!(take.len(), expected.len());
        for (i, (&actual, frame)) in take.iter().zip(expected).enumerate() {
            let want = frame[ch] * std::f32::consts::FRAC_1_SQRT_2; // centre pan
            assert!(
                (actual - want).abs() < 1e-6,
                "channel {ch}, frame {i}: {actual} != {want}"
            );
        }
    }
    Ok(())
}

fn session() -> Result<(Sandbox, Controller, FakeBackend)> {
    let dir = std::env::temp_dir().join(format!("rune-markers-{}", ProjectId::new()));
    fs::create_dir(&dir)?;
    let sandbox = Sandbox(dir);
    let source = Controller::create(&sandbox.0.join("song.rizz"))?;
    let mut ctl = Controller::open(source, true)?;
    let backend = FakeBackend::new();
    backend.add_device(FakeDevice::new("test", "Test"));
    backend.set_default(Some("test"));
    ctl.replace_output(Some(Default::default()), Box::new(backend.clone()))?;
    ctl.set_loop(Some((967, 1159)), true)?;
    assert_eq!(ctl.project().loop_range(), Some((Ticks(967), Ticks(1159))));
    backend.render(256).unwrap();
    Ok((sandbox, ctl, backend))
}

#[test]
fn acceptance_d_four_bar_stereo_punch_keeps_choice_and_other_tracks_after_reopen() -> Result<()> {
    // 4/4 at 120 BPM: 3,840 ticks and 96,000 frames per bar. Bars 3–7
    // occupy [192000, 576000); the transport loop stays disabled.
    let (sandbox, mut ctl, backend) = session()?;
    ctl.set_loop(Some((7_680, 23_040)), false)?;
    let lead = ctl.project().tracks()[0].id();
    let target = ctl.add_track("Punch")?;
    backend.render(256).unwrap();
    let tail = ctl.add_track("Outro")?;
    backend.render(256).unwrap();
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: 48_000,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    // Two unrelated tracks each span one tick on either side of an edge.
    // The last one extends the export past punch-out, making leakage observable.
    let mut backing = vec![[0.; 2]; 576_025];
    for (track, name, tick, frame, pair) in [
        (lead, "lead.wav", 7_679, 191_975, [0.0625, -0.125]),
        (tail, "tail.wav", 23_039, 575_975, [-0.125, 0.0625]),
    ] {
        let file = write_pass(sandbox.0.join(name), tick, spec, &[pair; 50])?;
        ctl.import_audio(&file.path, track, tick)?;
        backing[frame..frame + 50].fill(pair);
        backend.render(256).unwrap();
    }
    let before = ctl.project().clone();
    let depth = ctl.undo_stack().undo_len();
    let check_song = |ctl: &Controller, take: &[Stereo]| -> Result<()> {
        let doc = ctl.project();
        assert_eq!(doc.tracks().len(), 3);
        assert_eq!(doc.tracks()[1].id(), target);
        for i in [0, 2] {
            assert_eq!(doc.tracks()[i], before.tracks()[i]);
            let media = before.tracks()[i].clips()[0].media();
            assert_eq!(doc.media()[&media], before.media()[&media]);
        }
        assert_eq!(doc.loop_range(), Some((Ticks(7_680), Ticks(23_040))));
        assert!(!doc.loop_enabled());
        let mix = rizz_media::decode_file(&ctl.export_wav()?)?.buffer;
        assert_eq!(
            (mix.sample_rate(), mix.num_channels(), mix.frames()),
            (48_000, 2, 576_025)
        );
        for (frame, bed) in backing.iter().enumerate() {
            let punch = frame
                .checked_sub(192_000)
                .and_then(|i| take.get(i))
                .copied()
                .unwrap_or_default();
            for ch in 0..2 {
                let want = (bed[ch] + punch[ch]) * std::f32::consts::FRAC_1_SQRT_2;
                let actual = mix.channel(ch)[frame];
                assert!(
                    (actual - want).abs() < 1e-6,
                    "frame {frame}, channel {ch}: {actual} != {want}"
                );
            }
        }
        Ok(())
    };

    // Distinct stereo impulses at both punch edges and on both sides of
    // each cut. Deliver finished files only; no native input or output.
    let input = [0.125, 0.25, 0.375, 0.5].map(|level| {
        let mut pcm = vec![[0.; 2]; 384_000];
        for frame in [0, 96_000, 192_013, 288_000] {
            pcm[frame] = [level, -level / 2.];
        }
        for frame in [95_999, 287_999, 383_999] {
            pcm[frame] = [-level / 4., level];
        }
        pcm
    });
    let names = ["one.wav", "two.wav", "three.wav", "four.wav"];
    let mut capture = start_punch_on(&mut ctl, target, 48_000, names, &input)?;
    assert_eq!(
        (capture.track(), capture.tick()),
        (Some(target), Some(7_680))
    );
    capture.poll()?;
    assert!(capture.phase() == Phase::Ready);
    assert_eq!(capture.pass(), 4);
    assert!(Arc::ptr_eq(&before, ctl.project()));
    assert_eq!(ctl.undo_stack().undo_len(), depth);

    let latest = capture.commit(&mut ctl)?;
    assert!(capture.phase() == Phase::Idle);
    assert_eq!(ctl.undo_stack().undo_len(), depth + 1);
    let kept = ctl.project().clone();
    let stack = ctl.take_stack(latest)?;
    assert_eq!(stack.takes.len(), 4);
    assert_eq!(stack.takes[3].id(), latest);
    assert_eq!(stack.regions, [(3, 7_680..23_040)]);
    let second = stack.takes[1].id();
    check_song(&ctl, &input[3])?;
    backend.render(256).unwrap();

    // Choose pass two for bars 4–6; pass four must still play on both sides.
    ctl.comp_take(second, Some(11_520..19_200))?;
    let picked = ctl.project().clone();
    assert_eq!(ctl.undo_stack().undo_len(), depth + 2);
    let mut chosen = input[3].clone();
    chosen[96_000..288_000].copy_from_slice(&input[1][96_000..288_000]);
    check_song(&ctl, &chosen)?;
    backend.render(256).unwrap();
    assert!(ctl.undo()?);
    assert!(Arc::ptr_eq(&kept, ctl.project()));
    check_song(&ctl, &input[3])?;
    assert!(ctl.undo()?);
    assert!(Arc::ptr_eq(&before, ctl.project()));
    check_song(&ctl, &[])?;
    backend.render(256).unwrap();
    assert!(ctl.redo()?);
    assert!(Arc::ptr_eq(&kept, ctl.project()));
    assert!(ctl.redo()?);
    assert!(Arc::ptr_eq(&picked, ctl.project()));
    check_song(&ctl, &chosen)?;

    let saved = ctl.save_copy()?;
    drop(ctl);
    drop(backend);
    let reopened = Controller::open(saved, true)?;
    assert!(!reopened.undo_stack().can_undo());
    assert_eq!(reopened.project().tracks(), picked.tracks());
    assert_eq!(reopened.project().media().len(), 6);
    let stack = reopened.take_stack(latest)?;
    assert_eq!(
        stack.regions,
        [(3, 7_680..11_520), (1, 11_520..19_200), (3, 19_200..23_040)]
    );
    assert_eq!(stack.takes.len(), 4);
    let clips = reopened.project().tracks()[1].clips();
    assert_eq!(clips.len(), 5);
    assert_eq!(
        (clips[4].media(), clips[4].source_offset()),
        (stack.takes[1].media(), Samples(96_000))
    );
    for (pass, (clip, expected)) in stack.takes.iter().zip(&input).enumerate() {
        assert_eq!(
            (clip.start(), clip.end(), clip.source_offset()),
            (Ticks(7_680), Ticks(23_040), Samples(0))
        );
        let media = &reopened.project().media()[&clip.media()];
        assert_eq!(media.path_relative(), Some(names[pass]));
        assert_eq!(media.length_frames(), 384_000);
        let pcm = reopened
            .native_audio(clip.media())
            .context("missing pass")?;
        assert_eq!(
            (pcm.sample_rate(), pcm.num_channels(), pcm.frames()),
            (48_000, 2, 384_000)
        );
        for (frame, pair) in expected.iter().enumerate() {
            assert_eq!(
                [pcm.channel(0)[frame], pcm.channel(1)[frame]],
                *pair,
                "pass {pass}, frame {frame}"
            );
        }
    }
    check_song(&reopened, &chosen)
}

#[test]
fn stereo_punch_markers_survive_take_choice_undo_redo_and_cold_reopen() -> Result<()> {
    let (sandbox, mut ctl, backend) = session()?;
    let input = markers();
    let mut capture = start_punch(&mut ctl, &input)?;
    let paths = FILES.map(|name| sandbox.0.join(name));
    let originals = [fs::read(&paths[0])?, fs::read(&paths[1])?];
    let hashes = originals
        .each_ref()
        .map(|bytes| rizz_media::to_hex(&blake3::hash(bytes)));
    assert_ne!(hashes[0], hashes[1]);
    capture.poll()?;
    assert!(capture.phase() == Phase::Ready);
    assert_eq!(capture.pass(), 2);
    let latest = capture.commit(&mut ctl)?;
    assert!(capture.phase() == Phase::Idle);
    let stack = ctl.take_stack(latest)?;
    assert_eq!(stack.takes.len(), 2);
    let ids = [stack.takes[0], stack.takes[1]].map(|c| (c.id(), c.media()));
    assert_eq!(ids[1].0, latest);
    assert_ne!(ids[0].0, latest);
    assert_ne!(ids[0].1, ids[1].1);

    let mut chosen = input[1].clone();
    chosen[1200..3600].copy_from_slice(&input[0][1200..3600]);
    let check = |ctl: &Controller, picked: bool| -> Result<()> {
        let stack = ctl.take_stack(latest)?;
        assert_eq!(stack.takes.len(), 2);
        assert_eq!(ctl.project().media().len(), 2);
        for (i, clip) in stack.takes.iter().enumerate() {
            assert_eq!((clip.id(), clip.media()), ids[i]);
            assert_eq!((clip.start(), clip.end()), (Ticks(967), Ticks(1159)));
            assert_eq!(clip.source_offset(), Samples(0));
            let media = &ctl.project().media()[&clip.media()];
            assert_eq!(media.path_relative(), Some(FILES[i]));
            assert_eq!(media.content_hash(), &hashes[i]);
            assert!(
                fs::read(&paths[i])? == originals[i],
                "take {i} was rewritten"
            );
            assert_eq!(
                (media.channels(), media.native_rate(), media.length_frames()),
                (2, 48_000, 4800)
            );
            let pcm = ctl.native_audio(clip.media()).context("lost recording")?;
            assert_eq!((pcm.num_channels(), pcm.frames()), (2, 4800));
            for (frame, pair) in input[i].iter().enumerate() {
                assert_eq!(
                    [pcm.channel(0)[frame], pcm.channel(1)[frame]],
                    *pair,
                    "take {i}, frame {frame}"
                );
            }
        }
        let clips = ctl.project().tracks()[0].clips();
        if picked {
            assert_eq!(
                stack.regions,
                [(1, 967..1015), (0, 1015..1111), (1, 1111..1159)]
            );
            assert_eq!(clips.len(), 3);
            assert_eq!(clips[2].media(), ids[0].1);
            assert_eq!(clips[2].source_offset(), Samples(1200));
            check_mix(ctl, &chosen)
        } else {
            assert_eq!(stack.regions, [(1, 967..1159)]);
            assert_eq!(clips.len(), 2);
            check_mix(ctl, &input[1])
        }
    };

    check(&ctl, false)?;
    ctl.comp_take(ids[0].0, Some(1015..1111))?;
    check(&ctl, true)?;
    assert!(ctl.undo()?);
    check(&ctl, false)?;
    assert!(ctl.redo()?);
    check(&ctl, true)?;
    let saved = ctl.save_copy()?;
    drop(ctl);
    drop(backend);
    let mut reopened = Controller::open(saved, true)?;
    assert!(!reopened.undo_stack().can_undo());
    check(&reopened, true)?;
    reopened.comp_take(latest, None)?;
    check(&reopened, false)
}

#[test]
fn passes_whole_choice_is_audible_once_and_undone_ids_cannot_edit() -> Result<()> {
    let (_sandbox, mut ctl, backend) = session()?;
    let input = markers();
    let mut capture = start_punch(&mut ctl, &input)?;
    capture.poll()?;
    let before = ctl.project().clone();
    let depth = ctl.undo_stack().undo_len();
    let latest = capture.commit(&mut ctl)?;
    let first = ctl.take_stack(latest)?.takes[0].id();
    let stacked = ctl.project().clone();
    assert_eq!(ctl.undo_stack().undo_len(), depth + 1);
    backend.render(256).unwrap();

    // A whole-pass pick is an explicit half-open range. None means revert.
    ctl.comp_take(first, Some(967..1159))?;
    let picked = ctl.project().clone();
    let cut = picked.tracks()[0].clips()[2].id();
    assert_eq!(ctl.take_stack(cut)?.regions, [(0, 967..1159)]);
    check_mix(&ctl, &input[0])?;
    ctl.comp_take(first, Some(967..1159))?;
    assert!(ctl.comp_take(cut, Some(967..1159)).is_err());
    assert!(Arc::ptr_eq(&picked, ctl.project()));
    assert_eq!(ctl.undo_stack().undo_len(), depth + 2);
    backend.render(256).unwrap();

    assert!(ctl.undo()?);
    assert!(ctl.comp_take(cut, None).is_err());
    assert!(Arc::ptr_eq(&stacked, ctl.project()));
    check_mix(&ctl, &input[1])?;
    assert!(ctl.undo()?);
    for stale in [first, latest] {
        assert!(ctl.comp_take(stale, Some(967..1159)).is_err());
    }
    assert!(Arc::ptr_eq(&before, ctl.project()));
    assert_eq!(ctl.undo_stack().redo_len(), 2);
    backend.render(256).unwrap();
    assert!(ctl.redo()?);
    assert!(ctl.redo()?);
    assert!(Arc::ptr_eq(&picked, ctl.project()));
    Ok(())
}

#[test]
fn passes_middle_pick_uses_native_frames_after_cold_reopen() -> Result<()> {
    let (_sandbox, mut ctl, backend) = session()?;
    assert_eq!(ctl.render_rate(), 48_000);
    let track = ctl.project().tracks()[0].id();
    // 192 ticks at 120 BPM = 4410 input frames. The cut starts 64 ticks
    // into pass two: native frame 1470, even though the mixer advances 1600.
    let mut input: [Vec<Stereo>; 3] = std::array::from_fn(|_| vec![[0.; 2]; 4410]);
    input[0][1470][0] = 0.25;
    input[1][1470][1] = -0.5;
    input[1][2939][0] = 0.375;
    input[2][1470][0] = 0.75;
    let mut capture = start_punch_on(
        &mut ctl,
        track,
        44_100,
        ["one.wav", "two.wav", "three.wav"],
        &input,
    )?;
    capture.poll()?;
    assert_eq!(capture.pass(), 3);
    let latest = capture.commit(&mut ctl)?;
    let stack = ctl.take_stack(latest)?;
    assert_eq!(stack.regions, [(2, 967..1159)]);
    let middle = stack.takes[1];
    let (id, media) = (middle.id(), middle.media());
    ctl.comp_take(id, Some(1031..1095))?;
    let check = |ctl: &Controller| -> Result<()> {
        let stack = ctl.take_stack(latest)?;
        assert_eq!(stack.takes.len(), 3);
        assert_eq!(stack.takes[1].id(), id);
        assert_eq!(
            stack.regions,
            [(2, 967..1031), (1, 1031..1095), (2, 1095..1159)]
        );
        let clips = ctl.project().track(track).unwrap().clips();
        assert_eq!(clips.len(), 4);
        let cut = &clips[3];
        assert_eq!((cut.start(), cut.end()), (Ticks(1031), Ticks(1095)));
        assert_eq!((cut.media(), cut.source_offset()), (media, Samples(1470)));
        let pcm = ctl
            .native_audio(cut.media())
            .context("missing middle pass")?;
        assert_eq!((pcm.sample_rate(), pcm.frames()), (44_100, 4410));
        assert_eq!((pcm.channel(1)[1470], pcm.channel(0)[2939]), (-0.5, 0.375));
        Ok(())
    };
    check(&ctl)?;
    let saved = ctl.save_copy()?;
    drop(ctl);
    drop(backend);
    let mut reopened = Controller::open(saved, true)?;
    check(&reopened)?;
    reopened.comp_take(latest, None)?;
    assert_eq!(reopened.take_stack(id)?.regions, [(2, 967..1159)]);
    assert!(reopened.undo()?);
    check(&reopened)
}

#[test]
fn passes_cancel_before_delivery_or_at_review_keeps_both_wavs() -> Result<()> {
    for delivered in [false, true] {
        let (sandbox, mut ctl, _backend) = session()?;
        let before = ctl.project().clone();
        let depth = ctl.undo_stack().undo_len();
        let budget = ctl.import_remaining;
        let mut capture = start_punch(&mut ctl, &markers())?;
        let paths = FILES.map(|name| sandbox.0.join(name));
        let originals = [fs::read(&paths[0])?, fs::read(&paths[1])?];
        if delivered {
            capture.poll()?;
            assert!(capture.phase() == Phase::Ready);
            assert_eq!(capture.pass(), 2);
        }
        capture.cancel();
        if !delivered {
            assert!(capture.phase() == Phase::Finalizing);
            assert!(capture.commit(&mut ctl).is_err());
            assert!(capture.arm(&mut ctl, before.tracks()[0].id()).is_err());
            capture.cancel();
            assert!(capture.running());
        }
        capture.poll()?;
        assert!(capture.phase() == Phase::Idle);
        assert!(capture.track().is_none() && capture.path().is_none());
        assert!(capture.commit(&mut ctl).is_err());
        capture.arm(&mut ctl, before.tracks()[0].id())?;
        capture.poll()?;
        assert!(capture.phase() == Phase::Armed);
        assert!(capture.commit(&mut ctl).is_err());
        capture.cancel();
        assert!(Arc::ptr_eq(&before, ctl.project()));
        assert_eq!(ctl.undo_stack().undo_len(), depth);
        assert_eq!(ctl.import_remaining, budget);
        for (path, original) in paths.iter().zip(originals) {
            assert!(fs::read(path)? == original, "cancel changed {path:?}");
        }
    }
    Ok(())
}

fn rejected_commit(capture: &mut Capture, ctl: &mut Controller) -> anyhow::Error {
    let before = ctl.project().clone();
    let revision = ctl.document_revision();
    let budget = ctl.import_remaining;
    let depth = ctl.undo_stack().undo_len();
    let redo = ctl.undo_stack().redo_len();
    let error = capture.commit(ctl).unwrap_err();
    assert!(Arc::ptr_eq(&before, ctl.project()));
    assert_eq!(ctl.document_revision(), revision);
    assert_eq!(ctl.import_remaining, budget);
    assert_eq!(ctl.undo_stack().undo_len(), depth);
    assert_eq!(ctl.undo_stack().redo_len(), redo);
    error
}

fn refused_keep(capture: &mut Capture, ctl: &mut Controller, reason: &str) {
    let target = capture.track();
    let error = rejected_commit(capture, ctl);
    assert!(error.to_string().contains(reason), "{error:#}");
    assert!(capture.phase() == Phase::Ready);
    assert_eq!(
        (capture.track(), capture.tick(), capture.pass()),
        (target, Some(967), 2)
    );
}

#[test]
fn passes_stale_project_track_and_tempo_preserve_retry_at_original_punch() -> Result<()> {
    let (sandbox, mut ctl, backend) = session()?;
    let track = ctl.add_track("Punch")?;
    backend.render(256).unwrap();
    let mut capture = start_punch_on(&mut ctl, track, 48_000, FILES, &markers())?;
    capture.poll()?;
    let other = Controller::create(&sandbox.0.join("other.rizz"))?;
    let mut other = Controller::open(other, true)?;
    refused_keep(&mut capture, &mut other, "Project changed");
    assert!(ctl.undo()?);
    refused_keep(&mut capture, &mut ctl, "Armed track missing");
    assert!(ctl.redo()?);
    backend.render(256).unwrap();
    ctl.set_tempo(100.)?;
    refused_keep(&mut capture, &mut ctl, "Restore recording tempo");
    assert!(ctl.undo()?);
    backend.render(256).unwrap();

    // The captured track ID and punch survive later lane and loop changes.
    ctl.reorder_track(track, 0)?;
    ctl.set_loop(Some((1920, 3840)), true)?;
    backend.render(256).unwrap();
    let before = ctl.project().clone();
    let latest = capture.commit(&mut ctl)?;
    assert!(ctl.project().track(track).unwrap().clip(latest).is_some());
    assert_eq!(ctl.take_stack(latest)?.regions, [(1, 967..1159)]);
    assert!(ctl.undo()?);
    assert!(Arc::ptr_eq(&before, ctl.project()));
    Ok(())
}

#[test]
fn passes_same_size_replacement_of_last_wav_cannot_publish_first_alone() -> Result<()> {
    let (sandbox, mut ctl, _backend) = session()?;
    let input = markers();
    let mut capture = start_punch(&mut ctl, &input)?;
    capture.poll()?;
    let [first, second] = FILES.map(|name| sandbox.0.join(name));
    let original = fs::read(&second)?;
    let replacement = fs::read(&first)?;
    assert_eq!(original.len(), replacement.len());
    fs::write(&second, &replacement)?;
    refused_keep(&mut capture, &mut ctl, "Take changed since recording");
    assert!(fs::read(&second)? == replacement);
    fs::write(&second, original)?;
    let latest = capture.commit(&mut ctl)?;
    assert_eq!(ctl.take_stack(latest)?.takes.len(), 2);
    check_mix(&ctl, &input[1])
}

#[test]
fn passes_interrupted_truncated_pcm_fails_import_after_fingerprinting() -> Result<()> {
    let (sandbox, mut ctl, _backend) = session()?;
    let mut capture = start_punch(&mut ctl, &markers())?;
    let [first, second] = FILES.map(|name| sandbox.0.join(name));
    let intact = fs::read(&first)?;
    // Lose the final 1200 stereo frames before poll. The fingerprint will
    // match at commit and the intact header still promises the full punch.
    let mut short = fs::read(&second)?;
    short.truncate(short.len() - 1200 * size_of::<Stereo>());
    fs::write(&second, &short)?;
    assert_eq!(hound::WavReader::open(&second)?.duration(), 4800);
    capture.poll()?;
    assert!(capture.phase() == Phase::Ready);
    let error = rejected_commit(&mut capture, &mut ctl);
    assert!(
        matches!(
            error.downcast_ref::<rizz_media::MediaError>(),
            Some(rizz_media::MediaError::Corrupt(_))
        ),
        "{error:#}"
    );
    assert!(capture.phase() == Phase::Ready);
    assert_eq!(capture.pass(), 2);
    assert_eq!(capture.recovery_file(), None);
    capture.cancel();
    assert!(capture.phase() == Phase::Idle);
    assert!(fs::read(first)? == intact);
    assert!(fs::read(second)? == short);
    Ok(())
}

fn check_failed_delivery(
    capture: &mut Capture,
    ctl: &mut Controller,
    reason: &str,
    saved: &[PathBuf],
) -> Result<()> {
    let track = capture.track().unwrap();
    let originals = saved
        .iter()
        .map(fs::read)
        .collect::<std::io::Result<Vec<_>>>()?;
    assert_eq!(capture.poll().unwrap_err().to_string(), reason);
    assert_eq!(capture.path(), saved.last().map(PathBuf::as_path));
    capture.poll()?;
    assert!(!capture.running());
    assert_eq!(
        rejected_commit(capture, ctl).to_string(),
        "No finished take"
    );
    if saved.is_empty() {
        assert!(capture.phase() == Phase::Idle);
    } else {
        assert!(capture.phase() == Phase::Unimportable);
        assert_eq!(capture.import_error(), Some(reason));
        assert_eq!((capture.track(), capture.tick()), (Some(track), Some(967)));
        assert!(capture.arm(ctl, track).is_err());
        assert_eq!(capture.recovery_file(), Some((saved.len(), saved.len())));
        for (i, path) in saved.iter().enumerate() {
            capture.next_recovery_file();
            assert_eq!(capture.recovery_file(), Some((i + 1, saved.len())));
            assert_eq!(capture.path(), Some(path.as_path()));
        }
        capture.cancel();
    }
    assert_eq!(capture.import_error(), None);
    assert_eq!(capture.path(), None);
    assert_eq!(capture.recovery_file(), None);
    capture.arm(ctl, track)?;
    capture.poll()?;
    assert!(capture.phase() == Phase::Armed);
    capture.cancel();
    for (path, bytes) in saved.iter().zip(originals) {
        assert!(fs::read(path)? == bytes, "changed recovery WAV: {path:?}");
    }
    Ok(())
}

#[test]
fn passes_interrupted_recovery_starts_at_partial_then_cycles_in_recording_order() -> Result<()> {
    let (sandbox, mut ctl, _backend) = session()?;
    let track = ctl.project().tracks()[0].id();
    let input = markers();
    let folder = canonical_path(&sandbox.0)?;
    let saved = [FILES[0], FILES[1], "partial.wav"].map(|name| folder.join(name));
    // Model input loss at frame 9603: two full punches and a verified tail.
    let reason = format!(
        "Recording stopped on input loss. Partial WAV in Session Takes · not imported. {}",
        saved[2].display()
    );
    let mut capture = start_delivery(&mut ctl, track, 3, 48_000, |_, tick, spec| {
        let paths = vec![
            write_pass(saved[0].clone(), tick, spec, &input[0])?.path,
            write_pass(saved[1].clone(), tick, spec, &input[1])?.path,
            write_pass(saved[2].clone(), tick, spec, &input[0][..3])?.path,
        ];
        Ok(Err(Failure {
            reason: reason.clone(),
            paths,
        }))
    })?;
    check_failed_delivery(&mut capture, &mut ctl, &reason, &saved)
}

#[test]
fn passes_interrupted_incomplete_delivery_keeps_only_completed_wavs() -> Result<()> {
    let (sandbox, mut ctl, _backend) = session()?;
    let track = ctl.project().tracks()[0].id();
    let input = markers();
    // Exercise the controller's count guard even if the adapter reports success.
    let mut capture = start_delivery(&mut ctl, track, 3, 48_000, |folder, tick, spec| {
        Ok(Ok(vec![
            write_pass(folder.join(FILES[0]), tick, spec, &input[0])?,
            write_pass(folder.join(FILES[1]), tick, spec, &input[1])?,
        ]))
    })?;
    capture.stop();
    assert!(capture.phase() == Phase::Finalizing);
    let folder = canonical_path(&sandbox.0)?;
    let saved = FILES.map(|name| folder.join(name));
    check_failed_delivery(&mut capture, &mut ctl, "Incomplete pass set", &saved)
}

#[test]
fn passes_interrupted_writer_error_exposes_only_finalized_passes() -> Result<()> {
    let input = markers();
    for (failed_pass, pcm) in input.iter().enumerate() {
        let (sandbox, mut ctl, _backend) = session()?;
        let track = ctl.project().tracks()[0].id();
        let mut reason = String::new();
        let mut capture = start_delivery(&mut ctl, track, 2, 48_000, |folder, tick, spec| {
            let mut paths = Vec::new();
            if failed_pass == 1 {
                paths.push(write_pass(folder.join(FILES[0]), tick, spec, &input[0])?.path);
            }
            // Exercise Hound's sample writes against a fixed capacity. Model
            // the native worker's failure delivery using only closed paths.
            let mut storage = [0_u8; 4096];
            let sink = std::io::Cursor::new(&mut storage[..]);
            let mut wav = hound::WavWriter::new(sink, spec)?;
            let error = pcm
                .iter()
                .flatten()
                .try_for_each(|&sample| wav.write_sample(sample))
                .unwrap_err();
            assert!(wav.duration() > 0 && wav.duration() < 4800);
            assert!(
                matches!(&error, hound::Error::IoError(e) if e.kind() == std::io::ErrorKind::WriteZero)
            );
            reason = format!("Write failed: {error}");
            Ok(Err(Failure {
                reason: reason.clone(),
                paths,
            }))
        })?;
        let folder = canonical_path(&sandbox.0)?;
        let paths = FILES.map(|name| folder.join(name));
        check_failed_delivery(&mut capture, &mut ctl, &reason, &paths[..failed_pass])?;
    }
    Ok(())
}
