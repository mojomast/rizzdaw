//! Compare Studio's actual dry WAV with the audition voice. The live path
//! receives events at slice boundaries; the print worker schedules its own
//! edges inside fixed 256-frame blocks.
use super::*;
use crate::controller::{
    manifold::{Attack, Patch, score::Note, voice::Audition},
    monitor::Input,
};

// The cue and print share the adapter, so comparing them to each other alone
// cannot detect a release that runs one sample long in both paths.
#[test]
fn strings_cue_idle_and_dry_wav_respect_the_80_ms_deadline() -> Result<()> {
    let root = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = DocumentController::create(&root.path().join("Release.rizz"))?;
    let mut ctl = DocumentController::open(path, true)?;
    let snapshot = ctl.project().clone();
    let track = ctl.add_manifold_track(&snapshot)?;
    let Source::Native(initial) = inspect(ctl.project(), track, true)? else {
        anyhow::bail!("Missing Strings")
    };
    let owner = initial.instance();
    let rate = ctl.render_rate();
    assert_eq!(rate, 48_000);
    let map = ConstantTempoMap::new(ctl.project().tempo(), rate)?;
    let frame = |tick| map.ticks_to_samples(Ticks(tick)).get() as usize;
    let stop = 197;
    let end = stop + 960;
    let deadline = frame(stop) + 3840;
    assert_ne!(deadline % BLOCK, 0);
    let snapshot = ctl.project().clone();
    ctl.replace_manifold_notes(
        &snapshot,
        track,
        owner,
        vec![Note {
            occurrence: 1,
            channel: 0,
            key: 60,
            velocity: 96,
            start: 0,
            duration: stop,
        }],
    )?;
    let Source::Native(part) = inspect(ctl.project(), track, true)? else {
        anyhow::bail!("Missing part after note edit")
    };
    let mut cue = Audition::prepare(&part, rate)?;
    let on = Input::NoteOn {
        sample: 0,
        pitch: 60,
        channel: 0,
        note_id: 1,
        velocity: 96. / 127.,
    };
    let off = Input::NoteOff {
        sample: 0,
        pitch: 60,
        channel: 0,
        note_id: 1,
    };
    let (mut l, mut r) = ([0.; BLOCK], [0.; BLOCK]);
    for (frames, event) in [(frame(stop), on), (3839, off)] {
        for pos in (0..frames).step_by(BLOCK) {
            let n = (frames - pos).min(BLOCK);
            let events = if pos == 0 {
                std::slice::from_ref(&event)
            } else {
                &[]
            };
            cue.process(events, &mut l[..n], &mut r[..n]).unwrap();
            assert!(!cue.is_idle());
        }
    }
    cue.process(&[], &mut l[..1], &mut r[..1]).unwrap();
    let idle = cue.is_idle();
    cue.process(&[], &mut l, &mut r).unwrap();
    let cue_silent = l.iter().chain(&r).all(|&s| s == 0.);

    let rendered = ctl
        .prepare_manifold_print(track, owner, end)?
        .render_native()?;
    ctl.commit_manifold_print(rendered)?;
    let doc = ctl.project();
    let id = doc.track(track).unwrap().clips()[0].media();
    let mut wav = hound::WavReader::open(doc.media()[&id].path_absolute())?;
    assert_eq!(wav.spec().channels, 2);
    assert_eq!(wav.duration() as usize, frame(end));
    let pcm = wav
        .samples::<f32>()
        .collect::<std::result::Result<Vec<_>, _>>()?;
    assert!(pcm.iter().all(|x| x.is_finite()));
    assert!(
        pcm[2 * frame(stop)..2 * deadline]
            .iter()
            .any(|x| x.abs() > 1e-6)
    );
    let wav_silent = pcm[2 * deadline..].iter().all(|&s| s == 0.);
    assert_eq!(
        (idle, cue_silent, wav_silent),
        (true, true, true),
        "idle, cue silence and printed silence at sample {deadline}"
    );
    Ok(())
}

