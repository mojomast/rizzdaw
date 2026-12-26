//! Cross the device callback with clipless direct instruments. Only the
//! queued attack can produce sound, even while the transport is playing.
use super::super::monitor::{self, Input, Voice};
use super::*;
use rizz_core::{
    BuiltinKind, DeviceId, DeviceKind, DeviceSlot, NativeInstrumentSlot, ParamValues, Passthrough,
    ProjectId, ProjectMeta, Rgb, TempoBpm, Track,
};
use rizz_engine::forge_score::LIVE_MIDI_KEY;
use serde_json::json;

const FRAMES: usize = 2048;

mod retire;

#[test]
fn meter_window_retains_short_overs_on_each_channel_only_until_the_next_drain() {
    let mut window = MeterWindow::default();
    let master = MeterTarget::Master;
    let track = MeterTarget::Track(TrackId::new());
    let frame = |target, peak_l, peak_r| MeterFrame {
        target,
        peak_l,
        peak_r,
        rms_l: peak_l / 2.,
        rms_r: peak_r / 2.,
    };
    window.drain(
        [
            frame(master, 1.25, 0.),
            frame(track, 0.25, 0.75),
            frame(master, 0., 1.125),
            frame(master, 0., 0.),
        ]
        .into_iter(),
    );
    assert_eq!(window.frames[&track], frame(track, 0.25, 0.75));
    assert_eq!(
        window.frames[&master],
        MeterFrame {
            peak_l: 1.25,
            peak_r: 1.125,
            ..frame(master, 0., 0.)
        }
    );
    window.drain(std::iter::empty());
    assert_eq!(window.serial, 1);
    assert_eq!(window.frames[&master].peak_l, 1.25);
    window.drain(std::iter::once(frame(master, 0., 0.)));
    assert_eq!(window.serial, 2);
    assert_eq!(window.frames[&master], frame(master, 0., 0.));
    assert!(!window.frames.contains_key(&track));
}
const ON: Input = Input::NoteOn {
    sample: 0,
    channel: 0,
    pitch: 69,
    note_id: 1,
    velocity: 1.,
};

fn direct(owner: TrackId, slot: DeviceId) -> Track {
    Track::new(owner, "Direct", Rgb::new(1, 2, 3))
        .with_native_instrument(Some(NativeInstrumentSlot {
            id: slot,
            enabled: true,
            patch_json: json!({"version":1,"set":{
                "osc1.level":0.5,"osc1.random":0,"osc2.level":0,
                "filter1.mode":"off","env1.sustain":1
            }})
            .to_string(),
        }))
        .with_passthrough(Passthrough::from_json(
            json!({(LIVE_MIDI_KEY):1}).to_string(),
        ))
}

struct Studio {
    renderer: Renderer,
    control: monitor::Control,
    handle: EngineHandle,
    _retired: RetireQueue,
    doc: Document,
    plan: Arc<RenderPlan>,
}

impl Studio {
    fn new(track: &Track, playing: bool) -> Result<Self> {
        Self::with_master(track, playing, rizz_core::MasterBus::new())
    }

    fn with_master(track: &Track, playing: bool, master: rizz_core::MasterBus) -> Result<Self> {
        assert!(rizz_engine::alloc_guard::is_installed());
        let (control, monitor) = monitor::channel();
        let (prepared, rx) = mpsc::channel();
        let mut renderer = Renderer {
            engine: None,
            cue: None,
            positions: Vec::new(),
            monitor,
            prepared,
            head: Arc::default(),
        };
        renderer.prepare(48_000, FRAMES);
        let (config, mut handle, retired) = rx.try_recv()??;
        let doc = Document::new(ProjectMeta::new(
            ProjectId::new(),
            "Wet",
            "2026-01-01T00:00:00Z",
            "1",
        ))
        .with_tempo(TempoBpm::new(120.)?)
        .with_master(Arc::new(master))
        .with_track(Arc::new(track.clone()));
        let plan = compile(
            &doc,
            &MediaCacheProvider::new(Arc::new(MediaCache::new())),
            &DspProcessorFactory::new(),
            &NoPlugins,
            config,
        )
        .map_err(|r| anyhow!("test plan: {:?}", r.errors))?;
        let plan = Arc::new(plan);
        handle.submit_plan(plan.clone())?;
        if playing {
            handle.transport(TransportCmd::Play)?;
        }
        let mut studio = Self {
            renderer,
            control,
            handle,
            _retired: retired,
            doc,
            plan,
        };
        studio.attack(track)?;
        Ok(studio)
    }

