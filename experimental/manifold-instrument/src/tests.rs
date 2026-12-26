use super::*;

fn instrument(sample_rate: f32, max_frames: usize, max_voices: usize) -> PreparedInstrument {
    PreparedInstrument::prepare(
        PrepareConfig::new(sample_rate, max_frames).with_max_voices(max_voices),
    )
    .expect("valid test preparation")
}

fn note_on(occurrence_id: u64, pitch_midi: f32, velocity: f32) -> InstrumentEvent {
    InstrumentEvent::NoteOn {
        occurrence_id,
        pitch_midi,
        velocity,
    }
}

fn bow_note_on(occurrence_id: u64, pitch_midi: f32, velocity: f32) -> InstrumentEvent {
    InstrumentEvent::BowNoteOn {
        occurrence_id,
        pitch_midi,
        velocity,
    }
}

fn note_off(occurrence_id: u64) -> InstrumentEvent {
    InstrumentEvent::NoteOff { occurrence_id }
}

fn timed(sample_offset: u32, event: InstrumentEvent) -> TimedEvent {
    TimedEvent::new(sample_offset, event)
}

fn render(
    instrument: &mut PreparedInstrument,
    events: &[TimedEvent],
    frames: usize,
) -> (Vec<f32>, Vec<f32>, ProcessReport) {
    let mut left = vec![-7.0; frames];
    let mut right = vec![-7.0; frames];
    let report = instrument
        .process_planar(events, [&mut left, &mut right])
        .expect("valid render events");
    (left, right, report)
}

fn peak(samples: &[f32]) -> f32 {
    samples
        .iter()
        .fold(0.0f32, |peak, value| peak.max(value.abs()))
}

fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    (samples.iter().map(|value| value * value).sum::<f32>() / samples.len() as f32).sqrt()
}

fn dft_mag(samples: &[f32], freq_hz: f64, sample_rate: f64) -> f64 {
    let mut re = 0.0;
    let mut im = 0.0;
    let len = samples.len();
    for (index, &sample) in samples.iter().enumerate() {
        let window = 0.5 * (1.0 - (std::f64::consts::TAU * index as f64 / len as f64).cos());
        let angle = std::f64::consts::TAU * freq_hz * index as f64 / sample_rate;
        re += sample as f64 * window * angle.cos();
        im -= sample as f64 * window * angle.sin();
    }
    (re * re + im * im).sqrt()
}

fn render_schedule(
    sample_rate: f32,
    total_frames: usize,
    absolute_events: &[(usize, InstrumentEvent)],
    partition_pattern: &[usize],
) -> (Vec<f32>, Vec<f32>) {
    let mut instrument = instrument(sample_rate, total_frames.max(1), DEFAULT_MAX_VOICES);
    let mut left = Vec::with_capacity(total_frames);
    let mut right = Vec::with_capacity(total_frames);
    let mut position = 0usize;
    let mut partition_index = 0usize;
    while position < total_frames {
        let frames = partition_pattern[partition_index % partition_pattern.len()]
            .min(total_frames - position);
        partition_index += 1;
        let events = absolute_events
            .iter()
            .filter(|(offset, _)| *offset >= position && *offset < position + frames)
            .map(|(offset, event)| timed((*offset - position) as u32, *event))
            .collect::<Vec<_>>();
        let (block_l, block_r, _) = render(&mut instrument, &events, frames);
        left.extend_from_slice(&block_l);
        right.extend_from_slice(&block_r);
        position += frames;
    }
    (left, right)
}

#[test]
fn portable_state_matches_core_fixture_and_refuses_unknown_version() {
    let mut instrument = instrument(48_000.0, 512, 4);
    let expected = "{\"schema\":1,\"typeId\":\"manifold/plucked-string\",\"version\":\"0.1.0\",\"values\":{\"decay\":2.5,\"brightness\":0.72,\"pickPosition\":0.22,\"stiffness\":0.12,\"bowPressure\":0.0,\"stereoWidth\":0.35,\"level\":0.85}}";
    assert_eq!(instrument.encode_state(), expected);
    instrument
        .apply_state(expected)
        .expect("core fixture valid");
    let wrong_version = expected.replace("\"0.1.0\"", "\"9.9.9\"");
    assert!(matches!(
        instrument.apply_state(&wrong_version),
        Err(StateError::WrongVersion(version)) if version == "9.9.9"
    ));
    let wrong_type = expected.replace(TYPE_ID, "unknown/device");
    assert!(matches!(
        instrument.apply_state(&wrong_type),
        Err(StateError::WrongType(type_id)) if type_id == "unknown/device"
    ));
    assert!(instrument.apply_state("not json").is_err());
    assert_eq!(instrument.controls(), ControlValues::default());
}