// Bend, pedal and panic are live inputs, not events in the stored note score.
// Compare their translations to an independently scheduled adapter at the
// worker's block size, without pretending those gestures are in the WAV.
#[test]
fn bow_live_expression_matches_sample_offset_adapter_events() -> Result<()> {
    use rizz_manifold_instrument::{
        InstrumentEvent as Event, PrepareConfig, PreparedInstrument, TimedEvent,
    };
    let events = [
        (
            37,
            Input::NoteOn {
                sample: 0,
                pitch: 60,
                channel: 0,
                note_id: 9,
                velocity: 96. / 127.,
            },
            Event::BowNoteOn {
                occurrence_id: 1,
                pitch_midi: 60.,
                velocity: 96. / 127.,
            },
        ),
        (
            523,
            Input::Bend {
                sample: 0,
                value: 0.5,
            },
            Event::PitchBend { semitones: 1. },
        ),
        (
            701,
            Input::Sustain {
                sample: 0,
                on: true,
            },
            Event::SustainPedal { down: true },
        ),
        (
            997,
            Input::NoteOff {
                sample: 0,
                pitch: 60,
                channel: 0,
                note_id: 9,
            },
            Event::NoteOff { occurrence_id: 1 },
        ),
        (
            1543,
            Input::Bend {
                sample: 0,
                value: 0.,
            },
            Event::PitchBend { semitones: 0. },
        ),
        (
            2500,
            Input::Sustain {
                sample: 0,
                on: false,
            },
            Event::SustainPedal { down: false },
        ),
        (3001, Input::Panic { sample: 0 }, Event::Reset),
    ];
    for preset in &rizz_manifold_instrument::FACTORY_PRESETS[3..] {
        let mut part = Instrument::new(TrackId::new());
        part.attack = Attack::Bow;
        part.patch = serde_json::from_str(preset.state_json)?;
        let mut cue = Audition::prepare(&part, 48_000)?;
        let mut adapter = PreparedInstrument::prepare(PrepareConfig::new(48_000., BLOCK))?;
        adapter.apply_state(preset.state_json)?;
        let (mut left, mut right) = (vec![0.; 4096], vec![0.; 4096]);
        for (i, &(start, input, _)) in events.iter().enumerate() {
            let end = events.get(i + 1).map_or(left.len(), |e| e.0);
            cue.process(&[input], &mut left[start..end], &mut right[start..end])
                .unwrap();
        }
        assert!(left[1000..2500].iter().any(|v| v.abs() > 0.001));
        assert!(left[3001..].iter().chain(&right[3001..]).all(|v| *v == 0.));
        for start in (0..left.len()).step_by(BLOCK) {
            let timed: Vec<_> = events
                .iter()
                .filter(|e| (start..start + BLOCK).contains(&e.0))
                .map(|&(frame, _, event)| TimedEvent::new((frame - start) as u32, event))
                .collect();
            let (mut l, mut r) = ([0.; BLOCK], [0.; BLOCK]);
            adapter.process_planar(&timed, [&mut l, &mut r])?;
            assert_eq!(left[start..start + BLOCK], l);
            assert_eq!(right[start..start + BLOCK], r);
        }
    }
    Ok(())
}

