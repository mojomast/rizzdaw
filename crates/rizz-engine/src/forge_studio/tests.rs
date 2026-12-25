use super::*;
use crate::alloc_guard::{assert_no_alloc, is_installed};

mod parity;
mod voicebound;

const PATCH: &str = r#"{"version":1,"set":{},"route":[{"slot":1,"source":"pressure","dest":"osc1.level","depth":-0.5}]}"#;

fn instrument() -> StudioInstrument {
    assert!(is_installed());
    StudioInstrument::prepare(PATCH, 48_000, 1024).unwrap()
}

fn on(sample: u32, channel: u8, note_id: i32, velocity: f32) -> Event {
    Event::NoteOn {
        sample,
        channel,
        pitch: 60,
        note_id,
        velocity,
    }
}

fn off(sample: u32, channel: u8, note_id: i32) -> Event {
    Event::NoteOff {
        sample,
        channel,
        pitch: 60,
        note_id,
    }
}

fn block(synth: &mut StudioInstrument, events: &[Event]) -> [f32; 1024] {
    let mut left = [f32::NAN; 1024];
    let mut right = [f32::NAN; 1024];
    assert_no_alloc(|| synth.process(events, &mut left, &mut right)).unwrap();
    assert!(left.iter().chain(&right).all(|x| x.is_finite()));
    left
}

fn audible(samples: &[f32]) -> bool {
    samples.iter().any(|s| s.abs() > 0.0001)
}