#[test]
fn control_descriptors_and_validation_are_exact() {
    assert_eq!(
        CONTROL_DESCRIPTORS
            .iter()
            .map(|entry| (
                entry.key,
                entry.kernel_id,
                entry.minimum,
                entry.maximum,
                entry.default
            ))
            .collect::<Vec<_>>(),
        vec![
            ("decay", 1, 0.05, 20.0, 2.5),
            ("brightness", 2, 0.0, 1.0, 0.72),
            ("pickPosition", 3, 0.05, 0.95, 0.22),
            ("stiffness", 4, 0.0, 0.95, 0.12),
            ("bowPressure", 5, 0.0, 1.0, 0.0),
            ("stereoWidth", 6, 0.0, 1.0, 0.35),
            ("level", 7, 0.0, 2.0, 0.85),
        ]
    );
    let mut values = ControlValues::default();
    assert!(values.set("brightness", 1.1).is_err());
    assert!(values.set("decay", f32::NAN).is_err());
    assert!(values.set("missing", 0.5).is_err());
    values.set("decay", 3.25).expect("valid decay");
    assert_eq!(values.decay, 3.25);
}

#[test]
fn true_first_note_is_audible_in_the_same_block() {
    let mut instrument = instrument(48_000.0, 256, 4);
    let (left, right, report) = render(&mut instrument, &[timed(0, note_on(1, 69.0, 0.9))], 256);
    assert_eq!(report.notes_started, 1);
    assert!(peak(&left[..128]) > 0.01, "left attack too quiet");
    assert!(peak(&right[..128]) > 0.01, "right attack too quiet");
}

#[test]
fn repeat_pitch_is_strong_at_expected_fundamentals() {
    for (pitch, freq, off) in [(57.0, 220.0, 185.0), (69.0, 440.0, 370.0)] {
        let mut instrument = instrument(48_000.0, 8192, 2);
        let (left, _, _) = render(&mut instrument, &[timed(0, note_on(1, pitch, 0.9))], 8192);
        let steady = &left[1536..7680];
        let target = dft_mag(steady, freq, 48_000.0);
        let off_target = dft_mag(steady, off, 48_000.0);
        assert!(
            target > off_target * 3.0,
            "pitch {pitch}: target {target} vs off {off_target}"
        );
    }
}

#[test]
fn velocity_scales_attack_energy() {
    let mut quiet = instrument(48_000.0, 512, 2);
    let mut loud = instrument(48_000.0, 512, 2);
    let (quiet_l, _, _) = render(&mut quiet, &[timed(0, note_on(1, 69.0, 0.25))], 512);
    let (loud_l, _, _) = render(&mut loud, &[timed(0, note_on(1, 69.0, 1.0))], 512);
    assert!(
        rms(&loud_l[..256]) > rms(&quiet_l[..256]) * 1.5,
        "loud {} vs quiet {}",
        rms(&loud_l[..256]),
        rms(&quiet_l[..256])
    );
}

#[test]
fn bow_note_on_is_bow_only_sustained_and_distinct_from_pluck() {
    let mut bowed = instrument(48_000.0, 8192, 1);
    bowed
        .set_control("bowPressure", 0.75)
        .expect("bow pressure");
    let mut plucked = instrument(48_000.0, 8192, 1);

    let (bowed_left, _, _) = render(&mut bowed, &[timed(0, bow_note_on(1, 57.0, 1.0))], 8192);
    let (plucked_left, _, _) = render(&mut plucked, &[timed(0, note_on(1, 57.0, 1.0))], 8192);

    let bow_attack = peak(&bowed_left[..256]);
    let pluck_attack = peak(&plucked_left[..256]);
    assert!(
        bow_attack < pluck_attack * 0.25,
        "bow attack {bow_attack} should not contain the pluck transient {pluck_attack}"
    );
    let bow_tail = rms(&bowed_left[6144..]);
    let pluck_tail = rms(&plucked_left[6144..]);
    assert!(
        bow_tail > 0.002 && bow_tail > pluck_tail * 1.5,
        "bow tail {bow_tail} vs plucked decay tail {pluck_tail}"
    );
    let target = dft_mag(&bowed_left[2048..], 220.0, 48_000.0);
    let off_target = dft_mag(&bowed_left[2048..], 175.0, 48_000.0);
    assert!(
        target > off_target * 2.0,
        "bowed 220 Hz target {target} vs off {off_target}"
    );
}

