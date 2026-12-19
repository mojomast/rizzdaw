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
unsafe fn collect_events(render: &mut RenderState, list: *mut IEventList, frames: i32) {
    render.adapter_events.clear();
    let Some(list) = (unsafe { ComRef::from_raw(list) }) else {
        return;
    };
    unsafe {
        for index in 0..list.getEventCount().min(MAX_HOST_EVENTS as i32) {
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

fn process_context_flags_to_ffi(flags: IProcessContextRequirements_::Flags) -> u32 {
    #[cfg(target_os = "windows")]
    {
        flags as u32
    }
    #[cfg(not(target_os = "windows"))]
    {
        flags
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
                | IProcessContextRequirements_::Flags_::kNeedTempo
                | IProcessContextRequirements_::Flags_::kNeedTransportState,
        )
    }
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
        self.apply_published();
        let generation = unsafe { &mut *self.exchange.generation_ptr() };
        let params = &generation.params.values;
        let render = &mut generation.render;
        render.apply_reset_generation(self.exchange.live_reset_generation());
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
            render.merge_and_convert(1);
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
            left.fill(0.);
            right.fill(0.);
            self.output_peak_feed.publish_output_block(left, right);
            unsafe { (*data.outputs).silenceFlags = 3 };
            return kResultOk;
        }
        if self.events_in.load(Relaxed) {
            unsafe { collect_events(render, data.inputEvents, frames) };
        } else {
            render.adapter_events.clear();
        }
        // Host event lists are expected to be ordered, but do not trust that
        // contract in the render path. The shared bounded ordering preserves
        // same-sample input order without allocation.
        render.sort_adapter_events();
        render.merge_and_convert(frames);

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
        if !render.render_live_block(base, left, right) {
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
