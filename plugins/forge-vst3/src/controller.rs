use super::*;

fn missing_recipe_name(patch: &str) -> Option<String> {
    let references = rizz_engine::forge_patch::table_references(patch).ok()?;
    references
        .into_iter()
        .find(|name| rizz_dsp::forge::recipes::find(name).is_none())
}

fn rejected_patch_diagnostic(patch: &str) -> String {
    if let Some(name) = missing_recipe_name(patch) {
        format!("Missing recipe {name} · last valid sound preserved")
    } else {
        "Patch rejected · last valid sound preserved".into()
    }
}

fn rejected_state_diagnostic(bytes: &[u8]) -> String {
    if let Ok(state) = serde_json::from_slice::<serde_json::Value>(bytes)
        && let Some(patch) = state.get("patch").and_then(|patch| patch.as_str())
    {
        return rejected_patch_diagnostic(patch);
    }
    "Session state rejected · last valid sound preserved".into()
}

impl Plugin {
    fn set_state_diagnostic(&self, diagnostic: Option<String>) {
        *self.state_diagnostic.lock().unwrap() = diagnostic;
        self.state_diagnostic_revision.fetch_add(1, SeqCst);
    }

    fn replace_patch_classified(
        &self,
        patch: String,
        params: [f64; PARAM_COUNT],
        recipe_state: RecipeStateClass,
    ) -> bool {
        self.structural
            .replace_patch_classified(patch, params, recipe_state, None)
            .is_some()
    }

    /// Select a canonical factory preset for editor/program control. This is
    /// control-thread only and uses the same prepared render handoff as state
    /// restore; it never mutates audio-owned render state directly.
    pub(super) fn select_factory_preset(&self, name: &str) -> bool {
        self.structural.select_factory_preset(name)
    }

    pub(super) fn save(&self, stream: Option<ComRef<'_, IBStream>>) -> tresult {
        let Some(stream) = stream else {
            return kInvalidArgument;
        };
        let Ok(control) = self.control.lock() else {
            return kResultFalse;
        };
        let params = std::array::from_fn::<f64, PARAM_COUNT, _>(|i| {
            f64::from_bits(control.current_params.values[i].load(Relaxed))
        });
        let patch = control.patch_json.clone();
        let recipe_state = control.recipe_state;
        self.reclaim_retired();
        drop(control);
        let Ok(state) = encode_session_state(&patch, params, recipe_state) else {
            return kResultFalse;
        };
        let mut bytes = state.into_bytes();
        let mut written = 0;
        if unsafe { stream.write(bytes.as_mut_ptr().cast(), bytes.len() as i32, &mut written) }
            == kResultOk
            && written == bytes.len() as i32
        {
            kResultOk
        } else {
            kResultFalse
        }
    }

    pub(super) fn restore(&self, stream: Option<ComRef<'_, IBStream>>) -> tresult {
        let Some(stream) = stream else {
            return kInvalidArgument;
        };
        let mut bytes = Vec::new();
        loop {
            let mut chunk = [0u8; 4096];
            let mut size = 0;
            let result = unsafe { stream.read(chunk.as_mut_ptr().cast(), 4096, &mut size) };
            if result != kResultOk {
                // Steinberg streams report end-of-file as kResultFalse with a
                // zero byte count rather than as a successful short read.
                if size == 0 {
                    break;
                }
                self.set_state_diagnostic(Some(
                    "Session state rejected · last valid sound preserved".into(),
                ));
                return kResultFalse;
            }
            if size <= 0 {
                break;
            }
            bytes.extend_from_slice(&chunk[..size as usize]);
            if bytes.len() > 192 * 1024 {
                self.set_state_diagnostic(Some(
                    "Session state rejected · last valid sound preserved".into(),
                ));
                return kResultFalse;
            }
        }
        let Ok(session) = decode_session_state(&bytes) else {
            self.set_state_diagnostic(Some(rejected_state_diagnostic(&bytes)));
            return kResultFalse;
        };
        // replace_patch validates and prepares through the canonical binder
        // before changing any live state.
        if self.replace_patch_classified(
            session.patch_json.clone(),
            session.params,
            session.recipe_state,
        ) {
            self.set_state_diagnostic(None);
            kResultOk
        } else {
            self.set_state_diagnostic(Some(rejected_patch_diagnostic(&session.patch_json)));
            kResultFalse
        }
    }
}

