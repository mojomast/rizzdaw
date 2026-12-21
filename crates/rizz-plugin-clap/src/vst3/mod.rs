//! Native VST3 control plane. All plugin ownership stays on the UI thread;
//! only the borrowed processing endpoint crosses into the render plan.

mod audio;
mod component;
mod editor;
mod host;
mod module;
mod state;

use std::collections::HashSet;
use std::mem::ManuallyDrop;
use std::path::Path;
use std::sync::Arc;

use rizz_core::plugin_api::{
    EditorParent, HostRequests, PluginDescriptor, PluginError, PluginFormatId, PluginInstance,
    PluginParamChange, PluginParamInfo, PluginProcessor,
};
use vst3::ComWrapper;
use vst3::Steinberg::Vst::{ParameterInfo_::ParameterFlags_ as flags, *};
use vst3::Steinberg::kResultOk;

use crate::processor::Keyboard;
pub(crate) use audio::VstProcessor;
use component::Component;
use module::{Module, class_id, wide};

pub(crate) fn scan_one(path: &Path) -> Result<Vec<PluginDescriptor>, PluginError> {
    let module = Module::load(path)?;
    let mut descriptors = Vec::new();
    for class in module.classes()? {
        let mut instrument = class.instrument;
        // Scan has no device block size. Revalidate the exact sample budget
        // on activation. Keep failure local to the affected factory class.
        let probe = Component::new(module.clone(), &class.cid, class.instrument)
            .and_then(|c| c.layout(&mut instrument, 1));
        let mut features = vec![
            "vst3".into(),
            if instrument {
                "instrument"
            } else {
                "audio-effect"
            }
            .into(),
        ];
        let audio_ports = match probe {
            Ok(layout) => {
                if layout.extended {
                    features.push("rizz:main-only".into());
                }
                Some(layout.ports)
            }
            Err(PluginError::Unsupported(reason)) => {
                features.push(format!("rizz:unsupported:{reason}"));
                None
            }
            Err(error) => {
                features.push(format!("rizz:probe-failed:{error}"));
                None
            }
        };
        descriptors.push(PluginDescriptor {
            format: PluginFormatId::Clap, // legacy registry carrier
            id: class_id(class.cid),
            name: class.name,
            vendor: class.vendor,
            version: class.version,
            path: path.to_owned(),
            features,
            is_instrument: instrument,
            is_effect: !instrument,
            audio_ports,
        });
    }
    Ok(descriptors)
}

struct Parameter {
    info: PluginParamInfo,
    steps: i32,
    automatable: bool,
}

impl Parameter {
    fn read_all(component: &Component) -> Result<Vec<Self>, PluginError> {
        let Some(controller) = &component.controller else {
            return Ok(Vec::new());
        };
        // SAFETY: initialized controller on the UI thread, valid parameter
        // indices and writable integer/float records. IDs need not be dense.
        unsafe {
            let count = controller.getParameterCount();
            if !(0..=crate::MAX_INSTRUMENT_PARAMETERS as i32).contains(&count) {
                return Err(PluginError::Unsupported(
                    "VST3 parameter count exceeds host limit".into(),
                ));
            }
            let mut params = Vec::new();
            let mut seen = HashSet::new();
            for index in 0..count {
                let mut p: ParameterInfo = std::mem::zeroed();
                if controller.getParameterInfo(index, &mut p) != kResultOk
                    || p.id == kNoParamId
                    || !seen.insert(p.id)
                {
                    return Err(PluginError::Unsupported(
                        "Invalid VST3 parameter table".into(),
                    ));
                }
                let is_hidden = p.flags & flags::kIsHidden != 0;
                let is_read_only = p.flags & flags::kIsReadOnly != 0;
                params.push(Self {
                    info: PluginParamInfo {
                        id: p.id,
                        name: wide(&p.title),
                        module: String::new(),
                        min: 0.,
                        max: 1.,
                        default: if p.defaultNormalizedValue.is_finite() {
                            p.defaultNormalizedValue.clamp(0., 1.)
                        } else {
                            0.
                        },
                        // Generic UI rounds stepped values to integers. Keep
                        // multistep VST3 values normalized and snap on send.
                        is_stepped: p.stepCount == 1,
                        is_hidden,
                        is_read_only,
                    },
                    steps: p.stepCount,
                    automatable: !is_hidden
                        && !is_read_only
                        && p.flags & flags::kCanAutomate != 0
                        && p.flags & (flags::kIsBypass | flags::kIsProgramChange) == 0,
                });
            }
            Ok(params)
        }
    }
}