    fn attack(&mut self, track: &Track) -> Result<()> {
        let slot = track.native_instrument().unwrap();
        self.control.install_track(
            Voice::prepare_following(track, 48_000, 4096, 120.)?,
            track.id(),
            slot.id,
        )?;
        self.control.inputs(&[ON])
    }

    fn replace(&mut self, track: Option<Track>) -> Result<()> {
        self.doc = self
            .doc
            .clone()
            .with_tracks(track.into_iter().map(Arc::new).collect());
        let plan = recompile(
            &self.doc,
            &MediaCacheProvider::new(Arc::new(MediaCache::new())),
            &DspProcessorFactory::new(),
            &NoPlugins,
            self.renderer.engine.as_ref().unwrap().config(),
            &self.plan,
        )
        .map_err(|r| anyhow!("replacement plan: {:?}", r.errors))?;
        self.plan = Arc::new(plan);
        self.handle.submit_plan(self.plan.clone())?;
        Ok(())
    }

    fn block(&mut self) -> [Vec<f32>; 2] {
        let mut left = vec![f32::NAN; FRAMES];
        let mut right = left.clone();
        rizz_engine::alloc_guard::assert_no_alloc(|| {
            self.renderer.process(&mut [&mut left, &mut right], FRAMES);
        });
        assert!(!self.renderer.engine.as_ref().unwrap().is_faulted());
        assert!(left.iter().chain(&right).all(|s| s.is_finite()));
        [left, right]
    }
}

#[test]
fn rate_replacement_without_a_plan_silences_held_and_queued_dry_preview() -> Result<()> {
    let track = direct(TrackId::new(), DeviceId::new());
    let mut studio = Studio::new(&track, false)?;
    studio.control.silence();
    studio.block();
    let patch = &track.native_instrument().unwrap().patch_json;
    studio
        .control
        .install(Voice::prepare(patch, 48_000, monitor::BLOCK)?)?;
    studio.control.inputs(&[ON])?;
    assert!(studio.block()[0].iter().any(|x| x.abs() > 1e-3));

    // Same-rate negotiation and seek must preserve a live keyboard. A new
    // engine, however, has no plan until its owner submits one.
    studio.renderer.prepare(48_000, FRAMES * 2);
    studio
        .handle
        .transport(TransportCmd::Seek(rizz_core::Ticks(960)))?;
    assert!(studio.block()[0].iter().any(|x| x.abs() > 1e-3));
    studio.control.inputs(&[Input::NoteOn {
        sample: 0,
        channel: 0,
        pitch: 72,
        note_id: 2,
        velocity: 1.,
    }])?;
    let (tx, rx) = mpsc::channel();
    studio.renderer.prepared = tx;
    studio.renderer.prepare(44_100, FRAMES);
    let (config, mut handle, _retired) = rx.try_recv()??;
    assert!(
        studio
            .renderer
            .engine
            .as_ref()
            .unwrap()
            .active_plan()
            .is_none()
    );
    assert!(studio.block().iter().flatten().all(|&x| x == 0.));

    let plan = compile(
        &studio.doc,
        &MediaCacheProvider::new(Arc::new(MediaCache::new())),
        &DspProcessorFactory::new(),
        &NoPlugins,
        config,
    )
    .map_err(|r| anyhow!("replacement plan: {:?}", r.errors))?;
    handle.submit_plan(Arc::new(plan))?;
    assert!(studio.block().iter().flatten().all(|&x| x == 0.));
    studio
        .control
        .install(Voice::prepare(patch, 44_100, monitor::BLOCK)?)?;
    studio.control.inputs(&[ON])?;
    assert!(studio.block()[0].iter().any(|x| x.abs() > 1e-3));
    Ok(())
}