impl IComponentTrait for Plugin {
    unsafe fn getControllerClassId(&self, _: *mut TUID) -> tresult {
        kResultFalse
    }

    unsafe fn setIoMode(&self, _: IoMode) -> tresult {
        kResultOk
    }

    unsafe fn getBusCount(&self, media: MediaType, dir: BusDirection) -> i32 {
        match (media, dir) {
            (AUDIO, INPUT) => 0,
            (AUDIO, OUTPUT) => 1,
            (EVENT, INPUT) => 1,
            _ => 0,
        }
    }

    unsafe fn getBusInfo(
        &self,
        media: MediaType,
        dir: BusDirection,
        index: i32,
        info: *mut BusInfo,
    ) -> tresult {
        if info.is_null() || index != 0 {
            return kInvalidArgument;
        }
        let (name, channels) = match (media, dir) {
            (AUDIO, OUTPUT) => ("Stereo Out", 2),
            (EVENT, INPUT) => ("Notes", 16),
            _ => return kInvalidArgument,
        };
        unsafe {
            info.write(BusInfo {
                mediaType: media,
                direction: dir,
                channelCount: channels,
                name: wide(name),
                busType: BusTypes_::kMain as i32,
                flags: DEFAULT_ACTIVE,
            })
        };
        kResultOk
    }

    unsafe fn getRoutingInfo(&self, _: *mut RoutingInfo, _: *mut RoutingInfo) -> tresult {
        kNotImplemented
    }

    unsafe fn activateBus(
        &self,
        media: MediaType,
        dir: BusDirection,
        index: i32,
        state: TBool,
    ) -> tresult {
        if index != 0 || self.active.load(Relaxed) {
            return kInvalidArgument;
        }
        match (media, dir) {
            (AUDIO, OUTPUT) => self.audio_out.store(state != 0, Relaxed),
            (EVENT, INPUT) => self.events_in.store(state != 0, Relaxed),
            _ => return kInvalidArgument,
        }
        if state == 0 {
            self.request_live_reset();
        }
        kResultOk
    }

    unsafe fn setActive(&self, state: TBool) -> tresult {
        self.active.store(state != 0, Relaxed);
        if state == 0 {
            self.processing.store(false, Relaxed);
            self.request_live_reset();
        }
        kResultOk
    }

    unsafe fn setState(&self, stream: *mut IBStream) -> tresult {
        self.restore(unsafe { ComRef::from_raw(stream) })
    }

    unsafe fn getState(&self, stream: *mut IBStream) -> tresult {
        self.save(unsafe { ComRef::from_raw(stream) })
    }
}

impl IEditControllerTrait for Plugin {
    unsafe fn setComponentState(&self, stream: *mut IBStream) -> tresult {
        self.restore(unsafe { ComRef::from_raw(stream) })
    }

    unsafe fn setState(&self, stream: *mut IBStream) -> tresult {
        self.restore(unsafe { ComRef::from_raw(stream) })
    }

    unsafe fn getState(&self, stream: *mut IBStream) -> tresult {
        self.save(unsafe { ComRef::from_raw(stream) })
    }

    unsafe fn getParameterCount(&self) -> i32 {
        PARAM_COUNT as i32
    }

    unsafe fn getParameterInfo(&self, index: i32, info: *mut ParameterInfo) -> tresult {
        let Some(index) = usize::try_from(index).ok().filter(|&i| i < PARAM_COUNT) else {
            return kInvalidArgument;
        };
        if info.is_null() {
            return kInvalidArgument;
        }
        use ParameterInfo_::ParameterFlags_ as ParameterFlags;
        let (title, units, steps, flags) = match index {
            0..=6 => {
                let d = &DESCRIPTORS[index];
                (d.key, d.unit, 0, ParameterFlags::kCanAutomate)
            }
            WHEEL => ("Mod Wheel", "", 0, ParameterFlags::kCanAutomate),
            PRESSURE => ("Channel Pressure", "", 0, ParameterFlags::kCanAutomate),
            BEND => ("Pitch Bend", "", 0, ParameterFlags::kCanAutomate),
            SUSTAIN => ("Sustain Pedal", "", 1, 0),
            ALL_NOTES_OFF => ("All Notes Off", "", 1, 0),
            PANIC => ("All Sound Off", "", 1, 0),
            PROGRAM => (
                "Factory Program",
                "",
                program_steps(),
                ParameterFlags::kIsList | ParameterFlags::kIsProgramChange,
            ),
            _ => unreachable!(),
        };
        let patch_default = if index <= 6 {
            self.control
                .lock()
                .map(|control| patch_parameters(&control.patch_json)[index])
                .unwrap_or_else(|_| default_normalized(index))
        } else {
            default_normalized(index)
        };
        unsafe {
            info.write(ParameterInfo {
                id: PARAM_IDS[index],
                title: wide(title),
                shortTitle: wide(title),
                units: wide(units),
                stepCount: steps,
                defaultNormalizedValue: patch_default,
                unitId: kRootUnitId,
                flags,
            })
        };
        kResultOk
    }

