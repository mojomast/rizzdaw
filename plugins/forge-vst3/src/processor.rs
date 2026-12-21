use super::*;

unsafe fn parse_automation(
    changes: *mut IParameterChanges,
    automation: &mut AutomationBlock,
    frames: i32,
) -> Option<f64> {
    let changes = (unsafe { ComRef::from_raw(changes) })?;
    let mut program_change = None;
    let mut program_offset = -1;
    unsafe {
        for queue_index in 0..changes.getParameterCount().min(32) {
            let Some(queue) = ComRef::from_raw(changes.getParameterData(queue_index)) else {
                continue;
            };
            let Some(index) = param_index(queue.getParameterId()) else {
                continue;
            };
            if index == PROGRAM {
                // Program changes are structural patch swaps. Capture only the
                // newest valid queue value here; preparation happens on the
                // control worker, never in this audio callback.
                for point in 0..queue.getPointCount().min(MAX_POINTS as i32) {
                    let (mut offset, mut value) = (0, 0.);
                    if queue.getPoint(point, &mut offset, &mut value) == kResultOk
                        && (0..frames.max(1)).contains(&offset)
                        && (0.0..=1.0).contains(&value)
                        && offset >= program_offset
                    {
                        program_offset = offset;
                        program_change = Some(value);
                    }
                }
                continue;
            }
            for point in 0..queue.getPointCount().min(MAX_POINTS as i32) {
                let (mut offset, mut value) = (0, 0.);
                if queue.getPoint(point, &mut offset, &mut value) == kResultOk {
                    automation.push(index, offset, value, frames);
                }
            }
        }
    }
    program_change
}

#[allow(clippy::unnecessary_cast)]
unsafe fn collect_events(render: &mut RenderState, list: *mut IEventList, frames: i32) -> u64 {
    let Some(list) = (unsafe { ComRef::from_raw(list) }) else {
        return 0;
    };
    unsafe {
        // Editor audition playback is inserted before host collection so an
        // exact-token release always wins bounded adapter capacity. If the
        // combined block cannot fit, reserve the final slot for a conservative
        // end-of-block panic rather than treating an unread suffix as lossless.
        let count = list.getEventCount().max(0);
        let existing = render.adapter_events.len() as i32;
        let capacity = MAX_HOST_EVENTS as i32;
        let overflow = existing + count > capacity;
        let budget = if overflow {
            capacity - 1 - existing
        } else {
            capacity - existing
        };
        let limit = count.min(budget.max(0));
        for index in 0..limit {
            let mut event: Event = std::mem::zeroed();
            if list.getEvent(index, &mut event) != kResultOk
                || event.busIndex != 0
                || !(0..frames).contains(&event.sampleOffset)
            {
                continue;
            }
            let sample = event.sampleOffset as u32;
            match event.r#type as u32 {
                x if x == Event_::EventTypes_::kNoteOnEvent as u32 => {
                    let note = event.__field0.noteOn;
                    if !(0..=127).contains(&note.pitch) || !(0..16).contains(&note.channel) {
                        continue;
                    }
                    let channel = note.channel as u8;
                    let pitch = note.pitch as u8;
                    if note.velocity <= 0. {
                        push_adapter(
                            render,
                            AdapterEvent::NoteOff {
                                sample,
                                channel,
                                pitch,
                                note_id: note.noteId,
                            },
                        );
                    } else {
                        push_adapter(
                            render,
                            AdapterEvent::NoteOn {
                                sample,
                                channel,
                                pitch,
                                note_id: note.noteId,
                                velocity: note.velocity.min(1.),
                            },
                        );
                    }
                }
                x if x == Event_::EventTypes_::kNoteOffEvent as u32 => {
                    let note = event.__field0.noteOff;
                    if (0..=127).contains(&note.pitch) && (0..16).contains(&note.channel) {
                        push_adapter(
                            render,
                            AdapterEvent::NoteOff {
                                sample,
                                channel: note.channel as u8,
                                pitch: note.pitch as u8,
                                note_id: note.noteId,
                            },
                        );
                    }
                }
                _ => {}
            }
        }
        let input_dropped = if overflow { (count - limit) as u64 } else { 0 };
        if overflow {
            render.dropped_events = render.dropped_events.saturating_add(input_dropped);
            push_adapter(
                render,
                AdapterEvent::Panic {
                    sample: (frames - 1) as u32,
                },
            );
        }
        input_dropped
    }
}