#[test]
fn idle_monitor_interruptions_revoke_active_and_in_flight_selection_cues() -> Result<()> {
    use crate::controller::export::selection::player;
    let track = direct(TrackId::new(), DeviceId::new());
    let mut studio = Studio::new(&track, false)?;
    studio.control.silence();
    studio.block();
    let (mut sender, bridge) = player::bridge();
    studio.renderer.cue = Some(bridge);
    let pcm = || [vec![0.25; FRAMES * 2], vec![-0.5; FRAMES * 2]];
    for interruption in 0..3 {
        for in_flight in [false, true] {
            let ticket = sender.probe(studio.plan.generation(), 48_000);
            let late = if in_flight {
                Some(ticket)
            } else {
                assert!(sender.finish_probe(ticket, pcm()));
                assert_eq!(studio.block()[0][0], 0.25);
                assert!(!sender.returned());
                None
            };
            match interruption {
                0 => studio.control.silence(),
                1 => studio.control.install(Voice::prepare(
                    &track.native_instrument().unwrap().patch_json,
                    48_000,
                    monitor::BLOCK,
                )?)?,
                _ => studio
                    .handle
                    .transport(TransportCmd::Seek(rizz_core::Ticks(0)))?,
            }
            assert!(studio.block().iter().flatten().all(|&x| x == 0.));
            if let Some(late) = late {
                assert!(!sender.finish_probe(late, pcm()));
            } else {
                assert!(sender.returned());
            }
            assert!(studio.block().iter().flatten().all(|&x| x == 0.));
        }
    }
    Ok(())
}

// Three fully wet two-beat delays at 120 BPM. No dry sound reaches the
// master, so a fresh key cannot explain any output in its first 3 seconds.
fn delayed_master() -> rizz_core::MasterBus {
    delay_chain(3)
}

fn delay_chain(count: usize) -> rizz_core::MasterBus {
    rizz_core::MasterBus::new().with_devices(
        (0..count)
            .map(|_| {
                Arc::new(
                    DeviceSlot::new(DeviceId::new(), DeviceKind::Builtin(BuiltinKind::Delay))
                        .with_params(
                            ParamValues::new()
                                .with("sync", 1.)
                                .with("division", 7.)
                                .with("mix", 100.)
                                .with("feedback", 0.),
                        ),
                )
            })
            .collect(),
    )
}