#[test]
fn bow_irregular_cue_matches_print_through_release_with_chord_headroom() -> Result<()> {
    let root = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = DocumentController::create(&root.path().join("Bows.rizz"))?;
    let mut ctl = DocumentController::open(path, true)?;
    let snapshot = ctl.project().clone();
    let track = ctl.add_manifold_track(&snapshot)?;
    let Source::Native(initial) = inspect(ctl.project(), track, true)? else {
        anyhow::bail!("Missing Strings")
    };
    let owner = initial.instance();
    let map = ConstantTempoMap::new(ctl.project().tempo(), ctl.render_rate())?;
    // Neither gate aligns with the block grid. Leave plenty of time to hear
    // the release and check that no sustained voice leaks into the tail.
    let start = 13;
    let stop = 3851;
    let end = stop + 960;
    let frames = |tick| map.ticks_to_samples(Ticks(tick)).get() as usize;
    let chords: &[&[u8]] = &[&[60], &[60, 64, 67, 71], &[60, 62, 64, 65, 67, 69, 71, 72]];
    for name in ["Glass Bow", "Velvet Bow"] {
        let preset = rizz_manifold_instrument::FACTORY_PRESETS
            .iter()
            .find(|p| p.name == name)
            .context("Missing Bow preset")?;
        let patch: Patch = serde_json::from_str(preset.state_json)?;
        let snapshot = ctl.project().clone();
        ctl.apply_string_patch(&snapshot, track, owner, patch.values, Attack::Bow)?;
        for &keys in chords {
            let notes = keys
                .iter()
                .enumerate()
                .map(|(i, &key)| Note {
                    occurrence: i as i32,
                    channel: 0,
                    key,
                    velocity: 96,
                    start,
                    duration: stop - start,
                })
                .collect();
            let snapshot = ctl.project().clone();
            ctl.replace_manifold_notes(&snapshot, track, owner, notes)?;
            let Source::Native(part) = inspect(ctl.project(), track, true)? else {
                anyhow::bail!("Missing Bow part")
            };
            let mut cue = Audition::prepare(&part, ctl.render_rate())?;
            ctl.check_manifold_print(track, owner, end)?;
            let rendered = ctl
                .prepare_manifold_print(track, owner, end)?
                .render_native()?;
            ctl.commit_manifold_print(rendered)?;
            let doc = ctl.project();
            let id = doc.track(track).unwrap().clips()[0].media();
            let mut wav = hound::WavReader::open(doc.media()[&id].path_absolute())?;
            assert_eq!(wav.duration() as usize, frames(end));
            let mut pcm = wav.samples::<f32>();
            let on: Vec<_> = keys
                .iter()
                .map(|&pitch| Input::NoteOn {
                    sample: 0,
                    channel: 0,
                    pitch,
                    note_id: pitch.into(),
                    velocity: 96. / 127.,
                })
                .collect();
            let off: Vec<_> = keys
                .iter()
                .map(|&pitch| Input::NoteOff {
                    sample: 0,
                    channel: 0,
                    pitch,
                    note_id: pitch.into(),
                })
                .collect();
            let mut pos = 0;
            let mut peak = 0f32;
            let mut release = 0f32;
            let mut sizes = [1, 7, 31, 128, 333, 512, 17, 250, 89, 641]
                .into_iter()
                .cycle();
            for (until, mut inputs) in [(start, &[][..]), (stop, &on[..]), (end, &off[..])] {
                while pos < frames(until) {
                    let n = sizes.next().unwrap().min(frames(until) - pos);
                    let (mut l, mut r) = ([0.; 641], [0.; 641]);
                    cue.process(inputs, &mut l[..n], &mut r[..n]).unwrap();
                    inputs = &[];
                    for i in 0..n {
                        for sample in [l[i], r[i]] {
                            let printed = pcm.next().context("Truncated dry print")??;
                            assert_eq!(
                                printed.to_bits(),
                                (sample * 0.25).to_bits(),
                                "{name} {keys:?} frame {}",
                                pos + i
                            );
                            assert!(printed.is_finite());
                            peak = peak.max(printed.abs());
                            if until == end {
                                release = release.max(printed.abs());
                            }
                        }
                    }
                    pos += n;
                }
            }
            assert!(pcm.next().is_none() && cue.is_idle());
            assert!(release > 0.);
            assert!((0.01..1.).contains(&peak), "{name} {keys:?}: {peak}");
            drop(wav);
            assert!(ctl.undo()?);
        }
    }
    Ok(())
}

#[test]
fn studio_width_changes_only_the_right_tap_and_level_scales_both_channels() -> Result<()> {
    fn strike(width: f32, level: f32) -> Result<[Vec<f32>; 2]> {
        let mut part = Instrument::new(TrackId::new());
        part.patch.values.stereo_width = width;
        part.patch.values.level = level;
        let mut voice = Audition::prepare(&part, 48_000)?;
        let note = Input::NoteOn {
            sample: 0,
            channel: 0,
            pitch: 57,
            note_id: 41,
            velocity: 0.8,
        };
        let [mut left, mut right] = [vec![0.; 8192], vec![0.; 8192]];
        for (i, (l, r)) in left.chunks_mut(512).zip(right.chunks_mut(512)).enumerate() {
            voice
                .process(
                    if i == 0 {
                        std::slice::from_ref(&note)
                    } else {
                        &[]
                    },
                    l,
                    r,
                )
                .unwrap();
        }
        Ok([left, right])
    }
    let narrow = strike(0., 1.)?;
    let wide = strike(1., 1.)?;
    let half = strike(1., 0.5)?;
    assert_eq!(narrow[0], wide[0]);
    assert_ne!(narrow[1], wide[1]);
    for channel in 0..2 {
        assert!(wide[channel].iter().any(|x| x.abs() > 0.001));
        for (&full, &scaled) in wide[channel].iter().zip(&half[channel]) {
            assert_eq!(full * 0.5, scaled);
        }
    }
    Ok(())
}
