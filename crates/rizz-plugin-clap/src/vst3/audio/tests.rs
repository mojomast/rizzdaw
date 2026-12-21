//! Exercise the actual COM boundary with a synchronous processor double.

use super::*;
use rizz_plugin::layout::{Inventory, Kind, Policy, Port, Precision, Role};
use vst3::Steinberg::Vst::{IParamValueQueueTrait, IParameterChangesTrait, ProcessSetup};

#[derive(Default)]
struct Probe {
    starts: Cell<u32>,
    stops: Cell<u32>,
    calls: Cell<u32>,
    start_result: Cell<tresult>,
    result: Cell<tresult>,
    gain: Cell<f32>,
    voice: Cell<(i32, i16, f32)>,
    channel: Cell<i16>,
    events: Cell<i32>,
    buses: Cell<(i32, i32)>,
    context: Cell<Option<vst3::Steinberg::Vst::ProcessContext>>,
    last_ppq: Cell<f64>,
    remap_at_start: Option<Arc<Controls>>,
    remap_in_process: Option<Arc<Controls>>,
}

impl Class for Probe {
    type Interfaces = (IAudioProcessor,);
}

impl Probe {
    fn load() -> ComWrapper<Self> {
        ComWrapper::new(Self::default())
    }
}

fn checkout(probe: &ComWrapper<Probe>, controls: &Arc<Controls>, instrument: bool) -> VstProcessor {
    let processor = probe.as_com_ref::<IAudioProcessor>().unwrap();
    probe.buses.set((i32::from(!instrument), 1));
    let inventory = Inventory::capture(
        i64::from(!instrument),
        1,
        instrument,
        Precision::F32,
        |_, _| {
            Ok::<_, ()>(Port {
                channels: 2,
                role: Role::Main,
                id: None,
                default_active: true,
            })
        },
    )
    .unwrap();
    let kind = if instrument {
        Kind::Instrument
    } else {
        Kind::Effect
    };
    let plan = inventory.plan(kind, Policy::Strict, 4).unwrap();
    VstProcessor::new(processor.as_ptr(), controls.clone(), Tables::new(&plan, 4))
}

#[test]
fn production_tables_cover_every_physical_slot_and_reset_between_chunks() {
    for (instrument, counts) in [(false, (32, 32)), (true, (0, 32)), (true, (32, 32))] {
        let probe = Probe::load();
        probe.buses.set(counts);
        probe.gain.set(0.5);
        let controls = Controls::new(&[]);
        let processor = probe.as_com_ref::<IAudioProcessor>().unwrap();
        let tables = Tables::production([counts.0 as usize, counts.1 as usize], instrument, 4);
        let mut p = VstProcessor::new(processor.as_ptr(), controls.clone(), tables);
        let (mut l, mut r) = ([0.; 9], [0.; 9]);
        if instrument {
            let mut notes = InstrumentEvents::with_capacity(1);
            notes.note(0, 1, 60, 127);
            p.play(&mut l, &mut r, &notes, None);
            assert_eq!(r, [0.5; 9]);
        } else {
            p.process(&[&[1.; 9], &[-1.; 9]], &mut [&mut l, &mut r], 9, &[]);
            assert_eq!(r, [-0.5; 9]);
        }
        assert_eq!(l, [0.5; 9]);
        assert_eq!(probe.calls.get(), 3);
        assert!(!controls.failed());
    }
}

#[test]
fn suspension_preserves_pending_edits_and_skips_native_processing() {
    let probe = Probe::load();
    let controls = Controls::new(&[10]);
    let mut p = checkout(&probe, &controls, false);
    let mut out = [1.; 9];
    p.process(&[], &mut [&mut out], 1, &[]);
    controls.set(10, 1.).unwrap();
    controls.suspend(true);
    p.process(&[&[1.; 9]], &mut [&mut out], 9, &[]);
    assert_eq!(out, [0.; 9]);
    assert_eq!(probe.calls.get(), 1);
    assert!(controls.pending());
    drop(p);
    controls.suspend(false);
    let mut p = checkout(&probe, &controls, false);
    p.process(&[&[1.; 9]], &mut [&mut out], 9, &[]);
    assert_eq!(out, [1.; 9]);
    assert!(!controls.pending());
}