#[test]
fn selected_mix_cue_bridge_preserves_transport_and_delayed_monitor_priority() -> Result<()> {
    use crate::controller::export::selection::player;
    use rizz_engine::alloc_guard;
    assert!(alloc_guard::is_installed());
    let track = direct(TrackId::new(), DeviceId::new());
    let mut studio = Studio::with_master(&track, false, delayed_master())?;
    studio.control.silence();
    // Consume the initial installation before any preview is requested.
    studio.block();
    let (mut sender, bridge) = player::bridge();
    studio.renderer.cue = Some(bridge);
    let queue = |sender: &mut player::Sender, s: &Studio| {
        let request = sender.probe(
            s.plan.generation(),
            s.renderer.engine.as_ref().unwrap().config().sample_rate,
        );
        assert!(sender.finish_probe(request, [vec![0.125; FRAMES + 1], vec![-0.25; FRAMES + 1]]));
    };
    let process = |s: &mut Studio| {
        let mut block = [[0.; FRAMES]; 2];
        let [l, r] = &mut block;
        alloc_guard::assert_no_alloc(|| s.renderer.process(&mut [l, r], FRAMES));
        assert!(!s.renderer.engine.as_ref().unwrap().is_faulted());
        block
    };
    let silent = |out: &[[f32; FRAMES]; 2]| out.iter().flatten().all(|&x| x == 0.);
    queue(&mut sender, &studio);
    let [l, r] = process(&mut studio);
    assert_eq!((l[0], r[FRAMES - 1]), (0.125, -0.25));
    assert!(!sender.returned());
    let [l, r] = process(&mut studio);
    assert_eq!((l[0], r[0]), (0.125, -0.25));
    assert!(l[1..].iter().chain(&r[1..]).all(|&x| x == 0.));
    assert!(sender.returned());
    for edit in [false, true] {
        let late = sender.probe(studio.plan.generation(), 48_000);
        if edit {
            sender.edit();
        } else {
            studio.renderer.driver_changed();
        }
        assert!(!sender.finish_probe(late, [vec![0.5], vec![-0.5]]));
        assert!(silent(&process(&mut studio)));
        assert!(!sender.returned());
    }
    for change in 0..4 {
        queue(&mut sender, &studio);
        match change {
            0 => studio.renderer.driver_changed(),
            1 => studio.renderer.prepare(48_000, FRAMES + 1),
            2 => sender.edit(),
            _ => studio.replace(Some(track.clone()))?,
        }
        assert!(silent(&process(&mut studio)));
        assert!(sender.returned());
    }
    studio.handle.transport(TransportCmd::Play)?;
    assert!(silent(&process(&mut studio)));
    queue(&mut sender, &studio);
    studio.handle.transport(TransportCmd::Stop)?;
    assert!(silent(&process(&mut studio)));
    assert!(sender.returned());
    assert!(!studio.renderer.engine.as_ref().unwrap().is_playing());
    assert_eq!(
        studio
            .renderer
            .positions
            .iter()
            .take(FRAMES)
            .filter(|&&p| p >= 0)
            .count(),
        240
    );
    // The first three seconds of a fully wet monitor are silent. Keep
    // ownership through the gap and compare against an independent run.
    let mut reference = Studio::with_master(&track, false, delayed_master())?;
    studio.attack(&track)?;
    for s in [&mut studio, &mut reference] {
        s.renderer.monitor.trial_return_frames = Some(192_000);
    }
    let mut heard = false;
    for i in 0..72 {
        if i == 1 {
            for s in [&mut studio, &mut reference] {
                s.control.inputs(&[Input::Panic { sample: 0 }])?;
            }
        }
        let challenge = matches!(i, 0 | 24 | 70);
        if challenge {
            queue(&mut sender, &studio);
        }
        let output = process(&mut studio);
        let expected = reference.block();
        for (a, b) in output.iter().zip(&expected) {
            assert_eq!(a.as_slice(), b.as_slice());
        }
        assert_eq!(challenge, sender.returned());
        if i < 70 {
            assert!(silent(&output));
        }
        heard |= !silent(&output);
    }
    assert!(heard);
    // A single fully wet delay fits inside the ordinary monitor budget.
    // Challenge the very callback containing the return, not just the gap.
    let mut normal = Studio::with_master(&track, false, delay_chain(1))?;
    let mut reference = Studio::with_master(&track, false, delay_chain(1))?;
    let (mut sender, bridge) = player::bridge();
    normal.renderer.cue = Some(bridge);
    for i in 0..52 {
        if i == 1 {
            for s in [&mut normal, &mut reference] {
                s.control.inputs(&[Input::Panic { sample: 0 }])?;
            }
        }
        if i == 23 {
            queue(&mut sender, &normal);
        }
        let output = process(&mut normal);
        let expected = reference.block();
        for (a, b) in output.iter().zip(&expected) {
            assert_eq!(a.as_slice(), b.as_slice());
        }
        if i == 23 {
            // Frame 48,000 is 896 frames into this callback.
            assert!(expected.iter().all(|ch| ch[..896].iter().all(|&v| v == 0.)));
            assert!(
                expected
                    .iter()
                    .any(|ch| ch[896..].iter().any(|v| v.abs() > 1e-5))
            );
            assert!(sender.returned());
        }
    }
    queue(&mut sender, &normal);
    let [left, right] = process(&mut normal);
    assert_eq!((left[0], right[0]), (0.125, -0.25));
    process(&mut normal);
    assert!(sender.returned());
    Ok(())
}