#[test]
fn live_level_mutes_and_restores_a_held_note() {
    let draft = PATCH.replace("{}", r#"{"osc1.level":0,"osc2.level":0}"#);
    let muted = LiveBases::between(
        &serde_json::from_str(PATCH).unwrap(),
        &serde_json::from_str(&draft).unwrap(),
    )
    .unwrap();
    let mut synth = instrument();
    assert!(audible(&block(&mut synth, &[on(0, 0, 1, 1.)])));
    assert_no_alloc(|| synth.set_live_bases(muted));
    for _ in 0..8 {
        block(&mut synth, &[]);
    }
    assert!(block(&mut synth, &[]).iter().all(|x| x.abs() < 1e-5));
    assert_no_alloc(|| synth.set_live_bases(LiveBases::default()));
    assert!(audible(&block(&mut synth, &[])));
}

#[test]
fn repeated_pitch_and_id_do_not_release_another_channel_or_a_new_press() {
    let mut synth = instrument();
    block(
        &mut synth,
        &[
            on(0, 1, 7, 0.5),
            on(1, 1, 8, 0.8),
            on(2, 2, 7, 1.),
            on(3, 1, 8, 1.),
            off(4, 1, 7),
            off(5, 1, 7),
            off(6, 2, 8),
        ],
    );
    let lanes = &synth.render.lanes;
    assert_eq!(lanes.lane_note_id.iter().filter(|&&id| id >= 0).count(), 2);
    assert_ne!(lanes.lane_for(128 + 60, 8), u8::MAX);
    assert_ne!(lanes.lane_for(256 + 60, 7), u8::MAX);
    block(&mut synth, &[off(0, 1, 8), on(1, 2, 7, 0.)]);
    assert!(synth.render.lanes.lane_note_id.iter().all(|&id| id == -1));
    for _ in 0..10 {
        block(&mut synth, &[]);
    }
    assert_eq!(block(&mut synth, &[]), [0.; 1024]);
}

#[test]
fn pedal_owns_the_old_press_and_release_all_keeps_envelope_tails() {
    let mut synth = instrument();
    block(
        &mut synth,
        &[
            on(0, 0, 3, 1.),
            Event::Sustain {
                sample: 4,
                on: true,
            },
            off(300, 0, 3),
        ],
    );
    block(&mut synth, &[on(0, 0, 3, 0.7)]);
    assert_eq!(
        synth.render.lanes.sustained.iter().filter(|&&s| s).count(),
        1
    );
    block(
        &mut synth,
        &[Event::Sustain {
            sample: 8,
            on: false,
        }],
    );
    assert_ne!(synth.render.lanes.lane_for(60, 3), u8::MAX);
    block(
        &mut synth,
        &[
            Event::Sustain {
                sample: 0,
                on: true,
            },
            Event::AllNotesOff { sample: 0 },
        ],
    );
    for _ in 0..11 {
        assert!(audible(&block(&mut synth, &[])));
    }
    assert_no_alloc(|| synth.release_all());
    assert!(audible(&block(&mut synth, &[])[128..]));
    for _ in 0..10 {
        block(&mut synth, &[]);
    }
    assert_eq!(block(&mut synth, &[]), [0.; 1024]);
}

#[test]
fn panic_and_overflow_clear_held_and_sustained_notes_without_allocating() {
    let mut synth = instrument();
    let held = [
        Event::Sustain {
            sample: 0,
            on: true,
        },
        on(1, 0, 3, 1.),
        off(200, 0, 3),
        on(201, 0, 4, 1.),
    ];
    block(&mut synth, &held);
    let out = block(&mut synth, &[Event::Panic { sample: 100 }]);
    assert!(audible(&out[..100]));
    assert!(out[148..].iter().all(|&x| x == 0.));
    assert!(!synth.render.lanes.sustain);

    // Stress the exact event budget, including lane stealing. The next
    // oversized batch must not apply its prefix and discard the final off.
    let full: [_; MAX_EVENTS] = std::array::from_fn(|i| on(0, 0, i as i32, 0.25));
    block(&mut synth, &full);
    let mut overflow = [on(0, 0, 4, 1.); MAX_EVENTS + 1];
    overflow[MAX_EVENTS] = off(1, 0, 4);
    let result = assert_no_alloc(|| synth.process(&overflow, &mut [0.; 128], &mut [0.; 128]));
    assert_eq!(result, Err(ProcessError::Overflow));
    assert_eq!(block(&mut synth, &[]), [0.; 1024]);
    assert!(audible(&block(&mut synth, &held)));
    assert_no_alloc(|| synth.panic());
    assert_eq!(block(&mut synth, &[])[48..], [0.; 976]);
}

#[test]
fn pressure_is_a_step_at_the_requested_sample_and_velocity_is_audible() {
    let plain = block(&mut instrument(), &[on(0, 0, 1, 1.)]);
    let soft = block(&mut instrument(), &[on(0, 0, 1, 0.25)]);
    let pressed = block(
        &mut instrument(),
        &[
            on(0, 0, 1, 1.),
            Event::Pressure {
                sample: 256,
                value: 1.,
            },
        ],
    );
    assert!(audible(&plain));
    assert_ne!(plain, soft);
    assert_eq!(plain[..256], pressed[..256]);
    assert_ne!(plain[256..], pressed[256..]);
}

#[test]
fn irregular_callback_partition_is_sample_identical_in_both_planes() {
    let mut whole = instrument();
    let mut split = instrument();
    let mut a = ([0.; 1024], [0.; 1024]);
    let mut b = ([0.; 1024], [0.; 1024]);
    assert_no_alloc(|| {
        whole.set_transport(108., 0, 0.);
        split.set_transport(108., 0, 0.);
        whole
            .process(
                &[
                    on(125, 2, 1, 0.9),
                    Event::Pressure {
                        sample: 211,
                        value: 0.8,
                    },
                    Event::Sustain {
                        sample: 260,
                        on: true,
                    },
                    off(260, 2, 1),
                    on(451, 2, 1, 0.3),
                    Event::Bend {
                        sample: 509,
                        value: -0.5,
                    },
                    Event::Sustain {
                        sample: 600,
                        on: false,
                    },
                    off(732, 2, 1),
                ],
                &mut a.0,
                &mut a.1,
            )
            .unwrap();
        split
            .process(&[on(125, 2, 1, 0.9)], &mut b.0[..211], &mut b.1[..211])
            .unwrap();
        split
            .process(
                &[
                    Event::Pressure {
                        sample: 0,
                        value: 0.8,
                    },
                    Event::Sustain {
                        sample: 49,
                        on: true,
                    },
                    off(49, 2, 1),
                ],
                &mut b.0[211..401],
                &mut b.1[211..401],
            )
            .unwrap();
        split
            .process(
                &[
                    on(50, 2, 1, 0.3),
                    Event::Bend {
                        sample: 108,
                        value: -0.5,
                    },
                ],
                &mut b.0[401..600],
                &mut b.1[401..600],
            )
            .unwrap();
        split
            .process(
                &[
                    Event::Sustain {
                        sample: 0,
                        on: false,
                    },
                    off(132, 2, 1),
                ],
                &mut b.0[600..],
                &mut b.1[600..],
            )
            .unwrap();
    });
    assert!(audible(&a.0));
    assert_eq!(a, b);
}

#[test]
fn malformed_blocks_are_rejected_before_applying_any_prefix() {
    let mut synth = instrument();
    for events in [
        [on(0, 1, 1, 1.), off(16, 1, 1)],
        [on(0, 1, 1, 1.), off(1, 16, 1)],
        [on(0, 1, 1, f32::NAN), off(1, 1, 1)],
        [on(2, 1, 1, 1.), off(1, 1, 1)],
    ] {
        let result = assert_no_alloc(|| synth.process(&events, &mut [0.; 16], &mut [0.; 16]));
        assert_eq!(result, Err(ProcessError::InvalidEvent));
    }
    assert_eq!(block(&mut synth, &[]), [0.; 1024]);
    let mut too_large = [1.; 1025];
    let result = assert_no_alloc(|| synth.process(&[], &mut too_large, &mut [0.; 1025]));
    assert_eq!(result, Err(ProcessError::InvalidBlock));
    assert_eq!(too_large, [0.; 1025]);
}