unsafe fn stereo_output(data: &mut ProcessData) -> Option<(*mut f32, *mut f32)> {
    if data.numOutputs < 1 || data.outputs.is_null() {
        return None;
    }
    let bus = unsafe { data.outputs.as_ref()? };
    if bus.numChannels != 2 {
        return None;
    }
    let channels = unsafe { bus.__field0.channelBuffers32 };
    if channels.is_null() {
        return None;
    }
    let pair = unsafe { channels.cast::<[*mut f32; 2]>().read() };
    (!pair[0].is_null() && !pair[1].is_null() && pair[0] != pair[1]).then_some((pair[0], pair[1]))
}

pub(crate) fn process_context_flags_to_ffi(flags: IProcessContextRequirements_::Flags) -> u32 {
    #[cfg(target_os = "windows")]
    {
        flags as u32
    }
    #[cfg(not(target_os = "windows"))]
    {
        flags
    }
}

#[allow(clippy::unnecessary_cast)]
fn process_context_state_to_ffi(flags: ProcessContext_::StatesAndFlags) -> u32 {
    #[cfg(target_os = "windows")]
    {
        flags as u32
    }
    #[cfg(not(target_os = "windows"))]
    {
        flags
    }
}

impl Plugin {
    fn publish_host_tempo_context(&self, context: Option<&ProcessContext>) {
        let tempo_supplied = context.is_some_and(|context| {
            context.state
                & process_context_state_to_ffi(ProcessContext_::StatesAndFlags_::kTempoValid)
                != 0
        });
        let valid = context
            .filter(|context| {
                tempo_supplied
                    && context.tempo.is_finite()
                    && TempoBpm::new(context.tempo).is_ok()
            })
            .map(|context| context.tempo);
        let bits = if let Some(valid) = valid {
            valid.to_bits()
        } else if tempo_supplied {
            HOST_TEMPO_INVALID_SUPPLIED_BITS
        } else {
            f64::NAN.to_bits()
        };
        let transport_state = if context.is_some() {
            if context.is_some_and(|context| {
                context.state
                    & process_context_state_to_ffi(ProcessContext_::StatesAndFlags_::kPlaying)
                    != 0
            }) {
                2
            } else {
                1
            }
        } else {
            0
        };
        let (project_tick_state, project_tick) = context
            .filter(|context| {
                context.state
                    & process_context_state_to_ffi(
                        ProcessContext_::StatesAndFlags_::kProjectTimeMusicValid,
                    )
                    != 0
            })
            .map_or((HOST_PROJECT_TICK_UNAVAILABLE, 0), |context| {
                let ticks = context.projectTimeMusic * 960.;
                let rounded = ticks.round();
                let exact_integer = ticks.is_finite()
                    && rounded >= i64::MIN as f64
                    && rounded < i64::MAX as f64
                    && (ticks - rounded).abs() <= (ticks.abs() * f64::EPSILON).max(1e-9);
                if exact_integer {
                    (HOST_PROJECT_TICK_VALID, rounded as i64)
                } else {
                    (HOST_PROJECT_TICK_INVALID, 0)
                }
            });
        let tempo_changed = self.host_tempo_bits.swap(bits, SeqCst) != bits;
        let transport_changed =
            self.host_transport_state.swap(transport_state, SeqCst) != transport_state;
        let project_tick_value_changed =
            self.host_project_tick.swap(project_tick, SeqCst) != project_tick;
        let project_tick_state_changed =
            self.host_project_tick_state.swap(project_tick_state, SeqCst) != project_tick_state;
        let tick_changed = project_tick_value_changed || project_tick_state_changed;
        if tempo_changed || transport_changed || tick_changed {
            self.host_tempo_revision.fetch_add(1, SeqCst);
        }
    }
}