#[test]
#[ignore = "serialized release: real Studio callback and six independent master chains"]
fn stopped_return_ownership_across_wheel_focus_and_fresh_attack() -> Result<()> {
    let track = direct(TrackId::new(), DeviceId::new());
    let mut rolling = Studio::with_master(&track, true, delayed_master())?;
    let mut normal = Studio::with_master(&track, false, delayed_master())?;
    let mut extended = Studio::with_master(&track, false, delayed_master())?;
    let mut rebound = Studio::with_master(&track, false, delayed_master())?;
    let mut fresh = Studio::with_master(&track, false, delayed_master())?;
    let mut held = Studio::with_master(&track, false, delayed_master())?;
    extended.renderer.monitor.trial_return_frames = Some(192_000);
    // A true fresh attack has no history. Cancel the initial queued key
    // before the first callback to create the negative control.
    fresh.control.silence();
    const LOSS: usize = 12;
    const REBIND: usize = 68;
    const RETURN: usize = 144_000;
    const FRESH: usize = REBIND * FRAMES + RETURN;
    let mut first = [None; 6];
    let mut peaks = [0f32; 6];
    let mut prior = [0f32; 2];
    for block in 0..142 {
        if block == 1 {
            for s in [&mut rolling, &mut normal, &mut extended, &mut rebound] {
                s.control.inputs(&[Input::Panic { sample: 0 }])?;
            }
        }
        if block == LOSS {
            // This voice is still held. A queued attack just before the
            // focus change must not survive the independent cancellation.
            held.control.inputs(&[ON])?;
            held.control.silence();
        }
        if block == REBIND {
            // Identical new monitor and key, but only one master contains
            // pending audio from the cancelled epoch.
            rebound.attack(&track)?;
            fresh.attack(&track)?;
            held.attack(&track)?;
        }
        if block >= 2 {
            normal.control.inputs(&[Input::Wheel {
                sample: 0,
                value: 0.5,
            }])?;
        }
        let planes = [
            rolling.block(),
            normal.block(),
            extended.block(),
            rebound.block(),
            fresh.block(),
            held.block(),
        ];
        for (i, stereo) in planes.iter().enumerate() {
            for (j, (&l, &r)) in stereo[0].iter().zip(&stereo[1]).enumerate() {
                let level = l.abs().max(r.abs());
                if level > 1e-6 {
                    first[i].get_or_insert(block * FRAMES + j);
                }
                peaks[i] = peaks[i].max(level);
            }
        }
        for ch in 0..2 {
            assert_eq!(
                planes[0][ch], planes[2][ch],
                "rolling vs extended at {block}:{ch}"
            );
            for (j, &sample) in planes[5][ch].iter().enumerate() {
                let at = block * FRAMES + j;
                if (RETURN + 2 * FRAMES..RETURN + LOSS * FRAMES).contains(&at) {
                    prior[0] = prior[0].max(sample.abs());
                    prior[1] = prior[1].max(planes[3][ch][j].abs());
                }
                // Allow a full block for the 1 ms panic ramp and three
                // low-pass filters to settle. A stale retrigger cannot hide
                // behind a working new key at the end of the observation.
                if at >= RETURN + (LOSS + 1) * FRAMES {
                    assert_eq!(sample, planes[4][ch][j], "held rebind {at}:{ch}");
                    assert_eq!(planes[3][ch][j], planes[4][ch][j], "panic rebind {at}:{ch}");
                }
            }
        }
    }
    eprintln!(
        "rolling/current/extended/rebound/fresh/held: first={first:?} peak={peaks:?} old held vs panic={prior:?}"
    );
    assert!(matches!(first[0], Some(144_000..=146_047)) && peaks[0] > 1e-3);
    assert_eq!(first[1], None, "wheel must not refresh the gate");
    assert_eq!(first[2], first[0]);
    // Diagnostic, not an acceptance criterion: the old master can become
    // audible when a new voice opens the shared gate. Keep the extended
    // trial test-only until a fix can make rebound match fresh.
    assert_eq!(first[3], first[0]);
    assert_eq!(first[5], first[0]);
    assert!(prior[0] > 1e-3 && prior[1] < 1e-6);
    assert!(first[4].is_some_and(|t| (FRESH..FRESH + FRAMES).contains(&t)));
    assert!(peaks[4] > 1e-3);
    Ok(())
}