#[test]
fn bow_velocity_scales_occurrence_pressure_for_life() {
    let mut instrument = instrument(48_000.0, 512, 1);
    instrument
        .set_control("bowPressure", 0.8)
        .expect("bow pressure");
    let mut left = vec![0.0; 512];
    let mut right = vec![0.0; 512];
    instrument
        .process_planar(
            &[timed(0, bow_note_on(1, 69.0, 0.5))],
            [&mut left, &mut right],
        )
        .expect("valid bow attack");
    let initial = instrument.voices[0].kernel.target_parameter(5).unwrap();
    assert!((initial - 0.4).abs() < 1e-6, "initial {initial}");
    instrument
        .process_planar(
            &[timed(
                0,
                InstrumentEvent::SetControl {
                    key: "bowPressure",
                    value: 0.5,
                },
            )],
            [&mut left, &mut right],
        )
        .expect("updated bow pressure");
    let updated = instrument.voices[0].kernel.target_parameter(5).unwrap();
    assert!((updated - 0.25).abs() < 1e-6, "updated {updated}");

    let mut invalid = vec![0.0; 128];
    let mut invalid_r = vec![0.0; 128];
    assert!(matches!(
        instrument.process_planar(
            &[timed(0, bow_note_on(2, 69.0, 0.0))],
            [&mut invalid, &mut invalid_r],
        ),
        Err(ProcessError::InvalidVelocity { .. })
    ));
}

#[test]
fn bow_velocity_changes_sustained_energy() {
    let mut strong = instrument(48_000.0, 8192, 1);
    let mut soft = instrument(48_000.0, 8192, 1);
    for instrument in [&mut strong, &mut soft] {
        instrument
            .set_control("bowPressure", 0.75)
            .expect("bow pressure");
    }
    let (strong_left, _, _) = render(&mut strong, &[timed(0, bow_note_on(1, 57.0, 1.0))], 8192);
    let (soft_left, _, _) = render(&mut soft, &[timed(0, bow_note_on(1, 57.0, 0.35))], 8192);
    let strong_tail = rms(&strong_left[6144..]);
    let soft_tail = rms(&soft_left[6144..]);
    assert!(
        strong_tail > soft_tail * 1.2,
        "strong bow {strong_tail} vs soft bow {soft_tail}"
    );
}

#[test]
fn bow_note_on_uses_same_identity_and_pitch_validation() {
    let mut instrument = instrument(48_000.0, 128, 1);
    let mut left = vec![0.0; 128];
    let mut right = vec![0.0; 128];
    let duplicate = [
        timed(0, note_on(1, 69.0, 0.8)),
        timed(1, bow_note_on(1, 70.0, 0.8)),
    ];
    assert!(matches!(
        instrument.process_planar(&duplicate, [&mut left, &mut right]),
        Err(ProcessError::DuplicateOccurrenceId {
            index: 1,
            occurrence_id: 1
        })
    ));

    let bent_out_of_range = [
        timed(0, InstrumentEvent::PitchBend { semitones: 2.0 }),
        timed(0, bow_note_on(2, 118.0, 0.8)),
    ];
    assert!(matches!(
        instrument.process_planar(&bent_out_of_range, [&mut left, &mut right]),
        Err(ProcessError::UnsupportedPitch { index: 1, .. })
    ));
}