    unsafe fn getParamStringByValue(
        &self,
        id: ParamID,
        value: f64,
        text: *mut String128,
    ) -> tresult {
        let Some(index) = param_index(id).filter(|_| (0.0..=1.0).contains(&value)) else {
            return kInvalidArgument;
        };
        if text.is_null() {
            return kInvalidArgument;
        }
        let shown = match index {
            0..=6 => forge_readout(&DESCRIPTORS[index], &forge_wire(&DESCRIPTORS[index], value)),
            BEND => format!("{:+.1}%", (value * 2. - 1.) * 100.),
            SUSTAIN | ALL_NOTES_OFF | PANIC => if value >= 0.5 { "On" } else { "Off" }.to_owned(),
            PROGRAM => presets::ALL[program_index_for_normalized(value)]
                .name
                .to_owned(),
            _ => format!("{:.1}%", value * 100.),
        };
        unsafe { text.write(wide(&shown)) };
        kResultOk
    }

    unsafe fn getParamValueByString(
        &self,
        id: ParamID,
        text: *mut TChar,
        out: *mut f64,
    ) -> tresult {
        let Some(index) = param_index(id) else {
            return kInvalidArgument;
        };
        if text.is_null() || out.is_null() {
            return kInvalidArgument;
        }
        let mut len = 0;
        while len < 128 && unsafe { *text.add(len) } != 0 {
            len += 1;
        }
        let units = unsafe { std::slice::from_raw_parts(text, len) };
        let text = String::from_utf16_lossy(units);
        if index == PROGRAM
            && let Some(program) = presets::ALL
                .iter()
                .position(|preset| preset.name == text.trim())
        {
            unsafe { out.write(normalized_program(program)) };
            return kResultOk;
        }
        if matches!(index, SUSTAIN | ALL_NOTES_OFF | PANIC) {
            let toggle = match text.trim().to_ascii_lowercase().as_str() {
                "on" => Some(1.),
                "off" => Some(0.),
                _ => None,
            };
            if let Some(value) = toggle {
                unsafe { out.write(value) };
                return kResultOk;
            }
        }
        let text = text.trim();
        if index <= 6 {
            if let Ok(parsed) = parse_forge_control(&DESCRIPTORS[index], text)
                && let Some(value) = parsed.as_f64()
            {
                unsafe { out.write(value) };
                return kResultOk;
            }
            let lower = text.to_ascii_lowercase();
            if DESCRIPTORS[index].unit == "r" && lower.ends_with('%') {
                let normalized = lower[..lower.len() - 1]
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .map(|percent| percent / 100.)
                    .filter(|normalized| (0.0..=1.0).contains(normalized));
                if let Some(normalized) = normalized {
                    unsafe { out.write(normalized) };
                    return kResultOk;
                }
            }
            if matches!(index, 4 | 5) && lower.ends_with("db") {
                let normalized = lower[..lower.len() - 2]
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|db| db.is_finite() && *db <= 0.)
                    .and_then(|db| DESCRIPTORS[index].normalize(10f64.powf(db / 20.)));
                if let Some(normalized) = normalized {
                    unsafe { out.write(normalized) };
                    return kResultOk;
                }
            }
        }
        if index <= 6 && DESCRIPTORS[index].unit != "r" && text.ends_with('%') {
            return kResultFalse;
        }
        let cleaned = text.trim_end_matches('%');
        let Ok(value) = cleaned.parse::<f64>() else {
            return kResultFalse;
        };
        let normalized = if index <= 6 {
            DESCRIPTORS[index]
                .normalize(value)
                .or(Some(value).filter(|v| (0.0..=1.0).contains(v)))
        } else if index == BEND && text.contains('%') {
            Some(value / 200. + 0.5)
        } else if text.contains('%') {
            Some(value / 100.)
        } else {
            Some(value)
        };
        let Some(value) = normalized.filter(|v| (0.0..=1.0).contains(v)) else {
            return kResultFalse;
        };
        unsafe { out.write(value) };
        kResultOk
    }

    unsafe fn normalizedParamToPlain(&self, id: ParamID, value: f64) -> f64 {
        match param_index(id) {
            Some(index @ 0..=6) => DESCRIPTORS[index]
                .denormalize(value.clamp(0., 1.))
                .unwrap_or(0.),
            Some(PROGRAM) => program_index_for_normalized(value) as f64,
            Some(_) => value.clamp(0., 1.),
            None => 0.,
        }
    }

    unsafe fn plainParamToNormalized(&self, id: ParamID, value: f64) -> f64 {
        match param_index(id) {
            Some(index @ 0..=6) => DESCRIPTORS[index].normalize(value).unwrap_or(0.),
            Some(PROGRAM) => {
                normalized_program((value.round() as usize).min(program_count().saturating_sub(1)))
            }
            Some(_) => value.clamp(0., 1.),
            None => 0.,
        }
    }

    unsafe fn getParamNormalized(&self, id: ParamID) -> f64 {
        param_index(id).map_or(0., |index| self.value(index))
    }

    unsafe fn setParamNormalized(&self, id: ParamID, value: f64) -> tresult {
        let Some(index) = param_index(id) else {
            return kInvalidArgument;
        };
        if !(0.0..=1.0).contains(&value) {
            return kInvalidArgument;
        }
        if index == PROGRAM {
            let program = program_index_for_normalized(value);
            return if self.select_factory_preset(presets::ALL[program].name) {
                kResultOk
            } else {
                kResultFalse
            };
        }
        let Ok(control) = self.control.lock() else {
            return kResultFalse;
        };
        if control.current_params.values[index].load(Relaxed) == value.to_bits() {
            return kResultOk;
        }
        if self.consume_editor_lifecycle_baseline_echo(index, value) {
            return kResultOk;
        }
        self.begin_host_value_write(index, value);
        control.current_params.values[index].store(value.to_bits(), Relaxed);
        drop(control);
        self.end_host_value_write(index);
        kResultOk
    }

    unsafe fn setComponentHandler(&self, handler: *mut IComponentHandler) -> tresult {
        let handler = if handler.is_null() {
            None
        } else {
            unsafe { ComRef::from_raw(handler) }.map(|ptr| ptr.to_com_ptr())
        };
        *self.component_handler.lock().unwrap() = handler;
        kResultOk
    }

    unsafe fn createView(&self, name: FIDString) -> *mut IPlugView {
        if name.is_null() || !unsafe { same_c_string(name, ViewType::kEditor) } {
            return null_mut();
        }
        let view = ComWrapper::new(crate::editor::EditorView::new(
            self.editor_scalar_adapter(),
            self.host_tempo_bits.clone(),
            self.host_transport_state.clone(),
            self.host_project_tick.clone(),
            self.host_project_tick_state.clone(),
            self.host_tempo_revision.clone(),
            self.event_drop_telemetry.clone(),
            self.output_peak_meter.clone(),
            self.output_peak_revision.clone(),
            self.state_diagnostic.clone(),
            self.state_diagnostic_revision.clone(),
            self.audition_router.clone(),
        ));
        let Some(ptr) = view.to_com_ptr::<IPlugView>() else {
            return null_mut();
        };
        let event_handler = view.to_com_ptr::<Linux::IEventHandler>();
        let timer_handler = view.to_com_ptr::<Linux::ITimerHandler>();
        view.set_view_ptr(ptr.as_ptr());
        view.set_runloop_handler_ptrs(
            event_handler
                .as_ref()
                .map_or(null_mut(), |ptr| ptr.as_ptr()),
            timer_handler
                .as_ref()
                .map_or(null_mut(), |ptr| ptr.as_ptr()),
        );
        ptr.into_raw()
    }
}