#[test]
fn complete_tables_restore_every_pointer_and_silence_flag() {
    let inventory = Inventory::capture(1, 3, true, Precision::F32, |dir, index| {
        let main = dir == Direction::Output && index == 0;
        Ok::<_, ()>(Port {
            channels: if main {
                2
            } else if index == 2 {
                64
            } else {
                1
            },
            role: if main { Role::Main } else { Role::Auxiliary },
            id: None,
            default_active: true,
        })
    })
    .unwrap();
    let plan = inventory
        .plan(Kind::Instrument, Policy::Deactivate, 4)
        .unwrap();
    let mut tables = Tables::new(&plan, 4);
    let mut samples = [vec![0.; 4], vec![0.; 4]];
    let active = samples.each_mut().map(Vec::as_mut_ptr);
    let mut addresses = Vec::new();
    for pass in 0..2 {
        let ins = tables.inputs.bind(&mut [vec![], vec![]]);
        let outs = tables.outputs.bind(&mut samples);
        let mut pointers = vec![];
        for (table, i, width, mask) in [
            (ins, 0, 1, 1),
            (outs, 0, 2, 0),
            (outs, 1, 1, 1),
            (outs, 2, 64, u64::MAX),
        ] {
            assert!(!table.is_null());
            // SAFETY: the negotiated tables above have one input and three
            // outputs and remain borrowed synchronously like process().
            unsafe {
                let bus = &mut *table.add(i);
                assert_eq!((bus.numChannels, bus.silenceFlags), (width, mask));
                let channels = bus.__field0.channelBuffers32;
                assert!(!channels.is_null());
                pointers.push((table, channels));
                for ch in 0..width as usize {
                    let ptr = channels.add(ch);
                    assert_eq!(*ptr, if mask == 0 { active[ch] } else { null_mut() });
                    *ptr = if mask == 0 { null_mut() } else { active[0] };
                }
                bus.silenceFlags = !mask;
                bus.numChannels = 0;
                bus.__field0.channelBuffers32 = null_mut();
            }
        }
        if pass == 0 {
            addresses = pointers;
        } else {
            assert_eq!(pointers, addresses);
        }
    }
}

impl IAudioProcessorTrait for Probe {
    unsafe fn setProcessing(&self, state: u8) -> tresult {
        let counter = if state == 1 {
            if let Some(controls) = &self.remap_at_start {
                controls.invalidate_parameters();
            }
            &self.starts
        } else {
            &self.stops
        };
        counter.set(counter.get() + 1);
        self.start_result.get()
    }