#[test]
fn bowed_presets_are_distinct_and_sustain_real_bow_input() {
    let mut rendered = Vec::new();
    for name in ["Glass Bow", "Velvet Bow"] {
        let mut instrument = instrument(48_000.0, 8192, 1);
        apply_factory_preset(&mut instrument, name).expect("bowed preset applies");
        assert!(instrument.controls().bow_pressure > 0.0);
        let (left, _, _) = render(
            &mut instrument,
            &[timed(0, bow_note_on(1, 57.0, 1.0))],
            8192,
        );
        let tail = rms(&left[6144..]);
        let target = dft_mag(&left[2048..], 220.0, 48_000.0);
        let off_target = dft_mag(&left[2048..], 175.0, 48_000.0);
        assert!(
            tail > 0.001 && target > off_target * 2.0,
            "{name}: tail {tail}, target {target}, off {off_target}"
        );
        assert!(
            !rendered.contains(&left),
            "{name} renders identically to another bowed preset"
        );
        rendered.push(left);
    }
}

#[test]
fn retrigger_after_silence_repeats_attack_bit_exactly() {
    let mut instrument = instrument(48_000.0, 4096, 4);
    let (first_l, first_r, _) = render(
        &mut instrument,
        &[timed(0, note_on(1, 69.0, 0.8)), timed(64, note_off(1))],
        4096,
    );
    let (second_l, second_r, _) = render(&mut instrument, &[timed(0, note_on(2, 69.0, 0.8))], 512);
    assert_eq!(&first_l[..64], &second_l[..64]);
    assert_eq!(&first_r[..64], &second_r[..64]);
    assert!(peak(&second_l) > 0.01);
}

#[test]
fn note_off_release_reaches_silence() {
    let mut instrument = instrument(48_000.0, 8192, 2);
    let (left, _, report) = render(
        &mut instrument,
        &[timed(0, note_on(1, 69.0, 0.9)), timed(256, note_off(1))],
        8192,
    );
    assert_eq!(report.notes_released, 1);
    assert!(peak(&left[..256]) > 0.01);
    assert_eq!(peak(&left[4200..]), 0.0);
    assert_eq!(report.voices_active_at_end, 0);
}

#[test]
fn release_retires_on_the_exact_frame_at_supported_rates() {
    for (rate, frames) in [
        (8_000, 640),
        (22_050, 1764),
        (44_100, 3528),
        (48_000, 3840),
        (96_000, 7680),
        (192_000, 15360),
        (384_000, 30720),
    ] {
        for pedal in [false, true] {
            let mut v = instrument(rate as f32, 257, 1);
            let down = timed(0, InstrumentEvent::SustainPedal { down: true });
            let on = timed(0, note_on(1, 69.0, 0.9));
            let release = if pedal {
                render(&mut v, &[down, on, timed(70, note_off(1))], 128);
                InstrumentEvent::SustainPedal { down: false }
            } else {
                render(&mut v, &[on], 128);
                note_off(1)
            };
            let (_, _, report) = render(&mut v, &[timed(13, release)], 113);
            assert_eq!(report.notes_released, 1);
            let mut remaining = frames - 100;
            while remaining > 1 {
                let n = (remaining - 1).min(257);
                let (_, _, report) = render(&mut v, &[], n);
                assert_eq!(report.voices_active_at_end, 1, "early at {rate}");
                remaining -= n;
            }
            assert_eq!(
                render(&mut v, &[], 1).2.voices_active_at_end,
                0,
                "late at {rate}"
            );
            let (l, r, report) = render(&mut v, &[], 16);
            assert_eq!(report.voices_active_at_end, 0);
            assert!(l.iter().chain(&r).all(|&x| x == 0.0));
        }
    }
}

#[test]
fn sustain_pedal_up_releases_all_held_voices_without_sticking() {
    let mut instrument = instrument(48_000.0, 8192, 4);
    let events = [
        timed(0, InstrumentEvent::SustainPedal { down: true }),
        timed(0, note_on(1, 57.0, 0.8)),
        timed(0, note_on(2, 60.0, 0.8)),
        timed(0, note_on(3, 64.0, 0.8)),
        timed(0, note_on(4, 67.0, 0.8)),
        timed(128, note_off(1)),
        timed(128, note_off(2)),
        timed(128, note_off(3)),
        timed(128, note_off(4)),
        timed(256, InstrumentEvent::SustainPedal { down: false }),
    ];
    let (left, right, report) = render(&mut instrument, &events, 8192);
    assert_eq!(report.notes_released, 4);
    assert!(peak(&left[4200..]) == 0.0 && peak(&right[4200..]) == 0.0);
    assert!(left.iter().all(|value| value.is_finite()));
    assert!(right.iter().all(|value| value.is_finite()));
}

