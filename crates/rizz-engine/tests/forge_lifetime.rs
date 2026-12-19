//! Consumer-neutral Forge live event regression probes. No plugin or hardware required.
mod common;

use common::assert_no_alloc;
use rizz_dsp::forge::matrix::TrackInput;
use rizz_engine::{
    forge_live::{
        AdapterEvent, AutomationBlock, BEND, ControlHook, PANIC, PRESSURE, RenderState, SUSTAIN,
        WHEEL, push_adapter,
    },
    forge_node::{Hooks, LiveGate},
};

fn note(sample: u32, channel: u8, note_id: i32, on: bool) -> AdapterEvent {
    if on {
        AdapterEvent::NoteOn {
            sample,
            channel,
            pitch: 60,
            note_id,
            velocity: 0.75,
        }
    } else {
        AdapterEvent::NoteOff {
            sample,
            channel,
            pitch: 60,
            note_id,
        }
    }
}

#[test]
fn pedal_up_releases_only_the_old_note_under_retrigger_and_channel_overlap() {
    let mut r = RenderState::new();
    r.automation.push(SUSTAIN, 1, 1., 64);
    r.automation.push(SUSTAIN, 20, 0., 64);
    for event in [
        note(0, 0, 3, true),
        note(3, 0, 3, false),
        note(4, 0, 4, true),
        note(6, 1, 4, true),
        note(24, 0, 3, false),
        note(26, 1, 4, false),
        note(29, 0, 4, false),
    ] {
        push_adapter(&mut r, event);
    }
    assert_no_alloc(|| r.merge_and_convert(64));
    assert_eq!(r.live_events.len(), 6);
    let attacks: Vec<_> = r.live_events[..3]
        .iter()
        .map(|e| match e.gate {
            LiveGate::NoteOn { lane, .. } => lane,
            _ => panic!("early release"),
        })
        .collect();
    for (i, (sample, attack)) in [(20, 0), (26, 2), (29, 1)].into_iter().enumerate() {
        let event = &r.live_events[i + 3];
        assert_eq!(event.sample, sample);
        assert_eq!(
            event.gate,
            LiveGate::NoteOff {
                lane: attacks[attack]
            }
        );
    }
    assert_eq!(r.dropped_events, 0);
}

#[test]
fn released_note_id_can_retrigger_without_stealing_the_pedal_tail() {
    // Reusing an ID after key-up differs from retriggering a still-held ID.
    // The old lane belongs to the pedal until sample 20, even when the next
    // key has the same channel, pitch and explicit ID.
    for (old, new) in [(3, 4), (-1, -1), (3, 3)] {
        let mut r = RenderState::new();
        r.automation.push(SUSTAIN, 1, 1., 64);
        r.automation.push(SUSTAIN, 20, 0., 64);
        for event in [
            note(0, 0, old, true),
            note(3, 0, old, false),
            note(4, 0, new, true),
            note(29, 0, new, false),
        ] {
            push_adapter(&mut r, event);
        }
        assert_no_alloc(|| r.merge_and_convert(64));
        assert_eq!(r.dropped_events, 0);
        assert_eq!(r.live_events.len(), 4);
        for (event, (sample, lane, on)) in
            r.live_events
                .iter()
                .zip([(0, 0, true), (4, 1, true), (20, 0, false), (29, 1, false)])
        {
            let expected = if on {
                LiveGate::NoteOn {
                    lane,
                    key: 60,
                    velocity: 0.75,
                }
            } else {
                LiveGate::NoteOff { lane }
            };
            assert_eq!(
                (event.sample, event.gate),
                (sample, expected),
                "IDs {old}/{new}"
            );
        }
    }
}

#[test]
fn expression_uses_current_frame_and_bipolar_bend() {
    let mut a = AutomationBlock::new();
    a.initial[BEND] = 0.5;
    for (key, value) in [(WHEEL, 1.), (BEND, 0.), (PRESSURE, 0.5)] {
        a.push(key, 3, value, 8);
    }
    a.push(BEND, 7, 1., 8);
    let mut hook = ControlHook::new(&a);
    let mut tracks = [TrackInput {
        sample: 0,
        base_plain: 0.,
        offset: 0.,
    }; 7];
    assert_no_alloc(|| {
        for i in 0..8 {
            hook.controls(&mut tracks);
            // Initial host position is -1. Frame 3 reaches the first target.
            let progress = ((i + 1) as f32 / 4.).min(1.);
            let bend = if i < 4 {
                -progress
            } else {
                (i - 3) as f32 / 2. - 1.
            };
            assert_eq!(hook.performance(), [progress, bend, progress * 0.5]);
        }
    });
}

fn full_pedal_queue() -> RenderState {
    let mut r = RenderState::new();
    for offset in 0..128 {
        r.automation
            .push(SUSTAIN, offset, if offset % 2 == 0 { 1. } else { 0. }, 256);
    }
    r
}

#[test]
fn dense_pedal_does_not_suppress_a_later_explicit_panic() {
    let mut r = full_pedal_queue();
    push_adapter(&mut r, note(129, 0, 13, true));
    r.automation.push(PANIC, 150, 0., 256);
    assert_no_alloc(|| r.merge_and_convert(256));
    assert!(
        r.live_events
            .iter()
            .any(|e| e.sample == 150 && e.gate == LiveGate::Panic)
    );
}

#[test]
fn dense_pedal_with_initial_panic_cannot_grow_callback_storage() {
    let mut r = full_pedal_queue();
    r.automation.initial[PANIC] = 1.;
    let capacity = r.control_events.capacity();
    assert_no_alloc(|| r.merge_and_convert(256));
    assert_eq!(r.control_events.capacity(), capacity);
    assert!(
        r.live_events
            .iter()
            .any(|e| e.sample == 0 && e.gate == LiveGate::Panic)
    );
}

#[test]
fn carried_lanes_and_full_retriggers_leave_room_for_all_panic_points() {
    use rizz_engine::forge_live::{ALL_NOTES_OFF, MAX_HOST_EVENTS, MAX_POINTS};
    let mut r = RenderState::new();
    for id in 0..32 {
        push_adapter(&mut r, note(0, 0, id, true));
    }
    assert_no_alloc(|| r.merge_and_convert(1));
    r.adapter_events.clear();
    for i in 0..MAX_HOST_EVENTS {
        push_adapter(&mut r, note(i as u32, 0, 0, true));
    }
    let end = MAX_HOST_EVENTS as i32;
    let frames = end + 1 + MAX_POINTS as i32;
    r.automation.push(ALL_NOTES_OFF, end, 0., frames);
    for i in end + 1..frames {
        r.automation.push(PANIC, i, 0., frames);
    }
    assert_no_alloc(|| r.merge_and_convert(frames));
    assert_eq!(r.dropped_events, 0);
    let panic_start = MAX_HOST_EVENTS * 2 + 32;
    assert_eq!(r.live_events.len(), panic_start + MAX_POINTS);
    for (i, event) in r.live_events[panic_start..].iter().enumerate() {
        assert_eq!(event.gate, LiveGate::Panic);
        assert_eq!(event.sample, end as u32 + 1 + i as u32);
    }
}