    unsafe fn process(&self, data: *mut ProcessData) -> tresult {
        self.calls.set(self.calls.get() + 1);
        // SAFETY: this double borrows the host's ProcessData only during
        // process and uses the negotiated channel counts and block size.
        unsafe {
            let d = &*data;
            self.context.set(d.processContext.as_ref().copied());
            let (ins, outs) = self.buses.get();
            if d.numOutputs != outs
                || d.numInputs != ins
                || d.outputs.is_null()
                || d.inputs.is_null() != (ins == 0)
                || !(1..=4).contains(&d.numSamples)
                || d.symbolicSampleSize != 0
            {
                return kResultFalse;
            }
            // CR-006: inactive buses include *all* instrument inputs.
            let instrument = !d.inputEvents.is_null();
            for (table, count, first_inactive) in [
                (d.outputs, d.numOutputs, 1),
                (d.inputs, d.numInputs, i32::from(!instrument)),
            ] {
                for i in first_inactive..count {
                    let entry = &mut *table.add(i as usize);
                    if entry.numChannels != 0
                        || !entry.__field0.channelBuffers32.is_null()
                        || entry.silenceFlags != 0
                    {
                        return kResultFalse;
                    }
                    entry.numChannels = 1;
                    entry.silenceFlags = 1;
                    entry.__field0.channelBuffers32 = std::ptr::dangling_mut();
                }
            }
            let mut gain = [self.gain.get(); 4];
            let Some(params) = ComRef::from_raw(d.inputParameterChanges) else {
                return kResultFalse;
            };
            let Some(feedback) = ComRef::from_raw(d.outputParameterChanges) else {
                return kResultFalse;
            };
            for i in 0..params.getParameterCount() {
                let Some(queue) = ComRef::from_raw(params.getParameterData(i)) else {
                    return kResultFalse;
                };
                let id = queue.getParameterId();
                let mut index = 0;
                let Some(reply) = ComRef::from_raw(feedback.addParameterData(&id, &mut index))
                else {
                    return kResultFalse;
                };
                for j in 0..queue.getPointCount() {
                    let (mut at, mut value) = (0, 0.0);
                    if queue.getPoint(j, &mut at, &mut value) != kResultOk
                        || !(0..d.numSamples).contains(&at)
                        || reply.addPoint(at, value, &mut index) != kResultOk
                        || index != j
                    {
                        return kResultFalse;
                    }
                    if id == 10 {
                        gain[at as usize..].fill(value as f32);
                        self.gain.set(value as f32);
                    }
                }
            }
            let mut signal = [self.voice.get().2; 4];
            if let Some(notes) = ComRef::from_raw(d.inputEvents) {
                if ins == 0 && (d.numInputs != 0 || !d.inputs.is_null()) {
                    return kResultFalse;
                }
                self.events.set(self.events.get() + notes.getEventCount());
                for i in 0..notes.getEventCount() {
                    let mut event = std::mem::zeroed::<Event>();
                    if notes.getEvent(i, &mut event) != kResultOk
                        || !(0..d.numSamples).contains(&event.sampleOffset)
                        || event.busIndex != 0
                    {
                        return kResultFalse;
                    }
                    self.last_ppq.set(event.ppqPosition);
                    if event.r#type == kNoteOnEvent as u16 {
                        let note = event.__field0.noteOn;
                        self.voice.set((note.noteId, note.pitch, note.velocity));
                        self.channel.set(note.channel);
                    } else if event.r#type == kNoteOffEvent as u16 {
                        let note = event.__field0.noteOff;
                        self.channel.set(note.channel);
                        let (id, key, _) = self.voice.get();
                        if (note.noteId, note.pitch) == (id, key) {
                            self.voice.set((id, key, 0.0));
                        }
                    }
                    signal[event.sampleOffset as usize..].fill(self.voice.get().2);
                }
            } else if d.numInputs < 1 || d.inputs.is_null() {
                return kResultFalse;
            }
            for ch in 0..2 {
                let out = *(*d.outputs).__field0.channelBuffers32.add(ch);
                for i in 0..d.numSamples as usize {
                    let src = if instrument {
                        signal[i]
                    } else {
                        let input = *(*d.inputs).__field0.channelBuffers32.add(ch);
                        *input.add(i)
                    };
                    *out.add(i) = src * gain[i];
                }
            }
        }
        if let Some(controls) = &self.remap_in_process {
            controls.invalidate_parameters();
        }
        self.result.get()
    }

    unsafe fn setBusArrangements(&self, _: *mut u64, _: i32, _: *mut u64, _: i32) -> tresult {
        kNotImplemented
    }
    unsafe fn getBusArrangement(&self, _: i32, _: i32, _: *mut u64) -> tresult {
        kNotImplemented
    }
    unsafe fn canProcessSampleSize(&self, _: i32) -> tresult {
        kNotImplemented
    }
    unsafe fn getLatencySamples(&self) -> u32 {
        0
    }
    unsafe fn setupProcessing(&self, _: *mut ProcessSetup) -> tresult {
        kNotImplemented
    }
    unsafe fn getTailSamples(&self) -> u32 {
        0
    }
}

