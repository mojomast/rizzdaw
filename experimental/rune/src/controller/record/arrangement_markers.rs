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

struct MarkerInput(Option<Vec<Pass>>);

impl Input for MarkerInput {
    fn stop(&mut self) {}

    fn poll(&mut self) -> Option<Delivery> {
        // Both fixed-length passes have completed without a manual stop.
        self.0.take().map(Ok)
    }

    fn progress(&self, _: f64) -> Option<Progress> {
        None
    }
}

fn start_punch(ctl: &mut Controller, input: &[Vec<Stereo>; 2]) -> Result<Capture> {
    let mut capture = Capture::default();
    let track = ctl.project().tracks()[0].id();
    capture.arm(ctl, track)?;
    let plan = Settings {
        stereo: true,
        length: Length::PunchLoop,
        passes: 2,
        ..Default::default()
    }
    .plan(ctl)?;
    capture.start_plan(ctl, plan, |folder, bpm, tick| {
        assert_eq!((bpm, tick), (120., 967));
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 48_000,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let mut passes = Vec::new();
        for (name, pcm) in FILES.into_iter().zip(input) {
            let path = folder.join(name);
            let mut wav = hound::WavWriter::create(&path, spec)?;
            for &sample in pcm.iter().flatten() {
                wav.write_sample(sample)?;
            }
            wav.finalize()?;
            passes.push(Pass {
                path,
                tick,
                spec,
                frames: 4800,
            });
        }
        Ok(Box::new(MarkerInput(Some(passes))))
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

#[test]
fn stereo_punch_markers_survive_take_choice_undo_redo_and_cold_reopen() -> Result<()> {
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
    backend.render(256).unwrap();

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