#[test]
fn panic_and_reset_produce_immediate_silence() {
    for terminal in [InstrumentEvent::Panic, InstrumentEvent::Reset] {
        let mut instrument = instrument(48_000.0, 512, 2);
        let (left, right, report) = render(
            &mut instrument,
            &[timed(0, note_on(1, 69.0, 0.9)), timed(128, terminal)],
            512,
        );
        assert!(peak(&left[..120]) > 0.01);
        assert_eq!(peak(&left[128..]), 0.0);
        assert_eq!(peak(&right[128..]), 0.0);
        assert_eq!(report.voices_active_at_end, 0);
    }
}

#[test]
fn independent_instances_are_deterministic_and_do_not_share_voices() {
    let events = [
        timed(0, note_on(11, 57.0, 0.8)),
        timed(64, note_on(12, 64.0, 0.7)),
        timed(256, note_off(11)),
    ];
    let mut first = instrument(48_000.0, 1024, 4);
    let mut second = instrument(48_000.0, 1024, 4);
    let a = render(&mut first, &events, 1024);
    let b = render(&mut second, &events, 1024);
    assert_eq!(a.0, b.0);
    assert_eq!(a.1, b.1);
    let c = render(&mut second, &[timed(0, note_on(13, 69.0, 0.5))], 256);
    assert!(
        peak(&c.0) > 0.0,
        "second instance remains independently playable"
    );
}

#[test]
fn two_sample_rates_render_supported_notes() {
    for sample_rate in [44_100.0, 48_000.0] {
        let mut instrument = instrument(sample_rate, 4096, 2);
        let (left, right, _) = render(&mut instrument, &[timed(0, note_on(1, 69.0, 0.9))], 4096);
        assert!(peak(&left) > 0.01 && peak(&right) > 0.01);
        assert!(left.iter().all(|value| value.is_finite()));
        assert!(right.iter().all(|value| value.is_finite()));
        let steady = &left[1024..];
        let target = dft_mag(steady, 440.0, sample_rate as f64);
        let off = dft_mag(steady, 370.0, sample_rate as f64);
        assert!(
            target > off * 2.0,
            "sample_rate {sample_rate}: {target} vs {off}"
        );
    }
}

#[test]
fn irregular_and_fixed_partitions_are_bit_identical() {
    let absolute_events = vec![
        (0usize, note_on(1, 57.0, 0.8)),
        (97, note_on(2, 64.0, 0.7)),
        (
            311,
            InstrumentEvent::SetControl {
                key: "brightness",
                value: 0.9,
            },
        ),
        (512, InstrumentEvent::PitchBend { semitones: 0.5 }),
        (777, note_off(1)),
        (1024, InstrumentEvent::SustainPedal { down: true }),
        (1100, note_on(3, 69.0, 0.6)),
        (1400, note_off(3)),
        (1800, InstrumentEvent::SustainPedal { down: false }),
        (2048, InstrumentEvent::PitchBend { semitones: 0.0 }),
        (2300, note_off(2)),
    ];
    let total = 4096usize;
    let fixed = render_schedule(48_000.0, total, &absolute_events, &[512]);
    let irregular = render_schedule(
        48_000.0,
        total,
        &absolute_events,
        &[1, 7, 31, 128, 333, 512, 17, 250, 89, 641],
    );
    assert_eq!(fixed.0, irregular.0, "left partition mismatch");
    assert_eq!(fixed.1, irregular.1, "right partition mismatch");
}

#[test]
fn state_recall_across_instances_is_clean_and_deterministic() {
    let mut source = instrument(48_000.0, 1024, 2);
    source.set_control("decay", 4.5).expect("decay");
    source.set_control("brightness", 0.31).expect("brightness");
    let encoded = source.encode_state();
    let mut restored = instrument(48_000.0, 1024, 2);
    restored.apply_state(&encoded).expect("state valid");
    assert_eq!(restored.controls(), source.controls());
    let events = [timed(0, note_on(1, 69.0, 0.8))];
    let a = render(&mut source, &events, 1024);
    let b = render(&mut restored, &events, 1024);
    assert_eq!(a.0, b.0);
    assert_eq!(a.1, b.1);
}