pub(crate) unsafe fn same_c_string(
    left: vst3::Steinberg::Vst::CString,
    right: vst3::Steinberg::Vst::CString,
) -> bool {
    if left.is_null() || right.is_null() {
        return false;
    }
    let mut index = 0;
    loop {
        let a = unsafe { *left.add(index) };
        let b = unsafe { *right.add(index) };
        if a != b {
            return false;
        }
        if a == 0 {
            return true;
        }
        index += 1;
        if index >= 4096 {
            return false;
        }
    }
}

fn valid_program(list_id: ProgramListID, program_index: i32) -> bool {
    list_id == PROGRAM_LIST_ID && (0..program_count() as i32).contains(&program_index)
}

impl IUnitInfoTrait for Plugin {
    unsafe fn getUnitCount(&self) -> i32 {
        1
    }

    unsafe fn getUnitInfo(&self, unit_index: i32, info: *mut UnitInfo) -> tresult {
        if unit_index != 0 || info.is_null() {
            return kInvalidArgument;
        }
        unsafe {
            info.write(UnitInfo {
                id: kRootUnitId,
                parentUnitId: kNoParentUnitId,
                name: wide("Forge"),
                programListId: PROGRAM_LIST_ID,
            })
        };
        kResultOk
    }

    unsafe fn getProgramListCount(&self) -> i32 {
        1
    }

