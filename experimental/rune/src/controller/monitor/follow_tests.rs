//! Exercise the monitor queue and callback together, observing only mixed audio.
use super::{BLOCK, Control, Input, Output, Voice};
use anyhow::Result;
use rizz_core::{DeviceId, NativeInstrumentSlot, Passthrough, Rgb, Track, TrackId};
use rizz_engine::{
    forge_node::lanes::RACK_KEY, forge_score::LIVE_MIDI_KEY, mix::MusicRack, rack::macro_lanes,
};
use serde_json::json;

// At 48 kHz and 100 BPM there are exactly 30 samples per tick. The macro
// sets a nonzero oscillator base only in the half-open tick range 960..1088.
const OPEN: i64 = 28_800;
const CLOSE: i64 = 32_640;
const ON: Input = Input::NoteOn {
    sample: 0,
    channel: 0,
    pitch: 69,
    note_id: 1,
    velocity: 1.,
};

pub(in crate::controller) fn monitor(lfo_depth: f64) -> Result<(Control, Output)> {
    let fields = json!({
        (LIVE_MIDI_KEY): 1,
        (MusicRack::KEY): {
            "version":1,"name":"Monitor","instrument":true,"bypass":false,
            "labels":["A","B","C","D","Level","F","G","H"],"macros":[0,0,0,0,0,0,0,0],
            "chains":[{"name":"Forge","mute":false,"gain_db":0,"pan":0,"tone":"Silk",
                "keys":[0,127],"velocities":[1,127],"transpose":0,"swing":0,"beats":1,"stages":[]}]
        },
        (RACK_KEY): {"version":1,"mappings":[
            {"macro":5,"target":"forge.osc1.level","start":0,"end":1}
        ]},
        (macro_lanes::KEY): {"version":1,"lanes":[{"target":"rack.macro.5","points":[
            {"tick":0,"value":0,"shape":"step"},
            {"tick":960,"value":0.5,"shape":"step"},
            {"tick":1088,"value":0,"shape":"step"}
        ]}]}
    });
    let patch = json!({
        "version":1,"set":{"osc1.level":0,"osc2.level":0,"filter1.mode":"off",
            "env1.sustain":1,"lfo1.global":true,"lfo1.sync":"1/32"},
        "route":[{"slot":1,"source":"lfo1","dest":"osc1.level","depth":lfo_depth}]
    });
    let track = Track::new(TrackId::new(), "Monitor", Rgb::new(1, 2, 3))
        .with_native_instrument(Some(NativeInstrumentSlot {
            id: DeviceId::new(),
            enabled: true,
            patch_json: patch.to_string(),
        }))
        .with_passthrough(Passthrough::from_json(fields.to_string()));
    let (mut ctl, audio) = super::channel();
    ctl.install(Voice::prepare_following(&track, 48_000, BLOCK, 100.)?)?;
    ctl.inputs(&[ON])?;
    Ok((ctl, audio))
}

fn mix(audio: &mut Output, positions: &[i64], stopped_at: i64, bed: [f32; 2]) -> [Vec<f32>; 2] {
    let [mut left, mut right] = bed.map(|x| vec![x; positions.len()]);
    audio.mix_following(&mut [&mut left, &mut right], positions, stopped_at);
    assert!(left.iter().chain(&right).all(|x| x.is_finite()));
    [left, right]
}

fn peak(samples: &[f32]) -> f32 {
    samples.iter().map(|x| x.abs()).fold(0., f32::max)
}

#[test]
fn forge_live_draft_changes_one_held_key_then_restores_automation() -> Result<()> {
    let (mut ctl, mut audio) = monitor(0.)?;
    let block = |audio: &mut Output| mix(audio, &[-1; 2048], OPEN, [0.; 2]);
    assert!(peak(&block(&mut audio)[0]) > 1e-3);
    let muted = super::LiveBases::between(
        &json!({"set":{"osc1.level":0.5}}),
        &json!({"set":{"osc1.level":0.0}}),
    )
    .unwrap();
    ctl.edit(super::Edit::Forge(muted))?;
    assert_eq!(peak(&block(&mut audio)[0][1024..]), 0.);
    ctl.edit(super::Edit::Forge(Default::default()))?;
    assert!(peak(&block(&mut audio)[0][1024..]) > 1e-3);
    Ok(())
}