#[test]
fn five_original_presets_are_valid_distinct_and_audible() {
    assert_eq!(FACTORY_PRESETS.len(), 5);
    let mut unique = Vec::new();
    let mut bowed = 0usize;
    for preset in FACTORY_PRESETS {
        let mut instrument = instrument(48_000.0, 1024, 2);
        apply_factory_preset(&mut instrument, preset.name).expect("preset applies");
        let controls = instrument.controls();
        bowed += usize::from(controls.bow_pressure > 0.0);
        assert!(!unique.contains(&controls), "duplicate preset controls");
        unique.push(controls);
        let (left, _, _) = render(&mut instrument, &[timed(0, note_on(1, 69.0, 0.8))], 1024);
        assert!(peak(&left) > 0.005, "{} is not audible", preset.name);
    }
    assert!(bowed >= 2, "expected distinct bowed presets");
    assert!(apply_factory_preset(&mut instrument(48_000.0, 64, 1), "missing").is_err());
}

#[test]
fn long_level_zero_tail_becomes_nonzero_when_level_returns() {
    let mut instrument = instrument(48_000.0, 8192, 2);
    let events = [
        timed(
            0,
            InstrumentEvent::SetControl {
                key: "level",
                value: 0.0,
            },
        ),
        timed(0, note_on(1, 69.0, 0.95)),
    ];
    let (left, right, _) = render(&mut instrument, &events, 8192);
    assert_eq!(peak(&left), 0.0);
    assert_eq!(peak(&right), 0.0);
    for _ in 0..12 {
        let (silent_l, silent_r, _) = render(&mut instrument, &[], 8192);
        assert_eq!(peak(&silent_l), 0.0);
        assert_eq!(peak(&silent_r), 0.0);
    }
    let (tail_l, tail_r, _) = render(
        &mut instrument,
        &[timed(
            0,
            InstrumentEvent::SetControl {
                key: "level",
                value: 0.85,
            },
        )],
        4096,
    );
    assert!(
        peak(&tail_l) > 1e-4 || peak(&tail_r) > 1e-4,
        "ringing tail was erased while level was zero: l={} r={}",
        peak(&tail_l),
        peak(&tail_r)
    );
}

#[test]
fn deterministic_stealing_uses_unique_occurrences_and_reports_theft() {
    let mut instrument = instrument(48_000.0, 512, 2);
    let events = [
        timed(0, note_on(1, 57.0, 0.8)),
        timed(0, note_on(2, 60.0, 0.8)),
        timed(0, note_on(3, 64.0, 0.8)),
    ];
    let (_, _, report) = render(&mut instrument, &events, 512);
    assert_eq!(report.notes_started, 3);
    assert_eq!(report.voices_stolen, 1);
    assert_eq!(report.voices_active_at_end, 2);
    let duplicate = [timed(0, note_on(3, 69.0, 0.5))];
    assert!(matches!(
        instrument
            .process_planar(&duplicate, [&mut vec![0.0; 16][..], &mut vec![0.0; 16][..]])
            .expect_err("duplicate occurrence must fail"),
        ProcessError::DuplicateOccurrenceId { .. }
    ));
}