    unsafe fn getProgramListInfo(&self, list_index: i32, info: *mut ProgramListInfo) -> tresult {
        if list_index != 0 || info.is_null() {
            return kInvalidArgument;
        }
        unsafe {
            info.write(ProgramListInfo {
                id: PROGRAM_LIST_ID,
                name: wide("Factory Presets"),
                programCount: program_count() as i32,
            })
        };
        kResultOk
    }

    unsafe fn getProgramName(
        &self,
        list_id: ProgramListID,
        program_index: i32,
        name: *mut String128,
    ) -> tresult {
        if !valid_program(list_id, program_index) || name.is_null() {
            return kInvalidArgument;
        }
        unsafe { name.write(wide(presets::ALL[program_index as usize].name)) };
        kResultOk
    }

    unsafe fn getProgramInfo(
        &self,
        list_id: ProgramListID,
        program_index: i32,
        attribute_id: vst3::Steinberg::Vst::CString,
        attribute_value: *mut String128,
    ) -> tresult {
        if !valid_program(list_id, program_index) || attribute_value.is_null() {
            return kInvalidArgument;
        }
        let preset = &presets::ALL[program_index as usize];
        let value = if unsafe { same_c_string(attribute_id, PresetAttributes::kName) } {
            preset.name
        } else if unsafe { same_c_string(attribute_id, PresetAttributes::kInstrument) } {
            "Synth"
        } else if unsafe { same_c_string(attribute_id, PresetAttributes::kStyle) } {
            preset.genre
        } else if unsafe { same_c_string(attribute_id, PresetAttributes::kCharacter) } {
            preset.character
        } else {
            return kResultFalse;
        };
        unsafe { attribute_value.write(wide(value)) };
        kResultOk
    }

    unsafe fn hasProgramPitchNames(&self, list_id: ProgramListID, program_index: i32) -> tresult {
        if !valid_program(list_id, program_index) {
            return kInvalidArgument;
        }
        kResultFalse
    }

    unsafe fn getProgramPitchName(
        &self,
        list_id: ProgramListID,
        program_index: i32,
        _: i16,
        _: *mut String128,
    ) -> tresult {
        if !valid_program(list_id, program_index) {
            return kInvalidArgument;
        }
        kResultFalse
    }

    unsafe fn getSelectedUnit(&self) -> UnitID {
        kRootUnitId
    }

    unsafe fn selectUnit(&self, unit_id: UnitID) -> tresult {
        if unit_id == kRootUnitId {
            kResultOk
        } else {
            kInvalidArgument
        }
    }

    unsafe fn getUnitByBus(
        &self,
        media: MediaType,
        dir: BusDirection,
        bus_index: i32,
        _: i32,
        unit_id: *mut UnitID,
    ) -> tresult {
        if unit_id.is_null() {
            return kInvalidArgument;
        }
        let valid = bus_index == 0
            && ((media == AUDIO && dir == OUTPUT) || (media == EVENT && dir == INPUT));
        if !valid {
            return kResultFalse;
        }
        unsafe { unit_id.write(kRootUnitId) };
        kResultOk
    }

    unsafe fn setUnitProgramData(&self, _: i32, _: i32, _: *mut IBStream) -> tresult {
        // The program list is an immutable factory preset pool. Modified
        // patches live in component/session state, not in factory list items.
        kResultFalse
    }
}