#[test]
fn oversized_mix_adds_to_bed_and_follows_a_mid_callback_loop() -> Result<()> {
    // Start inside the open step, wrap to its left, then cross it again at
    // frame 4320, in the *second* scratch block. There is only one attack.
    let positions: Vec<_> = (OPEN..30_000).chain(25_680..29_760).collect();
    assert!(positions.len() > BLOCK);
    let (_ctl, mut audio) = monitor(0.)?;
    let bed = [0.125, -0.25];
    let mixed = mix(&mut audio, &positions, 0, bed);

    // Compare every sample against the isolated monitor in uneven callbacks,
    // so an event replay, lost tail, or overwrite of either channel is visible.
    let (_other, mut reference) = monitor(0.)?;
    for (i, chunk) in positions.chunks(251).enumerate() {
        let dry = mix(&mut reference, chunk, 0, [0.; 2]);
        for ch in 0..2 {
            for (j, &sample) in dry[ch].iter().enumerate() {
                let frame = i * 251 + j;
                assert_eq!(mixed[ch][frame], bed[ch] + sample, "{ch}:{frame}");
            }
        }
    }
    for (channel, base) in mixed.iter().zip(bed) {
        let signal: Vec<_> = channel.iter().map(|x| x - base).collect();
        assert!(peak(&signal[..1200]) > 1e-3, "nonzero start");
        assert_eq!(peak(&signal[1800..4320]), 0., "looped below the step");
        assert!(peak(&signal[4320..]) > 1e-3, "held key after loop");
    }
    Ok(())
}

#[test]
fn stop_holds_the_supplied_sample_but_the_key_can_still_release() -> Result<()> {
    let (mut ctl, mut audio) = monitor(0.)?;
    let mut positions: Vec<_> = (CLOSE - 513..CLOSE - 1).collect();
    positions.resize(BLOCK + 513, -1);
    let held = mix(&mut audio, &positions, CLOSE - 1, [0.; 2]);
    for channel in held {
        assert!(peak(&channel[..512]) > 1e-3);
        let stopped = &channel[BLOCK..];
        assert!(stopped.iter().any(|&x| x > 1e-3), "advanced past stop");
        assert!(stopped.iter().any(|&x| x < -1e-3), "frozen oscillator");
    }

    // Move the stopped cursor one sample, then back, without retriggering.
    let muted = mix(&mut audio, &[-1; 1024], CLOSE, [0.; 2]);
    assert_eq!(peak(&muted[0][512..]), 0.);
    let reopened = mix(&mut audio, &[-1; 1024], CLOSE - 1, [0.; 2]);
    assert!(peak(&reopened[0][512..]) > 1e-3);
    ctl.inputs(&[Input::AllNotesOff { sample: 0 }])?;
    let tail = mix(&mut audio, &vec![-1; 12_000], CLOSE - 1, [0.; 2]);
    assert!(peak(&tail[0][..256]) > 1e-3, "release tail");
    assert_eq!(peak(&tail[0][11_000..]), 0., "envelope finished");
    Ok(())
}

#[test]
fn stopped_transport_lfo_keeps_modulating_a_held_note() -> Result<()> {
    let (_ctl, mut audio) = monitor(0.45)?;
    // A synced 1/32 takes 3600 frames. After attack, each cycle should
    // contain a deep trough and a crest regardless of the starting phase.
    let [left, _] = mix(&mut audio, &vec![-1; 8400], OPEN, [0.; 2]);
    for cycle in left[1200..].as_chunks::<3600>().0 {
        let quiet = cycle
            .as_chunks::<240>()
            .0
            .iter()
            .map(|chunk| peak(chunk))
            .fold(f32::INFINITY, f32::min);
        assert!(quiet > 1e-4 && peak(cycle) > 3. * quiet, "stalled LFO");
    }
    Ok(())
}

#[test]
fn cancellation_clears_held_and_queued_keys_and_allows_a_new_attack() -> Result<()> {
    let (mut ctl, mut audio) = monitor(0.)?;
    let positions = [-1; 1024];
    let play = |audio: &mut Output| mix(audio, &positions, OPEN, [0.; 2]);
    assert!(peak(&play(&mut audio)[0]) > 1e-3);
    ctl.inputs(&[ON])?;
    ctl.silence();
    for channel in play(&mut audio) {
        // The emergency fade may occupy the first millisecond at 48 kHz.
        assert_eq!(peak(&channel[48..]), 0.);
    }
    ctl.inputs(&[ON])?;
    assert!(peak(&play(&mut audio)[0]) > 1e-3);
    Ok(())
}