#[test]
fn output_slices_event_order_capacity_and_expression_refusal_are_exact() {
    let mut instrument = instrument(48_000.0, 128, 2);
    let mut left = vec![0.0; 64];
    let mut right = vec![0.0; 32];
    assert!(matches!(
        instrument.process_planar(&[], [&mut left, &mut right]),
        Err(ProcessError::OutputLengthMismatch { .. })
    ));
    let mut long_l = vec![0.0; 129];
    let mut long_r = vec![0.0; 129];
    assert!(matches!(
        instrument.process_planar(&[], [&mut long_l, &mut long_r]),
        Err(ProcessError::TooManyFrames { .. })
    ));
    let unordered = [
        timed(8, note_on(1, 69.0, 0.8)),
        timed(7, note_on(2, 69.0, 0.8)),
    ];
    let mut l = vec![0.0; 128];
    let mut r = vec![0.0; 128];
    assert!(matches!(
        instrument.process_planar(&unordered, [&mut l, &mut r]),
        Err(ProcessError::UnorderedEvents { index: 1 })
    ));
    let out_of_range = [timed(128, note_on(1, 69.0, 0.8))];
    assert!(matches!(
        instrument.process_planar(&out_of_range, [&mut l, &mut r]),
        Err(ProcessError::EventOutOfRange { .. })
    ));
    for (event, expected) in [
        (
            InstrumentEvent::Pressure { value: 0.5 },
            ProcessError::UnsupportedPressure { index: 0 },
        ),
        (
            InstrumentEvent::ModWheel { value: 0.5 },
            ProcessError::UnsupportedModWheel { index: 0 },
        ),
    ] {
        assert_eq!(
            instrument.process_planar(&[timed(0, event)], [&mut l, &mut r]),
            Err(expected)
        );
    }
    let capabilities = instrument.capabilities();
    assert!(!capabilities.pressure);
    assert!(!capabilities.mod_wheel);
    assert_eq!(capabilities.pitch_bend_semitones, Some(2.0));
}

#[test]
fn bend_aware_boundaries_refuse_clamped_low_and_high_pitches() {
    let mut instrument = instrument(48_000.0, 128, 2);
    let (minimum_hz, maximum_hz) = instrument.supported_freq_range_hz();
    assert_eq!((minimum_hz, maximum_hz), (20.0, 8000.0));

    // MIDI 16 is inside unbent (~20.60 Hz), but bending it down two semitones
    // would cross the low waveguide boundary and must fail before rendering.
    let low_prebent = [
        timed(0, InstrumentEvent::PitchBend { semitones: -2.0 }),
        timed(0, note_on(1, 16.0, 0.8)),
    ];
    let mut l = vec![0.0; 128];
    let mut r = vec![0.0; 128];
    assert!(matches!(
        instrument.process_planar(&low_prebent, [&mut l, &mut r]),
        Err(ProcessError::UnsupportedPitch { index: 1, .. })
    ));

    // MIDI 118 is inside unbent (~7453 Hz), but bending it up two semitones
    // crosses the high parameter boundary and must likewise fail.
    let high_prebent = [
        timed(0, InstrumentEvent::PitchBend { semitones: 2.0 }),
        timed(0, note_on(2, 118.0, 0.8)),
    ];
    assert!(matches!(
        instrument.process_planar(&high_prebent, [&mut l, &mut r]),
        Err(ProcessError::UnsupportedPitch { index: 1, .. })
    ));

    // Without pre-existing bend those exact boundary-adjacent pitches are valid.
    assert!(instrument.validate_pitch(16.0).is_ok());
    assert!(instrument.validate_pitch(118.0).is_ok());
    let accepted = [
        timed(0, note_on(3, 16.0, 0.8)),
        timed(0, note_on(4, 118.0, 0.8)),
    ];
    assert!(
        instrument
            .process_planar(&accepted, [&mut l, &mut r])
            .is_ok()
    );

    // A later bend that would move either active voice outside the kernel domain
    // is refused rather than relying on upstream parameter clamping.
    assert!(matches!(
        instrument.process_planar(
            &[timed(0, InstrumentEvent::PitchBend { semitones: 2.0 })],
            [&mut l, &mut r],
        ),
        Err(ProcessError::UnsupportedPitchBend { .. })
    ));
}

#[test]
fn playable_pitch_range_tracks_pre_existing_bend() {
    let mut instrument = instrument(48_000.0, 128, 1);
    let unbent = instrument.playable_pitch_range_midi();
    let mut l = vec![0.0; 128];
    let mut r = vec![0.0; 128];
    instrument
        .process_planar(
            &[timed(0, InstrumentEvent::PitchBend { semitones: 2.0 })],
            [&mut l, &mut r],
        )
        .expect("bend without active voices is valid");
    let bent = instrument.playable_pitch_range_midi();
    assert!(bent.0 < unbent.0);
    assert!(bent.1 < unbent.1);
    assert!(matches!(
        instrument.validate_pitch(118.0),
        Err(ProcessError::UnsupportedPitch { .. })
    ));
}