impl IPrefetchableSupportTrait for Plugin {
    unsafe fn getPrefetchableSupport(&self, prefetchable: *mut PrefetchableSupport) -> tresult {
        if prefetchable.is_null() {
            return kInvalidArgument;
        }
        unsafe {
            prefetchable.write(ePrefetchableSupport_::kIsYetPrefetchable as PrefetchableSupport)
        };
        kResultOk
    }
}

impl IProcessContextRequirementsTrait for Plugin {
    unsafe fn getProcessContextRequirements(&self) -> u32 {
        process_context_flags_to_ffi(
            IProcessContextRequirements_::Flags_::kNeedProjectTimeMusic
                | IProcessContextRequirements_::Flags_::kNeedCycleMusic
                | IProcessContextRequirements_::Flags_::kNeedTempo
                | IProcessContextRequirements_::Flags_::kNeedTransportState,
        )
    }
}

fn process_context_cycle_samples(context: &ProcessContext, base: i64) -> Option<(i64, i64)> {
    let required = process_context_state_to_ffi(ProcessContext_::StatesAndFlags_::kCycleActive)
        | process_context_state_to_ffi(ProcessContext_::StatesAndFlags_::kCycleValid)
        | process_context_state_to_ffi(ProcessContext_::StatesAndFlags_::kTempoValid);
    if context.state & required != required
        || !context.tempo.is_finite()
        || context.tempo <= 0.
        || !context.sampleRate.is_finite()
        || context.sampleRate <= 0.
    {
        return None;
    }
    let scale = context.sampleRate * 60. / context.tempo;
    let convert = |music: f64| {
        let samples = music * scale;
        (samples.is_finite() && samples.abs() < 9.0e18).then(|| samples.round() as i64)
    };
    let length = convert(context.cycleEndMusic - context.cycleStartMusic)?;
    if length <= 0 {
        return None;
    }
    let end = if context.state
        & process_context_state_to_ffi(ProcessContext_::StatesAndFlags_::kProjectTimeMusicValid)
        != 0
    {
        let until_end = convert(context.cycleEndMusic - context.projectTimeMusic)?;
        base.checked_add(until_end)?
    } else {
        convert(context.cycleEndMusic)?
    };
    let start = end.checked_sub(length)?;
    Some((start, end))
}

impl IAudioProcessorTrait for Plugin {
    unsafe fn setBusArrangements(
        &self,
        inputs: *mut SpeakerArrangement,
        ins: i32,
        outputs: *mut SpeakerArrangement,
        outs: i32,
    ) -> tresult {
        if ins != 0
            || outs != 1
            || outputs.is_null()
            || unsafe { *outputs } != SpeakerArr::kStereo
            || (!inputs.is_null() && ins != 0)
        {
            kResultFalse
        } else {
            kResultOk
        }
    }

    unsafe fn getBusArrangement(
        &self,
        dir: BusDirection,
        index: i32,
        arr: *mut SpeakerArrangement,
    ) -> tresult {
        if dir != OUTPUT || index != 0 || arr.is_null() {
            return kInvalidArgument;
        }
        unsafe { arr.write(SpeakerArr::kStereo) };
        kResultOk
    }

    unsafe fn canProcessSampleSize(&self, size: i32) -> tresult {
        if size == FLOAT {
            kResultOk
        } else {
            kResultFalse
        }
    }

    unsafe fn getLatencySamples(&self) -> u32 {
        0
    }

    unsafe fn getTailSamples(&self) -> u32 {
        self.tail.load(Relaxed)
    }