#[test]
fn stereo_gain_chunk_offsets_normalized_feedback_and_lifetime() {
    let probe = Probe::load();
    probe.start_result.set(kNotImplemented);
    let controls = Controls::new(&[20, 10, 10]);
    controls.set(10, 0.5).unwrap();
    assert!(controls.set(30, 0.1).is_err());
    assert!(controls.set(10, f64::NAN).is_err());
    assert!(controls.set(10, 1.1).is_err());
    let mut p = checkout(&probe, &controls, false);
    let (mut l, mut r) = ([0.; 9], [0.; 9]);
    let params = [
        (1, 20, 0.125),
        (2, 10, 0.75),
        (2, 10, 0.25),
        (4, 10, 1.),
        (7, 10, 0.0),
    ]
    .map(|(sample_offset, param_id, value)| ParamEvent {
        sample_offset,
        param_id,
        value,
    });
    assert!(controls.pending());
    assert_eq!(probe.starts.get(), 0);
    p.process(&[&[1.; 9], &[-0.5; 9]], &mut [&mut l, &mut r], 9, &params);
    assert!(probe.context.get().is_none()); // unsynchronized core API
    assert_eq!(l, [0.5, 0.5, 0.25, 0.25, 1., 1., 1., 0., 0.]);
    assert_eq!(r, l.map(|x| x * -0.5));
    assert!(!controls.pending());
    use PluginParamChange::Value;
    // The echoing probe also reports the no-change predecessor points required
    // by the VST3 jump encoding.
    assert_eq!(
        controls.take_changes(),
        [
            Value(10, 0.5),
            Value(10, 0.5),
            Value(10, 0.25),
            Value(20, 0.125),
            Value(10, 1.),
            Value(10, 1.),
            Value(10, 0.)
        ]
    );
    assert!(controls.take_changes().is_empty());
    assert_eq!(
        (probe.starts.get(), probe.calls.get(), probe.stops.get()),
        (1, 3, 0)
    );
    drop(p);
    assert_eq!(probe.stops.get(), 1);
    assert!(!controls.failed());
}

#[test]
fn dense_automation_overrides_ui_without_waiting_for_feedback() {
    let probe = Probe::load();
    let controls = Controls::new(&[10]);
    let mut p = checkout(&probe, &controls, false);
    controls.set(10, 1.).unwrap();
    let params: Vec<_> = (0..4096)
        .map(|sample_offset| ParamEvent {
            sample_offset,
            param_id: 10,
            value: f64::from(sample_offset % 4) / 4.,
        })
        .collect();
    let mut out = [1.; 4096];
    p.process(&[&[1.; 4096]], &mut [&mut out], 4096, &params);
    let (groups, _) = out.as_chunks::<4>();
    assert!(groups.iter().all(|&ch| ch == [0., 0.25, 0.5, 0.75]));
    assert_eq!(controls.take_changes().len(), 1024);
    assert!(!controls.pending() && !controls.failed());
}

#[test]
#[allow(clippy::unnecessary_cast)] // SDK enums are i32 on Windows
fn effect_process_context_tracks_chunks_and_stopped_seek() {
    use vst3::Steinberg::Vst::ProcessContext_::StatesAndFlags_::*;
    let probe = Probe::load();
    let mut p = checkout(&probe, &Controls::new(&[]), false);
    let map =
        rizz_core::ConstantTempoMap::new(rizz_core::TempoBpm::new(90.).unwrap(), 44100).unwrap();
    let time = PluginTransport::new(&map, 132_292, true, Some((117_600, 235_200)));
    p.render(&[], &mut [&mut [0.; 9]], 9, &[], Some(time));
    let c = probe.context.get().unwrap();
    assert_eq!(probe.calls.get(), 3);
    let valid = kBarPositionValid | kTimeSigValid | kTempoValid | kProjectTimeMusicValid;
    assert_eq!(
        c.state,
        (valid | kPlaying | kCycleActive | kCycleValid) as u32
    );
    assert_eq!((c.sampleRate, c.tempo), (44100., 90.));
    assert_eq!((c.timeSigNumerator, c.timeSigDenominator), (4, 4));
    assert_eq!(c.projectTimeSamples, 132_300);
    assert_eq!((c.projectTimeMusic, c.barPositionMusic), (4.5, 4.));
    assert_eq!((c.cycleStartMusic, c.cycleEndMusic), (4., 8.));
    let stopped = PluginTransport::new(&map, 14700, false, None);
    p.render(&[], &mut [&mut [0.; 9]], 9, &[], Some(stopped));
    let c = probe.context.get().unwrap();
    assert_eq!(c.state, valid as u32);
    assert_eq!((c.projectTimeSamples, c.projectTimeMusic), (14700, 0.5));
}