#[test]
fn upstream_level_zero_idle_cleanup_is_documented_and_adapter_mitigated() {
    // Direct upstream evidence for the reason the adapter applies `level` in
    // the voice mix: the kernel currently uses post-level silence for its idle
    // cleanup. With kernel level exactly zero it can classify a still-ringing
    // waveguide as quiet and clear it before level returns.
    let mut direct = PluckedString::new(48_000.0, manifold_pack_synth::plucked_string::DEFAULTS);
    assert!(direct.set_parameter(7, 0.0));
    direct.pluck(0.95);
    let mut control = PluckedString::new(48_000.0, manifold_pack_synth::plucked_string::DEFAULTS);
    control.pluck(0.95);
    let mut left = vec![0.0f32; 8192];
    let mut right = vec![0.0f32; 8192];
    let mut control_left = vec![0.0f32; 8192];
    let mut control_right = vec![0.0f32; 8192];
    for _ in 0..3 {
        direct.process_planar(None, None, [&mut left, &mut right]);
        control.process_planar(None, None, [&mut control_left, &mut control_right]);
        assert_eq!(peak(&left), 0.0);
    }
    assert!(
        peak(&control_left) > 0.001,
        "positive control decayed unexpectedly fast"
    );
    assert!(direct.set_parameter(7, 1.0));
    direct.process_planar(None, None, [&mut left, &mut right]);
    assert_eq!(
        peak(&left),
        0.0,
        "direct upstream kernel tail changed: re-check adapter mitigation"
    );

    // The adapter-level contract is the reverse and is covered in detail by
    // long_level_zero_tail_becomes_nonzero_when_level_returns.
}

#[test]
fn pitch_bend_changes_sustained_pitch_at_event_boundary() {
    let mut instrument = instrument(48_000.0, 4096, 2);
    let events = [
        timed(0, note_on(1, 69.0, 0.8)),
        timed(512, InstrumentEvent::PitchBend { semitones: 1.0 }),
    ];
    let (left, _, _) = render(&mut instrument, &events, 4096);
    let bent = &left[1536..];
    let target = dft_mag(bent, 440.0 * 2f64.powf(1.0 / 12.0), 48_000.0);
    let unbent = dft_mag(bent, 440.0, 48_000.0);
    assert!(
        target > unbent * 1.5,
        "bent target {target} vs unbent {unbent}"
    );
}

#[test]
fn high_sample_rate_low_note_uses_exact_supported_range_policy() {
    let instrument = instrument(192_000.0, 512, 1);
    let (minimum, _) = instrument.supported_freq_range_hz();
    assert!((minimum - 23.46).abs() < 0.05);
    assert!(matches!(
        instrument.validate_pitch(16.0),
        Err(ProcessError::UnsupportedPitch { .. })
    ));
    assert!(instrument.validate_pitch(19.0).is_ok());
}

#[test]
fn high_sample_rates_repeat_expected_fundamentals() {
    for sample_rate in [96_000.0, 192_000.0] {
        for (pitch, target_hz, off_hz) in [(69.0, 440.0, 330.0), (81.0, 880.0, 660.0)] {
            let mut instrument = instrument(sample_rate, 8192, 1);
            let (left, _, _) = render(&mut instrument, &[timed(0, note_on(1, pitch, 0.9))], 8192);
            let steady = &left[1536..7680];
            let target = dft_mag(steady, target_hz, f64::from(sample_rate));
            let off_target = dft_mag(steady, off_hz, f64::from(sample_rate));
            assert!(
                target > off_target * 2.0,
                "{sample_rate} Hz pitch {pitch}: target {target} vs off {off_target}"
            );
        }
    }
}

#[test]
fn over_capacity_event_batches_are_rejected_before_mutation() {
    let mut instrument = instrument(48_000.0, 128, 1);
    let events = (0..=MAX_EVENTS_PER_BLOCK)
        .map(|index| timed(0, note_on(index as u64 + 1, 69.0, 0.5)))
        .collect::<Vec<_>>();
    let mut left = vec![0.0; 128];
    let mut right = vec![0.0; 128];
    assert!(matches!(
        instrument.process_planar(&events, [&mut left, &mut right]),
        Err(ProcessError::TooManyEvents { .. })
    ));
    assert_eq!(peak(&left), 0.0);
    assert_eq!(peak(&right), 0.0);
}