struct Active {
    tables: Option<audio::Tables>,
    retiring: bool,
}

pub(crate) struct VstInstance {
    editor: Option<editor::Editor>,
    component: ManuallyDrop<Component>,
    handler: ComWrapper<editor::Handler>,
    controls: Arc<audio::Controls>,
    params: Vec<Parameter>,
    changes: Vec<PluginParamChange>,
    active: Option<Active>,
    latency: u32,
    tail: u32,
    pub(crate) keyboard: Option<Arc<Keyboard>>,
}

impl VstInstance {
    pub(crate) fn load(path: &Path, plugin_id: &str) -> Result<Self, PluginError> {
        Self::load_for_role(path, plugin_id, None)
    }

    pub(crate) fn load_for_role(
        path: &Path,
        plugin_id: &str,
        expected_instrument: Option<bool>,
    ) -> Result<Self, PluginError> {
        let module = Module::load(path)?;
        let class = module
            .classes()?
            .into_iter()
            .find(|class| class_id(class.cid) == plugin_id)
            .ok_or_else(|| PluginError::NotFound(plugin_id.to_owned()))?;
        let mut component = Component::new(module, &class.cid, class.instrument)?;
        // Do not rely on a cache produced under a different layout policy.
        let mut instrument = class.instrument;
        component
            .layout(&mut instrument, 1)?
            .require_stereo(instrument)?;
        // The final negotiated role can differ from the factory category.
        // Reject a stale slot before attaching or synchronizing a controller.
        if expected_instrument.is_some_and(|expected| instrument != expected) {
            return Err(PluginError::Unsupported(
                "VST3 class/slot mismatch; rescan".into(),
            ));
        }
        component.attach_controller()?;
        let params = Parameter::read_all(&component)?;
        let ids: Vec<_> = params.iter().map(|p| p.info.id).collect();
        let controls = audio::Controls::new(&ids);
        let handler = editor::Handler::new(controls.clone());
        if let Some(controller) = &component.controller {
            let callback = handler.as_com_ref::<IComponentHandler>().ok_or_else(|| {
                PluginError::InstantiateFailed("VST3 component handler unavailable".into())
            })?;
            // SAFETY: handler retained through controller disconnection.
            unsafe { controller.setComponentHandler(callback.as_ptr()) };
            if component.split()
                && let Some(edit) = component.controller()
            {
                // Only the independent controller needs the initial snapshot.
                // Calling setState on the component here can reset a preset.
                state::sync_controller(component.component(), edit)?;
            }
        }
        Ok(Self {
            editor: None,
            component: ManuallyDrop::new(component),
            handler,
            controls,
            params,
            changes: Vec::new(),
            active: None,
            latency: 0,
            tail: 0,
            keyboard: None,
        })
    }

    pub(crate) fn is_active(&self) -> bool {
        self.active.is_some()
    }

    pub(crate) fn tail_samples(&self) -> u32 {
        self.tail
    }

    pub(crate) fn processing_failed(&self) -> bool {
        self.controls.failed()
    }

    pub(crate) fn supports_state(&self) -> bool {
        state::save(self.component.component(), self.component.controller()).is_ok()
    }

    // The callback can invalidate the table synchronously, before UI poll
    // has a chance to discard metadata or a pending feedback batch.
    fn valid_params(&self) -> &[Parameter] {
        if self.controls.parameters_valid() {
            &self.params
        } else {
            &[]
        }
    }

    pub(crate) fn automatable(&self) -> Vec<u32> {
        self.valid_params()
            .iter()
            .filter(|p| p.automatable)
            .map(|p| p.info.id)
            .collect()
    }

    pub(crate) fn enable_instrument(&mut self) -> Result<(), PluginError> {
        if self.is_active() {
            return Err(PluginError::AlreadyActivated);
        }
        self.component.validate(true, 1)?;
        self.keyboard
            .get_or_insert_with(|| Arc::new(Keyboard::new()));
        Ok(())
    }