// Compare every settled sample against a simultaneous, unmuted renderer
// without inserts. Allow 20 ms (960 frames) for mixer smoothing at 48 kHz.
fn compare(wet: &mut Studio, reference: &mut Studio, gains: [f32; 2]) {
    let actual = wet.block();
    let expected = reference.block();
    for (ch, gain) in gains.into_iter().enumerate() {
        assert!(expected[ch][960..].iter().any(|x| x.abs() > 1e-3));
        for (i, (&sample, &source)) in actual[ch].iter().zip(&expected[ch]).enumerate().skip(960) {
            let target = source * gain;
            assert!(
                (sample - target).abs() < 1e-6,
                "{ch}:{i}: {sample} vs {target}"
            );
        }
    }
}

#[test]
fn renderer_routes_one_held_attack_through_insert_pan_gain_and_mute() -> Result<()> {
    for playing in [false, true] {
        let track = direct(TrackId::new(), DeviceId::new());
        let mut reference = Studio::new(&track, playing)?;
        let insert = DeviceSlot::new(DeviceId::new(), DeviceKind::Builtin(BuiltinKind::GainPan))
            .with_params(ParamValues::new().with("phase_invert_l", 1.));
        let track = track.with_devices(vec![Arc::new(insert)]);
        let mut wet = Studio::new(&track, playing)?;

        // Gain/Pan adds its own constant-power centre and inverts L. A dry
        // monitor mixed after the graph would spoil the polarity and ratios.
        let centre = std::f32::consts::FRAC_1_SQRT_2;
        compare(&mut wet, &mut reference, [-centre, centre]);
        assert_eq!(wet.handle.status().snapshot().playing, playing);
        let mix = wet.plan.track_mix_params(track.id()).unwrap().clone();
        mix.set(MIX_PAN_SLOT, -1.);
        compare(&mut wet, &mut reference, [-1., 0.]);
        mix.set(MIX_VOLUME_SLOT, -20.);
        compare(&mut wet, &mut reference, [-0.1, 0.]);
        mix.set(MIX_PAN_SLOT, 1.);
        compare(&mut wet, &mut reference, [0., 0.1]);
        // Rebuild at the document's original centre and unity settings.
        // Muting should suppress the signal without killing the held key.
        wet.replace(Some(track.clone().with_mute(true)))?;
        compare(&mut wet, &mut reference, [0., 0.]);
        wet.replace(Some(track))?;
        compare(&mut wet, &mut reference, [-centre, centre]);
    }
    Ok(())
}

#[test]
fn renderer_does_not_redirect_held_or_queued_input_after_a_plan_swap() -> Result<()> {
    let owner = TrackId::new();
    let slot = DeviceId::new();
    let track = direct(owner, slot);
    for playing in [false, true] {
        for replacement in [
            None,
            Some(direct(owner, DeviceId::new())),
            Some(direct(TrackId::new(), slot)),
        ] {
            let mut studio = Studio::new(&track, playing)?;
            assert!(studio.block()[0].iter().any(|s| s.abs() > 1e-3));
            studio.control.inputs(&[Input::NoteOn {
                sample: 0,
                channel: 0,
                pitch: 72,
                note_id: 2,
                velocity: 1.,
            }])?;
            studio.replace(replacement.clone())?;
            // No clips, sends or effect tails: neither a stale binding nor
            // a dry fallback may reach even the first frame of the new plan.
            assert!(studio.block().iter().flatten().all(|&s| s == 0.));
            let next = match replacement {
                Some(next) => next,
                None => {
                    // Undoing deletion must not replay either old attack.
                    studio.replace(Some(track.clone()))?;
                    assert!(studio.block().iter().flatten().all(|&s| s == 0.));
                    track.clone()
                }
            };
            studio.attack(&next)?;
            assert!(studio.block()[0].iter().any(|s| s.abs() > 1e-3));
        }
    }
    Ok(())
}