    unsafe fn setupProcessing(&self, setup: *mut ProcessSetup) -> tresult {
        let Some(setup) = (unsafe { setup.as_ref() }) else {
            return kInvalidArgument;
        };
        if setup.symbolicSampleSize != FLOAT
            || setup.maxSamplesPerBlock <= 0
            || !setup.sampleRate.is_finite()
        {
            return kResultFalse;
        }
        let rate = setup.sampleRate.round() as u32;
        if !(44100..=192000).contains(&rate) || (setup.sampleRate - f64::from(rate)).abs() > 0.001 {
            return kResultFalse;
        }
        let Ok(mut control) = self.control.lock() else {
            return kResultFalse;
        };
        self.reclaim_retired();
        self.audition_router.set_sample_rate(rate);
        if control.sample_rate != rate {
            control.sample_rate = rate;
            control.dirty = true;
        }
        control.maxblock = setup.maxSamplesPerBlock as usize;
        let values = std::array::from_fn(|index| {
            f64::from_bits(control.current_params.values[index].load(Relaxed))
        });
        let patch_json = control.patch_json.clone();
        let Ok(prepared) = control.prepare_generation(&patch_json, values) else {
            return kResultFalse;
        };
        self.publish_generation(&mut control, prepared);
        // Canonical ENV1 release is clamped to twenty seconds. The adapter
        // currently uses the default no-op insert hook, so no insert effect can
        // extend that post-release voice tail.
        self.tail.store(rate.saturating_mul(20), Relaxed);
        kResultOk
    }

    unsafe fn setProcessing(&self, state: TBool) -> tresult {
        let processing = state != 0;
        let was_processing = self.processing.load(SeqCst);
        if processing && !was_processing {
            self.processing_epoch.fetch_add(1, SeqCst);
        }
        self.processing.store(processing, SeqCst);
        if state == 0 {
            self.request_live_reset();
        }
        kResultOk
    }