#[test]
fn instrument_offsets_velocity_and_note_identity_across_chunks() {
    let probe = Probe::load();
    let controls = Controls::new(&[10]);
    let mut p = checkout(&probe, &controls, true);
    let mut notes = InstrumentEvents::with_capacity(6);
    notes.parameter(0, 10, 1.0);
    notes.note(1, 73, 61, 64);
    notes.note_channel(3, 74, 5, 61, 127);
    notes.note(4, 73, 61, 0);
    notes.parameter(5, 10, 0.25);
    notes.note_channel(6, 74, 5, 61, 0);
    let (mut l, mut r) = ([0.; 7], [0.; 7]);
    let map =
        rizz_core::ConstantTempoMap::new(rizz_core::TempoBpm::new(120.).unwrap(), 48000).unwrap();
    let time = PluginTransport::new(&map, 23994, true, None);
    p.play(&mut l, &mut r, &notes, Some(time));
    assert_eq!(probe.context.get().unwrap().projectTimeSamples, 23998);
    assert_eq!(probe.last_ppq.get(), 1.0);
    assert_eq!(l, [0., 64. / 127., 64. / 127., 1., 1., 0.25, 0.]);
    assert_eq!(l, r);
    assert_eq!(probe.voice.get(), (74, 61, 0.));
    assert_eq!(probe.channel.get(), 5);
    assert!(!controls.failed());
}

#[test]
fn dense_scheduler_block_keeps_last_release() {
    let probe = Probe::load();
    let controls = Controls::new(&[10]);
    let mut p = checkout(&probe, &controls, true);
    for _ in 0..1024 {
        controls.set(10, 1.0).unwrap();
    }
    assert!(controls.set(10, 0.0).is_err());
    let mut notes = InstrumentEvents::with_capacity(4096);
    for id in 0..2048 {
        notes.note(0, id, 63, 127);
        notes.note(u32::from(id == 2047), id, 63, 0);
    }
    let (mut l, mut r) = ([0.; 2], [0.; 2]);
    p.play(&mut l, &mut r, &notes, None);
    assert_eq!(probe.events.get(), 4096);
    assert_eq!(l, [1., 0.]);
    assert!(!controls.pending());
}

#[test]
fn remap_at_processing_start_skips_native_audio() {
    remap_during_checkout(true);
}

#[test]
fn remap_in_process_discards_uncommitted_output_and_feedback() {
    remap_during_checkout(false);
}

fn remap_during_checkout(at_start: bool) {
    let controls = Controls::new(&[10]);
    let probe = ComWrapper::new(Probe {
        remap_at_start: at_start.then(|| controls.clone()),
        remap_in_process: (!at_start).then(|| controls.clone()),
        ..Probe::default()
    });
    controls.set(10, 0.5).unwrap();
    let mut p = checkout(&probe, &controls, false);
    let mut out = [1.; 7];
    p.process(&[&[1.; 7]], &mut [&mut out], 7, &[]);
    assert_eq!(probe.calls.get(), u32::from(!at_start));
    assert_eq!(out, [0.; 7]);
    assert!(controls.pending());
    assert!(controls.take_changes().is_empty());
    assert!(!controls.parameters_valid());
    drop(p);
    assert_eq!(probe.stops.get(), 1);
}

#[test]
fn failures_silence_latch_and_never_acknowledge_edits_or_publish_feedback() {
    for start_failure in [true, false] {
        let probe = Probe::load();
        if start_failure {
            probe.start_result.set(kResultFalse);
        }
        probe.result.set(kResultFalse);
        let controls = Controls::new(&[10]);
        controls.set(10, 1.).unwrap();
        let mut p = checkout(&probe, &controls, false);
        for _ in 0..2 {
            let mut out = [1.; 7];
            p.process(&[&[1.; 7]], &mut [&mut out], 7, &[]);
            assert_eq!(out, [0.; 7]);
        }
        drop(p);
        assert!(controls.failed() && controls.pending());
        assert!(controls.take_changes().is_empty());
        assert_eq!(probe.starts.get(), 1);
        assert_eq!(probe.calls.get(), u32::from(!start_failure));
        assert_eq!(probe.stops.get(), u32::from(!start_failure));
    }
}