    pub(crate) fn take_processor(&mut self) -> Result<VstProcessor, PluginError> {
        self.controls.check_parameters()?;
        let values: Vec<_> = self
            .valid_params()
            .iter()
            .filter_map(|param| {
                self.param_value(param.info.id)
                    .map(|value| (param.info.id, value))
            })
            .collect();
        let active = self.active.as_mut().ok_or(PluginError::NotActivated)?;
        if self.controls.suspended() {
            return Err(PluginError::ActivateFailed(
                "VST3 layout invalidated; reactivate before checkout".into(),
            ));
        }
        let tables = active.tables.take().ok_or(PluginError::ProcessorTaken)?;
        Ok(VstProcessor::with_parameter_values(
            self.component.processor.as_ptr(),
            self.controls.clone(),
            tables,
            &values,
        ))
    }

    // Diagnostics counterpart to ClapInstance::editor_window_handle. A view
    // embedded in an externally supplied parent has no host-created window.
    #[allow(dead_code)]
    pub(crate) fn editor_window_handle(&self) -> Option<isize> {
        self.editor.as_ref().and_then(editor::Editor::window_handle)
    }

    pub(crate) fn is_editor_open(&self) -> bool {
        self.editor.is_some()
    }

    pub(crate) fn try_set_param(&self, id: u32, value: f64) -> Result<(), PluginError> {
        self.controls.check_parameters()?;
        let param = self
            .params
            .iter()
            .find(|p| p.info.id == id)
            .ok_or_else(|| PluginError::NotFound(format!("VST3 parameter {id}")))?;
        if param.info.is_read_only || !(0.0..=1.0).contains(&value) {
            return Err(PluginError::Unsupported(format!(
                "Invalid edit for VST3 parameter {id}"
            )));
        }
        let steps = f64::from(param.steps);
        let value = if steps > 0. {
            (value * steps).round() / steps
        } else {
            value
        };
        self.controls.set(id, value)?;
        self.update_controller(id, value);
        Ok(())
    }

    fn update_controller(&self, id: u32, value: f64) {
        if let Some(controller) = &self.component.controller {
            // SAFETY: main-thread notification; DSP gets the queued edit.
            unsafe { controller.setParamNormalized(id, value) };
        }
    }

    fn refresh_parameters(&mut self) -> Result<(), PluginError> {
        if self.controls.parameters_valid()
            && let Ok(new) = Parameter::read_all(&self.component)
            && self.controls.parameters_valid()
            && new
                .iter()
                .map(|p| p.info.id)
                .eq(self.params.iter().map(|p| p.info.id))
        {
            self.params = new;
            return Ok(());
        }
        // Keep the old queues alive until retirement, but never reuse their
        // bindings or forward stale feedback to the remapped controller.
        self.controls.invalidate_parameters();
        self.params.clear();
        self.changes.clear();
        self.controls.check_parameters()
    }
}

impl PluginInstance for VstInstance {
    fn activate(&mut self, sample_rate: u32, max_block: u32) -> Result<(), PluginError> {
        if self.is_active() {
            return Err(PluginError::AlreadyActivated);
        }
        if sample_rate == 0 || !(1..=1_048_576).contains(&max_block) {
            return Err(PluginError::ActivateFailed(
                "Invalid VST3 sample rate or maximum block size".into(),
            ));
        }
        // No old checkout survives deactivation. Clear its latch *before*
        // negotiation so a reentrant restart cannot be erased on return.
        self.controls.check_parameters()?;
        self.controls.suspend(false);
        let (latency, tail, tables) =
            self.component
                .activate(sample_rate, max_block as i32, self.keyboard.is_some())?;
        if let Err(error) = self.refresh_parameters() {
            self.component.deactivate();
            return Err(error);
        }
        if self.controls.suspended() {
            self.component.deactivate();
            return Err(PluginError::ActivateFailed(
                "VST3 layout invalidated during activation; retry activation".into(),
            ));
        }
        self.latency = latency;
        self.tail = tail;
        self.active = Some(Active {
            tables: Some(tables),
            retiring: false,
        });
        Ok(())
    }

    fn deactivate(&mut self) {
        let Some(active) = &mut self.active else {
            return;
        };
        // Two permanent Arc owners (instance and its retained handler).
        // The processor holds a third until after setProcessing(false) and
        // queue return. No new checkout can race this single UI owner.
        if active.tables.is_none() && Arc::strong_count(&self.controls) != 2 {
            active.retiring = true;
            return;
        }
        std::sync::atomic::fence(std::sync::atomic::Ordering::Acquire);
        self.component.deactivate();
        self.active = None;
    }

    fn audio_processor(&mut self) -> Result<Box<dyn PluginProcessor>, PluginError> {
        Ok(Box::new(self.take_processor()?))
    }