    // Generated VST3 flag types differ between Linux and Windows targets.
    #[allow(clippy::unnecessary_cast)]
    unsafe fn process(&self, data: *mut ProcessData) -> tresult {
        let Some(data) = (unsafe { data.as_mut() }) else {
            return kInvalidArgument;
        };
        let frames = data.numSamples;
        if frames < 0 || data.symbolicSampleSize != FLOAT {
            return kInvalidArgument;
        }
        // This invocation counter is also the expiry clock for end-of-gesture
        // lifecycle echo suppression. It is a plain atomic increment and does
        // not allocate, lock or depend on a wall-clock read in the audio path.
        self.process_block_counter.fetch_add(1, SeqCst);
        self.publish_host_tempo_context(unsafe { data.processContext.as_ref() });
        self.apply_published();
        let generation = unsafe { &mut *self.exchange.generation_ptr() };
        let params = &generation.params.values;
        let render = &mut generation.render;
        let reset_generation = self.exchange.live_reset_generation();
        render.apply_reset_generation(reset_generation);
        if frames == 0 {
            // Hosts may flush parameter queues with a zero-frame, bufferless
            // process call. Consume that queue without requiring audio buses.
            render.automation.reset(params);
            let program_change =
                unsafe { parse_automation(data.inputParameterChanges, &mut render.automation, 0) };
            self.filter_editor_echoes(&mut render.automation, params);
            self.note_host_automation(&render.automation, 0, params);
            flush_automation_params(params, &render.automation, 0);
            self.exchange.note_automation_writeback(&render.automation);
            self.finish_host_automation(&render.automation);
            if let Some(value) = program_change {
                self.request_program_change(value);
            }
            // Momentary MIDI actions are commands even when their conventionally
            // zero value equals the prior parameter value. Convert them as a
            // notional one-sample control block and retire them immediately;
            // there is no audio frame on which they could otherwise be redelivered.
            render.adapter_events.clear();
            let adapter_dropped_before = render.dropped_adapter_events;
            let live_dropped_before = render.dropped_live_events;
            render.merge_and_convert(1);
            self.event_drop_telemetry.record(
                0,
                render
                    .dropped_adapter_events
                    .saturating_sub(adapter_dropped_before),
                render.dropped_live_events.saturating_sub(live_dropped_before),
            );
            render.apply_merged_live_events();
            render.finish_control_levels(0);
            return kResultOk;
        }
        let Some((left_ptr, right_ptr)) = (unsafe { stereo_output(data) }) else {
            return kInvalidArgument;
        };
        let len = frames as usize;
        let (left, right) = unsafe {
            (
                std::slice::from_raw_parts_mut(left_ptr, len),
                std::slice::from_raw_parts_mut(right_ptr, len),
            )
        };
        render.automation.reset(params);
        if frames as usize > render.positions.len() {
            return kInvalidArgument;
        }
        let program_change =
            unsafe { parse_automation(data.inputParameterChanges, &mut render.automation, frames) };
        self.filter_editor_echoes(&mut render.automation, params);
        self.note_host_automation(&render.automation, frames, params);
        flush_automation_params(params, &render.automation, frames);
        self.exchange.note_automation_writeback(&render.automation);
        self.finish_host_automation(&render.automation);
        if let Some(value) = program_change {
            self.request_program_change(value);
        }
        let runnable = self.active.load(Relaxed)
            && self.processing.load(Relaxed)
            && self.audio_out.load(Relaxed);
        if !runnable {
            self.audition_router.discard_pending_audio();
            left.fill(0.);
            right.fill(0.);
            self.output_peak_feed.publish_output_block(left, right);
            unsafe { (*data.outputs).silenceFlags = 3 };
            return kResultOk;
        }
        render.adapter_events.clear();
        let adapter_dropped_before = render.dropped_adapter_events;
        let live_dropped_before = render.dropped_live_events;
        let audition_pressure = self
            .audition_router
            .process_audio(render, frames, reset_generation);
        render.automation.pressure_override = audition_pressure.map(f64::from);
        let host_input_dropped = if self.events_in.load(Relaxed) {
            unsafe { collect_events(render, data.inputEvents, frames) }
        } else {
            0
        };
        // Host event lists are expected to be ordered, but do not trust that
        // contract in the render path. The shared bounded ordering preserves
        // same-sample input order without allocation.
        render.sort_adapter_events();
        render.merge_and_convert(frames);
        self.event_drop_telemetry.record(
            host_input_dropped,
            render
                .dropped_adapter_events
                .saturating_sub(adapter_dropped_before),
            render.dropped_live_events.saturating_sub(live_dropped_before),
        );

        let context = unsafe { data.processContext.as_ref() };
        let playing = context
            .is_some_and(|c| c.state & ProcessContext_::StatesAndFlags_::kPlaying as u32 != 0);
        let base = if playing {
            context.map_or(render.frame, |c| c.projectTimeSamples)
        } else {
            render.frame
        };
        if let Some(context) = context
            && context.state & ProcessContext_::StatesAndFlags_::kTempoValid as u32 != 0
            && let Some(node) = &mut render.node
        {
            if playing
                && context.state & ProcessContext_::StatesAndFlags_::kProjectTimeMusicValid as u32
                    != 0
            {
                node.set_live_transport(context.tempo, base, context.projectTimeMusic);
            } else {
                node.set_live_tempo(context.tempo);
            }
        }
        let cycle = if playing {
            context.and_then(|context| process_context_cycle_samples(context, base))
        } else {
            None
        };
        if !render.render_live_block_with_cycle(base, left, right, cycle) {
            left.fill(0.);
            right.fill(0.);
            self.output_peak_feed.publish_output_block(left, right);
            return kResultFalse;
        }
        render.finish_control_levels(frames);
        self.output_peak_feed.publish_output_block(left, right);
        unsafe { (*data.outputs).silenceFlags = 0 };
        kResultOk
    }
}