    fn params(&self) -> Vec<PluginParamInfo> {
        self.valid_params().iter().map(|p| p.info.clone()).collect()
    }

    fn param_value(&self, id: u32) -> Option<f64> {
        let controller = self.component.controller.as_ref()?;
        self.valid_params().iter().find(|p| p.info.id == id)?;
        // SAFETY: UI thread, validated parameter ID.
        let value = unsafe { controller.getParamNormalized(id) };
        (0.0..=1.0).contains(&value).then_some(value)
    }

    fn param_value_text(&self, id: u32, value: f64) -> Option<String> {
        let controller = self.component.controller.as_ref()?;
        if !(0.0..=1.0).contains(&value) {
            return None;
        }
        self.valid_params().iter().find(|p| p.info.id == id)?;
        let mut text = [0; 128];
        // SAFETY: UI thread, validated input and writable String128.
        (unsafe { controller.getParamStringByValue(id, value, &mut text) } == kResultOk)
            .then(|| wide(&text))
            .filter(|s| !s.is_empty())
    }

    fn set_param(&self, id: u32, value: f64) {
        let _ = self.try_set_param(id, value);
    }

    fn latency_samples(&self) -> u32 {
        self.latency
    }

    fn save_state(&mut self) -> Result<Vec<u8>, PluginError> {
        self.controls.check_parameters()?;
        if self.controls.pending() || self.controls.failed() {
            return Err(PluginError::State(
                "VST3 edits pending or processing failed; retry after processing".into(),
            ));
        }
        state::save(self.component.component(), self.component.controller())
    }

    fn load_state(&mut self, bytes: &[u8]) -> Result<(), PluginError> {
        self.controls.check_parameters()?;
        if self.is_active() {
            return Err(PluginError::AlreadyActivated);
        }
        if self.controls.pending() {
            return Err(PluginError::State("VST3 edits pending".into()));
        }
        state::load(
            self.component.component(),
            self.component.controller(),
            bytes,
        )?;
        // State can add or repurpose buses. Reject incompatible restores
        // here, while the host can still preserve the original blob.
        self.component.validate(self.keyboard.is_some(), 1)?;
        Ok(())
    }

    fn poll_main_thread(&mut self) -> HostRequests {
        if self.active.as_ref().is_some_and(|active| active.retiring) {
            self.deactivate();
        }
        if self.editor.as_mut().is_some_and(|editor| !editor.poll()) {
            self.close_editor();
        }
        let mut requests = self.handler.requests();
        if requests.params_rescan && self.refresh_parameters().is_err() {
            requests.restart = true;
        }
        let edits = self.handler.changes();
        let feedback = self.controls.take_changes();
        if self.controls.parameters_valid() {
            self.changes.extend(edits);
            for change in feedback {
                if let PluginParamChange::Value(id, value) = change {
                    self.update_controller(id, value);
                    if !self.controls.parameters_valid() {
                        self.changes.clear();
                        break;
                    }
                }
                self.changes.push(change);
            }
        }
        requests.restart |= requests.latency_changed || self.controls.failed();
        if requests.restart && self.is_active() {
            // kIoChanged / kLatencyChanged: stop using the old tables at
            // the next segment. The host retires this checkout and compiles
            // with the delay returned by a fresh activation.
            self.controls.suspend(true);
        }
        requests
    }

    fn take_param_changes(&mut self) -> Vec<PluginParamChange> {
        std::mem::take(&mut self.changes)
    }

    fn has_editor(&self) -> bool {
        self.is_editor_open() || self.component.controller().is_some_and(editor::available)
    }

    fn open_editor(&mut self, parent: EditorParent) -> Result<(), PluginError> {
        if self.editor.is_none() {
            let controller = self
                .component
                .controller()
                .ok_or_else(|| PluginError::Unsupported("VST3 has no controller".into()))?;
            self.editor = Some(editor::Editor::open(controller, parent)?);
        }
        Ok(())
    }

    fn close_editor(&mut self) {
        self.editor = None;
    }
}

impl Drop for VstInstance {
    fn drop(&mut self) {
        self.close_editor();
        self.deactivate();
        if !self.is_active() {
            // SAFETY: sole drop site, after last processor access. If a caller
            // drops the instance before retirement, retain the entire COM
            // graph and library instead of unloading under a render plan.
            unsafe { ManuallyDrop::drop(&mut self.component) };
        }
    }
}
