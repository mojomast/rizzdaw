//! Session-local external plugins. Opening a project never loads native code.
use super::*;
use rizz_core::{
    DeviceId, DeviceKind, DeviceSlot, PluginInstanceId as Id, document::Blob, edit::DeviceTarget,
};
use rizz_plugin::{FileKey, PluginDescriptor, ScanCache};
use rizz_plugin_clap::host_service::{PluginHostEvent, PluginHostService, RestoreOutcome};
use rizz_plugin_clap::param_ui::{GenericParam, denormalize_param};
use std::collections::{HashMap, HashSet};

#[path = "plugins/lanes.rs"]
mod lanes;
#[path = "plugins/restart.rs"]
mod restart;

fn validate_param<'a>(
    params: &'a [GenericParam],
    id: u32,
    expected: Option<&GenericParam>,
) -> Result<&'a GenericParam> {
    // Apply the inspector's whole-bank rule again at dispatch, before
    // filtering hidden rows. The host can rescan between paint and press.
    let mut ids = HashSet::with_capacity(params.len());
    ensure!(
        params.iter().all(|p| ids.insert(p.info.id)),
        "Ambiguous plugin parameter ID"
    );
    let live = params
        .iter()
        .find(|p| p.info.id == id)
        .context("Parameter is unavailable")?;
    ensure!(
        live.is_editable()
            && !live.info.is_hidden
            && live.info.min < live.info.max
            && (live.info.max - live.info.min).is_finite()
            && live
                .value
                .is_some_and(|v| (live.info.min..=live.info.max).contains(&v))
            && live.normalized.is_some_and(|v| (0.0..=1.0).contains(&v)),
        "Parameter is unavailable"
    );
    if let Some(before) = expected {
        // Presentation text may change without a parameter change (e.g. tempo).
        ensure!(
            live.info == before.info
                && live.value == before.value
                && live.normalized == before.normalized,
            "Parameter changed elsewhere · review the current value and try again"
        );
    }
    Ok(live)
}

#[cfg(test)]
#[test]
fn inspector_rejects_stale_value_descriptor_and_duplicate_ids() {
    let original = GenericParam {
        info: rizz_core::plugin_api::PluginParamInfo {
            id: 3,
            name: "Mix".into(),
            module: String::new(),
            min: 0.,
            max: 100.,
            default: 50.,
            is_stepped: false,
            is_hidden: false,
            is_read_only: false,
        },
        value: Some(50.),
        value_text: Some("50%".into()),
        normalized: Some(0.5),
    };
    let valid = |live: &GenericParam| {
        validate_param(std::slice::from_ref(live), 3, Some(&original)).is_ok()
    };
    let mut live = original.clone();
    live.value_text = None;
    assert!(valid(&live));
    live.value = Some(49.);
    assert!(!valid(&live));
    live.value = original.value;
    live.info.max = 200.;
    assert!(!valid(&live));
    live.info = original.info.clone();
    live.info.is_hidden = true;
    assert!(!valid(&live));
    assert!(validate_param(&[original.clone(), original.clone()], 3, Some(&original)).is_err());
    live.info.id = 7;
    assert!(validate_param(&[original.clone(), live.clone(), live], 3, Some(&original)).is_err());
    for value in [None, Some(-1.), Some(101.), Some(f64::INFINITY)] {
        let row = GenericParam {
            value,
            ..original.clone()
        };
        assert!(validate_param(std::slice::from_ref(&row), 3, Some(&row)).is_err());
    }
}

pub(super) fn slots(doc: &Document) -> impl Iterator<Item = &DeviceSlot> {
    doc.tracks()
        .iter()
        .flat_map(|t| t.devices())
        .chain(doc.master().devices())
        .map(AsRef::as_ref)
}

struct Activation {
    id: u64,
    next_write: u64,
    reports: ParamReports,
}

/// Immutable snapshot for one inspector bank. Count every native report,
/// including equal values: two reports can undo each other in one poll.
#[derive(Clone, Default)]
pub struct ParamReports(Arc<HashMap<u32, u64>>);

impl ParamReports {
    fn record(&mut self, param: u32) {
        let generation = Arc::make_mut(&mut self.0).entry(param).or_default();
        *generation = generation.wrapping_add(1);
    }

    pub fn same_bank(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub fn guard(&self, stamp: ParamStamp, param: u32) -> ParamGuard {
        ParamGuard {
            stamp,
            param,
            reported: self.0.get(&param).copied().unwrap_or_default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParamGuard {
    stamp: ParamStamp,
    param: u32,
    pub reported: u64,
}

/// Capture alongside the original row. An accepted write consumes the serial
/// even when the old value is still visible and history hasn't changed yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParamStamp {
    pub revision: u64,
    pub activation: u64,
    pub serial: u64,
}

/// Admission to the host only. This identifies one accepted send; it does
/// not certify processing, plugin-side quantization, capture or undo.
#[derive(Debug, PartialEq)]
pub struct ParamQueued {
    pub stamp: ParamStamp,
    pub device: DeviceId,
    pub instance: Id,
    pub param: u32,
    /// Input to set_param, before format-private snapping (VST3 stepCount).
    pub requested_plain: f64,
}

pub(super) struct Rack {
    pub host: PluginHostService,
    // The user authorizes a particular instance from a particular scan,
    // never an arbitrary binary path embedded in a project.
    grants: HashMap<Id, Grant>,
    // Explicit activation must report restore errors to the caller. Automatic
    // restores after history changes can instead leave an effect offline.
    activating: Option<Id>,
    loaded: HashMap<Id, DeviceKind>,
    // UI-side lifetime only. The saved instance ID survives a host restart.
    activations: HashMap<Id, Activation>,
    retiring: HashSet<Id>,
    restart: HashSet<Id>,
    // Only populated during a poll-owned rebuild of the current snapshot.
    // Return the checkout to this host without removing its dirty instance.
    keep_hosted: HashSet<Id>,
    dirty: HashMap<Id, std::time::Instant>,
}
impl Default for Rack {
    fn default() -> Self {
        Self {
            host: PluginHostService::new_with_clap(ScanCache::new()),
            grants: HashMap::new(),
            activating: None,
            loaded: HashMap::new(),
            activations: HashMap::new(),
            retiring: HashSet::new(),
            restart: HashSet::new(),
            keep_hosted: HashSet::new(),
            dirty: HashMap::new(),
        }
    }
}

#[derive(PartialEq, Eq)]
struct Grant {
    plugin: String,
    key: FileKey,
    instrument: bool,
}

fn check(cache: &ScanCache, id: &str) -> Result<Grant> {
    let mut matches = cache.plugins().filter(|d| d.id == id);
    let desc = matches
        .next()
        .context("Scan the folder containing this plugin first")?;
    ensure!(matches.next().is_none(), "Ambiguous plugin ID");
    ensure!(desc.is_supported(), "Requires a supported stereo plugin");
    let key = if desc.is_instrument {
        cache
            .trusted_instrument(id)
            .map_err(anyhow::Error::msg)?
            .clone()
    } else {
        let key = FileKey::from_file(&desc.path)?;
        ensure!(
            cache.lookup(&key).is_some_and(|entry| entry.is_current()),
            "Module changed; rescan first"
        );
        key
    };
    Ok(Grant {
        plugin: id.to_owned(),
        key,
        instrument: desc.is_instrument,
    })
}

impl Rack {
    fn renew_activation(&mut self, id: Id) {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        self.activations.insert(
            id,
            Activation {
                id: NEXT.fetch_add(1, Ordering::Relaxed),
                next_write: 0,
                reports: ParamReports::default(),
            },
        );
    }

    // Only explicit Insert / Activate actions establish main-host consent.
    // Keep the same instance and authorization through history transitions.
    fn approve(&mut self, instance: Id, grant: Grant) -> Result<()> {
        if grant.instrument {
            self.host
                .authorize_instrument(instance, &grant.plugin)
                .map_err(anyhow::Error::msg)?;
        }
        self.grants.insert(instance, grant);
        Ok(())
    }

    fn verify(&self, instance: Id, plugin: &str) -> Result<bool> {
        let grant = self
            .grants
            .get(&instance)
            .context("Plugin authorization expired")?;
        ensure!(
            &check(self.host.cache(), plugin)? == grant,
            "Plugin module changed"
        );
        if grant.instrument {
            ensure!(
                self.host.instrument_authorized(instance, plugin),
                "Instrument authorization expired"
            );
        }
        Ok(grant.instrument)
    }

    // Processor continuity is keyed by instance, not by its saved state. For
    // undo/redo of a blob, first submit a plan without the old processor. Only
    // reinstantiate from the new snapshot after the collector releases it.
    pub fn transition(&self, doc: &Document) -> Option<Document> {
        if self.retiring.is_empty() && self.loaded.is_empty() {
            return None;
        }
        // Reusing the same bus layout permits source/tap moves through one
        // normal plan swap. Adding/removing the physical bus needs the same
        // retirement barrier as replacing the saved processor state.
        let keyed: HashSet<_> = doc
            .tracks()
            .iter()
            .filter_map(|t| rizz_engine::mix::v2::Patch::read(t).ok())
            .flat_map(|p| p.device_keys)
            .filter(|k| doc.track(k.source).is_some())
            .map(|k| k.device)
            .collect();
        let skip: Vec<_> = slots(doc)
            .filter_map(|d| {
                let DeviceKind::Clap { instance, .. } = d.kind() else {
                    return None;
                };
                (self.retiring.contains(instance)
                    || self.restart.contains(instance)
                    || self
                        .host
                        .keyed_activation(*instance)
                        .is_some_and(|active| active != keyed.contains(&d.id()))
                    || self
                        .loaded
                        .get(instance)
                        .is_some_and(|kind| kind != d.kind()))
                .then_some(*instance)
            })
            .collect();
        (!skip.is_empty()).then(|| rizz_engine::plugin_node::without_plugin_instances(doc, skip))
    }

    fn release(&mut self, id: Id) {
        self.activations.remove(&id);
        self.loaded.remove(&id);
        self.restart.remove(&id);
        self.dirty.remove(&id);
        self.host.remove_instance(id);
        self.retiring.insert(id);
    }

    pub fn checkpoint(&self) -> HashSet<Id> {
        self.loaded.keys().copied().collect()
    }
    pub fn rollback(&mut self, previous: &HashSet<Id>) {
        let added: Vec<_> = self
            .loaded
            .keys()
            .copied()
            .filter(|id| !previous.contains(id))
            .collect();
        for id in added {
            self.release(id);
        }
    }
    pub fn prepare(&mut self, doc: &Document) -> Result<()> {
        // Restart and editor changes can arrive in the same host poll. Even
        // during the capture debounce, an unrelated edit can submit a new
        // plan. Check its actual retirement projection before touching the
        // host: retiring a dirty instance would discard its only live state.
        for instance in self.dirty.keys() {
            if self.keep_hosted.contains(instance) {
                continue;
            }
            ensure!(
                self.loaded
                    .get(instance)
                    .is_some_and(|kind| slots(doc).any(|slot| slot.kind() == kind)),
                "Wait for plugin changes before retiring this insert"
            );
        }
        for slot in slots(doc) {
            let DeviceKind::Clap {
                plugin_id,
                plugin_name,
                instance,
                state,
            } = slot.kind()
            else {
                continue;
            };
            let Some(grant) = self.grants.get(instance) else {
                continue;
            };
            ensure!(grant.plugin == *plugin_id, "Plugin identity changed");
            if self.loaded.contains_key(instance) {
                continue;
            }
            // Both CLAP and VST3 effects have an offline passthrough slot.
            // Explicit activation and instrument restoration must still fail.
            let retained_effect = self.activating != Some(*instance) && !grant.instrument;
            let restore = self.verify(*instance, plugin_id).and_then(|_| {
                let outcome = self.host.restore_instance(
                    plugin_id,
                    plugin_name,
                    *instance,
                    state.as_ref().map(Blob::as_bytes),
                );
                if outcome != RestoreOutcome::Restored {
                    self.host.remove_instance(*instance);
                    anyhow::bail!("Could not restore {plugin_name}: {outcome:?}");
                }
                Ok(())
            });
            if let Err(error) = restore {
                if !retained_effect {
                    return Err(error);
                }
                // A rescan/module replacement can race retirement or Undo.
                // Revoke only this prior grant. Compile the saved slot offline
                // with its key, blob and lanes intact. A later scan alone must
                // not authorize a replacement binary or retry a failed restore.
                self.grants.remove(instance);
                continue;
            }
            self.loaded.insert(*instance, slot.kind().clone());
            self.renew_activation(*instance);
        }
        Ok(())
    }
    pub fn validate(&self, doc: &Document, plan: &rizz_engine::RenderPlan) -> Result<()> {
        for slot in slots(doc) {
            if let DeviceKind::Clap {
                instance,
                plugin_name,
                ..
            } = slot.kind()
                && self.loaded.contains_key(instance)
            {
                ensure!(
                    plan.device_available(slot.id()) == Some(true),
                    "Cannot activate {plugin_name}"
                );
            }
        }
        Ok(())
    }
    pub fn retire(&mut self, doc: &Document) {
        let gone: Vec<_> = self
            .loaded
            .keys()
            .copied()
            .filter(|id| !self.keep_hosted.contains(id))
            .filter(|id| {
                !slots(doc)
                    .any(|d| matches!(d.kind(),DeviceKind::Clap{instance,..} if instance==id))
            })
            .collect();
        for id in gone {
            self.release(id);
        }
    }
}

impl DocumentController {
    pub fn plugin_cache(&self) -> &ScanCache {
        self.audio.plugins.host.cache()
    }
    pub fn adopt_scan(&mut self, cache: ScanCache) {
        self.audio.plugins.host.adopt_cache(cache);
    }
    pub fn catalog(&self) -> Vec<&PluginDescriptor> {
        self.plugin_cache().plugins().collect()
    }
    pub fn plugin_live(&self, id: Id) -> bool {
        self.audio.plugins.loaded.contains_key(&id)
    }
    /// Opaque identity for UI gestures. Never bind an inspector to an
    /// instance that is restarting, even if it will keep its editor alive.
    pub fn plugin_activation(&self, id: Id) -> Option<u64> {
        let rack = &self.audio.plugins;
        if !self.plugin_live(id) || rack.restart.contains(&id) || rack.retiring.contains(&id) {
            return None;
        }
        rack.activations.get(&id).map(|a| a.id)
    }
    pub fn plugin_param_stamp(&self, id: Id) -> Option<ParamStamp> {
        Some(ParamStamp {
            activation: self.plugin_activation(id)?,
            revision: self.document_revision(),
            serial: self.audio.plugins.activations.get(&id)?.next_write,
        })
    }
    pub fn plugin_param_reports(&self, id: Id) -> Option<&ParamReports> {
        self.audio.plugins.activations.get(&id).map(|a| &a.reports)
    }
    pub fn effect_key_width(&self, instance: Id) -> Option<usize> {
        let rack = &self.audio.plugins;
        if !self.plugin_live(instance) || rack.restart.contains(&instance) {
            return None;
        }
        rack.host.key_input_width(instance)
    }
    pub(super) fn verify_key_target(&self, slot: &DeviceSlot, instance: Id) -> Result<()> {
        let rack = &self.audio.plugins;
        let DeviceKind::Clap { plugin_id, .. } = slot.kind() else {
            anyhow::bail!("Select an external effect")
        };
        ensure!(
            rack.loaded.get(&instance) == Some(slot.kind())
                && !rack.retiring.contains(&instance)
                && self.audio.plan.device_available(slot.id()) == Some(true)
                && matches!(self.effect_key_width(instance), Some(1 | 2))
                && !rack.verify(instance, plugin_id)?,
            "Activate an effect with one mono or stereo auxiliary input"
        );
        Ok(())
    }
    pub fn offline_inserts(&self) -> usize {
        slots(self.project()).filter(|s|matches!(s.kind(),DeviceKind::Clap{instance,..} if !self.plugin_live(*instance))).count()
    }
    pub fn poll_plugins(&mut self) -> Option<String> {
        let events = self.audio.plugins.host.poll();
        self.receive_plugin_events(events)
    }

    fn receive_plugin_events(&mut self, events: Vec<PluginHostEvent>) -> Option<String> {
        let rack = &mut self.audio.plugins;
        let now = std::time::Instant::now();
        let mut closed = false;
        for event in events {
            match event {
                PluginHostEvent::EditorClosed { instance }
                    if rack.loaded.contains_key(&instance) =>
                {
                    // Runtime counters may change without a user edit. Only
                    // parameter/state notifications should invalidate redo.
                    closed = true;
                }
                PluginHostEvent::RestartRequested { instance }
                | PluginHostEvent::LatencyChanged { instance, .. }
                    if rack.loaded.contains_key(&instance) =>
                {
                    if rack.restart.insert(instance) {
                        // A dirty restart can resume the same hosted component
                        // before the inspector next polls. Invalidate now.
                        rack.renew_activation(instance);
                    }
                }
                PluginHostEvent::ParamValueChanged {
                    instance, param, ..
                } if rack.loaded.contains_key(&instance) => {
                    // Invalidate only that row; the event's value is neither
                    // authoritative readback nor acknowledgement of a send.
                    if let Some(active) = rack.activations.get_mut(&instance) {
                        active.reports.record(param);
                    }
                    rack.dirty.insert(instance, now);
                }
                PluginHostEvent::StateDirty { instance } if rack.loaded.contains_key(&instance) => {
                    rack.dirty.insert(instance, now);
                }
                _ => {}
            }
        }
        let pending = !rack.dirty.is_empty();
        if pending
            && !self.history.in_gesture()
            && rack
                .dirty
                .values()
                .all(|at| now.duration_since(*at) >= std::time::Duration::from_millis(500))
            && let Err(e) = self.commit_plugin_changes()
        {
            if e.is::<rizz_plugin_clap::host_service::PluginHostError>()
                && let Err(restart) = self.retry_dirty_restart()
            {
                return Some(format!("Plugin state pending: {e} · restart: {restart}"));
            }
            return Some(format!("Plugin state pending: {e}"));
        }
        let rack = &mut self.audio.plugins;
        let mut refresh = !rack.restart.is_empty() && rack.dirty.is_empty();
        rack.retiring.retain(|id| {
            if rack.host.instance_plugin_id(*id).is_some() {
                return true;
            }
            refresh |= slots(self.history.current())
                .any(|d| matches!(d.kind(),DeviceKind::Clap{instance,..} if instance==id));
            false
        });
        if refresh {
            if let Err(e) = self.audio.rebuild(self.history.current()) {
                return Some(format!("Plugin offline: {e}"));
            }
            return Some(
                if self.offline_inserts() == 0 {
                    "External plugins ready"
                } else if self.audio.plugins.retiring.is_empty() {
                    "External plugin offline · scan and activate again"
                } else {
                    "Waiting for external plugins"
                }
                .into(),
            );
        }
        if pending && self.audio.plugins.dirty.is_empty() {
            return Some("Plugin changes committed".into());
        }
        closed.then(|| "Editor closed · checking plugin state".into())
    }

    pub fn plugin_editor(&self, instance: Id) -> Option<bool> {
        let host = &self.audio.plugins.host;
        (self.plugin_live(instance) && host.has_editor(instance))
            .then(|| host.is_editor_open(instance))
    }

    pub fn set_plugin_editor(
        &mut self,
        target: DeviceTarget,
        id: DeviceId,
        open: bool,
    ) -> Result<()> {
        let device = slots(self.project())
            .find(|d| d.id() == id)
            .context("Missing device")?;
        let DeviceKind::Clap { instance, .. } = device.kind() else {
            anyhow::bail!("Select a plugin");
        };
        let instance = *instance;
        let current = self
            .plugin_editor(instance)
            .context("No native editor available")?;
        if current == open {
            return Ok(());
        }
        if !open {
            self.audio.plugins.host.close_editor(instance);
            return Ok(());
        }
        self.audio.ensure_ready()?;
        ensure!(
            self.editable_chain(target)?.iter().any(|d| d.id() == id),
            "Plugin chain changed"
        );
        let name = match target {
            DeviceTarget::Master => "Master",
            DeviceTarget::Track(track) => {
                self.project().track(track).context("Track removed")?.name()
            }
        };
        // Use the desktop's service-owned top-level. No borrowed Rune handle
        // escapes an event and all native GUI calls stay on the owner thread.
        self.audio.plugins.host.open_editor(instance, name, None)?;
        Ok(())
    }

    pub fn plugin_editor_open(&self) -> bool {
        self.audio
            .plugins
            .loaded
            .keys()
            .any(|id| self.audio.plugins.host.is_editor_open(*id))
    }
    pub fn needs_plugin_poll(&self) -> bool {
        self.plugins_active() || !self.audio.plugins.retiring.is_empty()
    }
    pub fn plugin_changes_pending(&self) -> bool {
        !self.audio.plugins.dirty.is_empty()
    }
    pub fn commit_plugin_changes(&mut self) -> Result<()> {
        if !self.plugin_changes_pending() {
            return Ok(());
        }
        ensure!(!self.history.in_gesture(), "Finish the current edit");
        let mut next = self.project().clone();
        let mut updates = Vec::new();
        for d in slots(self.project()) {
            let DeviceKind::Clap {
                instance, state, ..
            } = d.kind()
            else {
                continue;
            };
            if !self.audio.plugins.dirty.contains_key(instance) {
                continue;
            }
            let bytes = self
                .audio
                .plugins
                .host
                .capture_state(*instance)?
                .context("Plugin cannot save its current state")?;
            let revised = Some(Blob::new(bytes));
            if *state != revised {
                next = apply(
                    &next,
                    &EditCommand::SetPluginState {
                        device: d.id(),
                        state: revised,
                    },
                )?;
                updates.push(*instance);
            }
        }
        if !updates.is_empty() {
            for d in slots(&next) {
                if let DeviceKind::Clap { instance, .. } = d.kind()
                    && updates.contains(instance)
                {
                    self.audio
                        .plugins
                        .loaded
                        .insert(*instance, d.kind().clone());
                }
            }
            // The active processor already owns this value. Only history needs
            // a new immutable snapshot; no second checkout is required.
            self.history.push("Plugin Change", next);
        }
        self.audio.plugins.dirty.clear();
        Ok(())
    }
    pub fn plugins_active(&self) -> bool {
        !self.audio.plugins.loaded.is_empty()
    }

    // The engine routes v1 MIDI patterns to the first device only. Leave all
    // other clips intact and keep the existing effects behind the instrument.
    fn check_instrument_track(&self, target: DeviceTarget) -> Result<&[Arc<DeviceSlot>]> {
        use super::routing::map_fields;
        use rizz_engine::mix::{Role, v2};
        let DeviceTarget::Track(id) = target else {
            anyhow::bail!("Select a track, not Master")
        };
        let chain = self.editable_chain(target)?;
        let track = self.project().track(id).context("Track missing")?;
        ensure!(
            map_fields(&v2::Patch::read(track).map_err(anyhow::Error::msg)?).role == Role::Track,
            "Select a track, not a bus"
        );
        let fields: serde_json::Value =
            serde_json::from_str(track.passthrough().as_json().unwrap_or("{}"))?;
        ensure!(
            fields.is_object() && fields["locked"] != true && fields["org.rizzdaw.locked"] != true,
            "Track is locked"
        );
        Ok(chain)
    }

    pub fn instrument_target(&self, target: DeviceTarget) -> Result<()> {
        for d in self.check_instrument_track(target)? {
            if let DeviceKind::Clap {
                instance,
                plugin_id,
                ..
            } = d.kind()
            {
                ensure!(
                    !self.audio.plugins.host.is_instrument(*instance)
                        && !self
                            .plugin_cache()
                            .plugins()
                            .any(|p| p.id == *plugin_id && p.is_instrument),
                    "Only one instrument per track"
                );
                ensure!(
                    self.plugin_live(*instance)
                        || self
                            .plugin_cache()
                            .plugins()
                            .any(|p| p.id == *plugin_id && p.is_effect),
                    "Scan existing inserts first"
                );
            }
        }
        Ok(())
    }

    pub fn activate_effect(&mut self, id: DeviceId) -> Result<()> {
        let slot = slots(self.project())
            .find(|s| s.id() == id)
            .context("Select a plugin")?;
        let DeviceKind::Clap {
            instance,
            plugin_id,
            ..
        } = slot.kind()
        else {
            anyhow::bail!("Not an external insert")
        };
        let instance = *instance;
        ensure!(!self.plugin_live(instance), "Already loaded");
        ensure!(
            !self.audio.plugins.retiring.contains(&instance),
            "Waiting for plugin retirement"
        );
        let grant = check(self.plugin_cache(), plugin_id)?;
        if grant.instrument {
            let track = self
                .project()
                .tracks()
                .iter()
                .find(|t| t.devices().first().is_some_and(|d| d.id() == id))
                .context("An instrument must be first on a track")?;
            self.check_instrument_track(DeviceTarget::Track(track.id()))?;
        }
        self.audio.plugins.approve(instance, grant)?;
        self.audio.plugins.activating = Some(instance);
        let result = self.audio.rebuild(self.history.current());
        self.audio.plugins.activating = None;
        if let Err(err) = result {
            self.audio.plugins.grants.remove(&instance);
            return Err(err);
        }
        Ok(())
    }
    pub fn add_effect(&mut self, target: DeviceTarget, plugin_id: &str) -> Result<DeviceId> {
        let index = self.editable_chain(target)?.len();
        let grant = check(self.plugin_cache(), plugin_id)?;
        ensure!(!grant.instrument, "Use Load for instruments");
        self.insert_plugin(target, index, grant)
    }

    pub fn add_instrument(&mut self, target: DeviceTarget, plugin_id: &str) -> Result<DeviceId> {
        self.instrument_target(target)?;
        let grant = check(self.plugin_cache(), plugin_id)?;
        ensure!(grant.instrument, "Select an instrument");
        self.insert_plugin(target, 0, grant)
    }

    fn insert_plugin(
        &mut self,
        target: DeviceTarget,
        index: usize,
        grant: Grant,
    ) -> Result<DeviceId> {
        let plugin_id = grant.plugin.clone();
        let instance = Id::new();
        self.audio.plugins.approve(instance, grant)?;
        let id = DeviceId::new();
        let result = (|| {
            self.audio
                .plugins
                .host
                .instantiate_with_id(&plugin_id, instance)?;
            let state = self
                .audio
                .plugins
                .host
                .capture_state(instance)?
                .context("No serializable plugin state")?;
            let plugin_name = self
                .audio
                .plugins
                .host
                .instance_name(instance)
                .context("Missing plugin name")?;
            let kind = DeviceKind::Clap {
                plugin_id,
                plugin_name,
                instance,
                state: Some(Blob::new(state)),
            };
            self.audio.plugins.loaded.insert(instance, kind.clone());
            self.audio.plugins.renew_activation(instance);
            self.edit(EditCommand::AddDevice {
                target,
                index,
                id,
                kind,
            })
        })();
        if let Err(err) = result {
            self.audio.plugins.grants.remove(&instance);
            self.audio.plugins.release(instance);
            return Err(err);
        }
        Ok(id)
    }
    pub fn change_effect(
        &mut self,
        target: DeviceTarget,
        id: DeviceId,
        enabled: Option<bool>,
    ) -> Result<()> {
        self.commit_plugin_changes()?;
        let device = self
            .editable_chain(target)?
            .iter()
            .find(|d| d.id() == id)
            .context("Missing insert")?;
        ensure!(
            matches!(device.kind(), DeviceKind::Clap { .. }),
            "Select an external plugin"
        );
        if let Some(enabled) = enabled {
            if device.enabled() == enabled {
                return Ok(());
            }
            return self.edit(EditCommand::SetDeviceEnabled {
                device: id,
                enabled,
            });
        }
        ensure!(
            device.passthrough().is_empty()
                && device.params().iter().next().is_none()
                && !self.extensions.params.contains_key(&id),
            "Opaque fields present; use bypass"
        );
        for track in self.project().tracks() {
            let lanes = rizz_engine::automation::Lanes::read(track).map_err(anyhow::Error::msg)?;
            ensure!(
                !lanes.lanes.iter().any(|l| l.device == id),
                "Plugin has automation; use bypass"
            );
        }
        self.edit_device_with_key_unbind(EditCommand::RemoveDevice { device: id }, id, None)
    }
    pub fn effect_params(
        &self,
        instance: Id,
    ) -> Result<Vec<rizz_plugin_clap::param_ui::GenericParam>> {
        Ok(self.audio.plugins.host.generic_params(instance)?)
    }

    pub fn set_effect_param(
        &mut self,
        target: DeviceTarget,
        id: DeviceId,
        param: u32,
        normalized: f64,
    ) -> Result<()> {
        self.write_param(target, id, param, normalized, None)
            .map(|_| ())
    }

    /// Commit a generic inspector gesture against its original snapshot.
    /// Revalidate in the same UI-thread operation as the write: a native
    /// editor can change a parameter without changing the document revision.
    /// Ok(None) means unchanged at generic resolution. A successful setter
    /// can still quantize to the old value in the format adapter.
    pub fn commit_effect_param(
        &mut self,
        target: DeviceTarget,
        id: DeviceId,
        instance: Id,
        guard: ParamGuard,
        before: &GenericParam,
        normalized: f64,
    ) -> Result<Option<ParamQueued>> {
        self.write_param(
            target,
            id,
            before.info.id,
            normalized,
            Some((instance, guard, before)),
        )
    }

    fn write_param(
        &mut self,
        target: DeviceTarget,
        id: DeviceId,
        param: u32,
        normalized: f64,
        expected: Option<(Id, ParamGuard, &GenericParam)>,
    ) -> Result<Option<ParamQueued>> {
        self.audio.ensure_ready()?;
        let device = self
            .editable_chain(target)?
            .iter()
            .find(|d| d.id() == id)
            .context("Missing plugin")?;
        ensure!(device.enabled(), "Enable this insert to edit it");
        let DeviceKind::Clap { instance, .. } = device.kind() else {
            anyhow::bail!("Select an external plugin")
        };
        let instance = *instance;
        ensure!(
            expected.is_none_or(|(owner, ..)| owner == instance),
            "Plugin instance changed"
        );
        let stamp = self
            .plugin_param_stamp(instance)
            .context("Wait for the plugin to become active")?;
        ensure!(
            expected.is_none_or(|(_, original, _)| self
                .plugin_param_reports(instance)
                .is_some_and(|reports| reports.guard(stamp, param) == original)),
            "Plugin gesture expired"
        );
        ensure!(
            (0.0..=1.0).contains(&normalized),
            "Invalid parameter position"
        );
        let params = self.effect_params(instance)?;
        let live = validate_param(&params, param, expected.map(|(_, _, before)| before))?;
        // Use the descriptor we just validated. set_param_normalized would
        // query a second, unchecked bank before doing this same conversion.
        let plain = denormalize_param(&live.info, normalized);
        if expected.is_some() && (live.normalized == Some(normalized) || live.value == Some(plain))
        {
            return Ok(None);
        }
        let next = stamp
            .serial
            .checked_add(1)
            .context("Plugin write serial exhausted")?;
        let rack = &mut self.audio.plugins;
        let active = rack
            .activations
            .get_mut(&instance)
            .context("Plugin gesture expired")?;
        rack.host.set_param(instance, param, plain)?;
        active.next_write = next;
        rack.dirty.insert(instance, std::time::Instant::now());
        Ok(Some(ParamQueued {
            stamp,
            device: id,
            instance,
            param,
            requested_plain: plain,
        }))
    }

    // Explicit save and export require a fresh snapshot even for native
    // editors that don't post state notifications. Runtime-only changes
    // must not create history entries or invalidate redo. Skip offline slots.
    pub(super) fn captured_project(&self) -> Result<Arc<Document>> {
        ensure!(
            !self.plugin_changes_pending() && self.audio.plugins.restart.is_empty(),
            "Wait for plugin changes before taking a snapshot"
        );
        let mut snapshot = self.project().clone();
        for d in slots(self.project()) {
            if let DeviceKind::Clap {
                instance, state, ..
            } = d.kind()
                && self.plugin_live(*instance)
            {
                let bytes = self
                    .audio
                    .plugins
                    .host
                    .capture_state(*instance)?
                    .context("Cannot save live plugin state")?;
                let updated = Some(Blob::new(bytes));
                if *state != updated {
                    snapshot = apply(
                        &snapshot,
                        &EditCommand::SetPluginState {
                            device: d.id(),
                            state: updated,
                        },
                    )?;
                }
            }
        }
        Ok(snapshot)
    }

    pub(super) fn export_host(&self, snapshot: &Document) -> Result<PluginHostService> {
        ensure!(
            !self.plugin_changes_pending() && self.audio.plugins.restart.is_empty(),
            "Wait for plugin changes before exporting"
        );
        ensure!(
            self.offline_inserts() == 0,
            "Activate offline plugins before rendering"
        );
        let mut host = PluginHostService::new_with_clap(self.plugin_cache().clone());
        for slot in slots(self.project()) {
            if let DeviceKind::Clap {
                plugin_id,
                instance,
                ..
            } = slot.kind()
                && self.audio.plugins.verify(*instance, plugin_id)?
            {
                ensure!(
                    self.audio.plugins.host.is_instrument(*instance),
                    "Instrument not active"
                );
                host.authorize_instrument(*instance, plugin_id)
                    .map_err(anyhow::Error::msg)?;
            }
        }
        for report in host.restore_instances_from_document(snapshot) {
            ensure!(
                report.outcome == RestoreOutcome::Restored,
                "Plugin restore failed: {:?}",
                report.outcome
            );
        }
        Ok(host)
    }
}

#[cfg(test)]
#[path = "plugins/key_transitions.rs"]
mod key_transitions;

#[cfg(test)]
mod tests {
    #[cfg(any(windows, target_os = "linux"))]
    mod interop {
        include!("plugins/interop.rs");
    }

    use super::*;
    use rizz_plugin::{CacheEntry, EntryStatus};
    use std::fs;
    struct Dir(PathBuf);
    fn settle(ctl: &mut Controller) -> Result<()> {
        let start = std::time::Instant::now();
        loop {
            let message = ctl.poll_plugins();
            if ctl.offline_inserts() == 0 && !ctl.plugin_changes_pending() {
                return Ok(());
            }
            ensure!(
                start.elapsed().as_secs() < 4,
                "Plugin did not settle: {message:?}"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    #[ignore = "requires RIZZ_TEST_INSTRUMENT pointing to rizz-test-plugin --features instrument"]
    fn approved_instrument_plays_midi_and_requires_fresh_consent() -> Result<()> {
        let root = Dir(std::env::temp_dir().join(format!("rune-pulse-{}", Id::new())));
        fs::create_dir(&root.0)?;
        let path = root.0.join("pulse.clap");
        fs::copy(
            std::env::var_os("RIZZ_TEST_INSTRUMENT").context("RIZZ_TEST_INSTRUMENT")?,
            &path,
        )?;
        let scan = |path: &Path| -> Result<ScanCache> {
            let mut cache = ScanCache::new();
            cache.upsert(CacheEntry {
                key: FileKey::from_file(path)?,
                status: EntryStatus::Ok {
                    plugins: rizz_plugin_clap::scan_one(path)?,
                },
            });
            Ok(cache)
        };
        let cache = scan(&path)?;
        let source = Controller::create(&root.0.join("Keys.rizz"))?;
        let mut ctl = Controller::open(&source, true)?;
        let track = ctl.project().tracks()[0].id();
        let target = DeviceTarget::Track(track);
        let plugin = "org.rizzdaw.test-pulse";
        assert!(ctl.add_instrument(target, plugin).is_err());
        ctl.adopt_scan(cache.clone());
        let bus = ctl.add_mix_bus(rizz_engine::mix::Role::Group)?;
        assert!(
            ctl.add_instrument(DeviceTarget::Track(bus), plugin)
                .is_err()
        );
        assert!(ctl.add_instrument(DeviceTarget::Master, plugin).is_err());
        assert!(ctl.add_effect(target, plugin).is_err());
        let id = ctl.add_instrument(target, plugin)?;
        assert!(ctl.add_instrument(target, plugin).is_err());
        let slot = ctl.project().tracks()[0].devices()[0].clone();
        let DeviceKind::Clap {
            instance,
            state: Some(_),
            ..
        } = slot.kind()
        else {
            anyhow::bail!("Missing pulse state")
        };
        assert!(
            ctl.audio
                .plugins
                .host
                .instrument_authorized(*instance, plugin)
        );
        assert!(ctl.undo()?);
        assert!(!ctl.plugin_live(*instance));
        assert!(ctl.redo()?);
        settle(&mut ctl)?;
        ctl.append_midi(track)?;
        let clip = ctl.project().tracks()[0].clips()[0].clone();
        ctl.add_note(&clip, 0, 60, 100)?;
        ctl.play()?;
        let start = std::time::Instant::now();
        while !ctl
            .telemetry()
            .master
            .is_some_and(|m| m.peak_l > 0.05 && m.peak_r > 0.05)
        {
            ensure!(
                start.elapsed().as_secs() < 4,
                "No live note reached the master"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        ctl.stop()?;
        let saved = ctl.save_copy()?;
        drop(ctl);
        let mut ctl = Controller::open_preserving(&saved, true)?;
        ctl.adopt_scan(cache);
        assert!(
            !ctl.audio
                .plugins
                .host
                .instrument_authorized(*instance, plugin)
        );
        assert!(!ctl.plugin_live(*instance));
        assert!(ctl.export_wav().is_err());
        ctl.activate_effect(id)?;
        assert_eq!(slot.kind(), ctl.project().tracks()[0].devices()[0].kind());
        // Pulse is a constant, opposite-polarity stereo gate, unlike the
        // built-in synth fallback. Check note-on, sustain and note-off.
        let mut wav = hound::WavReader::open(ctl.export_wav()?)?;
        let samples = wav.samples::<f32>().collect::<hound::Result<Vec<_>>>()?;
        assert!(samples[512] > 0.05);
        assert!((samples[512] + samples[513]).abs() < 1e-5);
        assert_eq!(samples[512], samples[1024]);
        assert_eq!(samples[samples.len() / 2], 0.);

        // A rescan under the same plugin ID cannot transfer consent to a
        // different module, even while the old processor is still live.
        let other = root.0.join("replacement.clap");
        fs::copy(path, &other)?;
        ctl.adopt_scan(scan(&other)?);
        assert!(
            !ctl.audio
                .plugins
                .host
                .instrument_authorized(*instance, plugin)
        );
        assert!(ctl.export_wav().is_err());
        Ok(())
    }

    fn fixture_session(variable: &'static str) -> Result<Controller> {
        let path = PathBuf::from(std::env::var_os(variable).context(variable)?);
        let key = FileKey::from_file(&path)?;
        let plugins = rizz_plugin_clap::scan_one(&path)?;
        ensure!(key == FileKey::from_file(&path)?, "Fixture changed");
        let mut cache = ScanCache::new();
        cache.upsert(CacheEntry {
            key,
            status: EntryStatus::Ok { plugins },
        });
        let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let mut ctl = Controller::open_preserving(&source, true)?;
        ctl.adopt_scan(cache);
        Ok(ctl)
    }

    #[test]
    fn one_poll_round_trip_expires_only_the_reported_parameter() -> Result<()> {
        let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let mut ctl = Controller::open_preserving(&source, true)?;
        // Exercise the real poll reducer without loading a native module.
        let instance = Id::new();
        let rack = &mut ctl.audio.plugins;
        rack.loaded.insert(
            instance,
            DeviceKind::Clap {
                instance,
                plugin_id: "org.rizzdaw.test-plugin".into(),
                plugin_name: "Gain".into(),
                state: None,
            },
        );
        rack.renew_activation(instance);
        let stamp = ctl.plugin_param_stamp(instance).unwrap();
        let bank = ctl.plugin_param_reports(instance).unwrap().clone();
        let batch = [0.25, 1.0]
            .into_iter()
            .map(|value| PluginHostEvent::ParamValueChanged {
                instance,
                param: 1,
                value,
            })
            .collect();
        assert!(ctl.receive_plugin_events(batch).is_none());
        let current = ctl.plugin_param_reports(instance).unwrap();
        assert!(ctl.plugin_changes_pending());
        assert_eq!(ctl.plugin_param_stamp(instance), Some(stamp));
        assert!(!bank.same_bank(current));
        assert_eq!(bank.guard(stamp, 1).reported, 0);
        assert_eq!(current.guard(stamp, 1).reported, 2);
        assert_eq!(current.guard(stamp, 3), bank.guard(stamp, 3));
        Ok(())
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    #[ignore = "requires RIZZ_TEST_VST3_FIXTURE pointing to the prebuilt project-owned Gain module"]
    fn vst3_queue_rejection_preserves_the_same_guard_for_retry() -> Result<()> {
        use rizz_audio_io::{
            AudioSettings,
            fake::{FakeBackend, FakeDevice},
        };
        let mut ctl = fixture_session("RIZZ_TEST_VST3_FIXTURE")?;
        // Step only the output driver. The instance, bounded VST3 queue,
        // render plan and processor are the production implementations.
        let driver = FakeBackend::new();
        driver.add_device(FakeDevice::new("step", "Gain queue"));
        driver.set_default(Some("step"));
        ctl.replace_output(Some(AudioSettings::default()), Box::new(driver.clone()))?;
        let target = DeviceTarget::Track(ctl.project().tracks()[0].id());
        let device = ctl.add_effect(target, "vst3:52495a5a465854524741494e00000001")?;
        ctl.play()?;
        driver.render(256).context("Missing output")?;
        let before = ctl.project().clone();
        let slot = slots(&before).find(|d| d.id() == device).unwrap();
        let DeviceKind::Clap { instance, .. } = slot.kind() else {
            unreachable!()
        };
        let instance = *instance;
        for _ in 0..rizz_plugin_clap::PARAM_QUEUE_CAPACITY {
            ctl.audio.plugins.host.set_param(instance, 1, 0.5)?;
        }
        let stamp = ctl.plugin_param_stamp(instance).unwrap();
        let guard = ctl.plugin_param_reports(instance).unwrap().guard(stamp, 1);
        let rows = ctl.effect_params(instance)?;
        let gain = rows.iter().find(|row| row.info.id == 1).unwrap();
        assert_eq!(gain.value, Some(0.5));
        let send = |ctl: &mut Controller| {
            ctl.commit_effect_param(target, device, instance, guard, gain, 0.75)
        };
        assert!(!ctl.plugin_changes_pending());
        let err = send(&mut ctl).unwrap_err();
        assert!(err.is::<rizz_plugin_clap::host_service::PluginHostError>());
        assert!(err.to_string().contains("VST3 parameter queue full"));
        assert_eq!(ctl.plugin_param_stamp(instance), Some(stamp));
        assert!(!ctl.plugin_changes_pending());
        assert!(Arc::ptr_eq(&before, ctl.project()));
        driver.render(256).context("Missing drain callback")?;
        let admitted = send(&mut ctl)?.context("Retry did not enqueue")?;
        assert_eq!(admitted.stamp, stamp);
        assert_eq!(admitted.requested_plain, 0.75);
        assert_eq!(
            ctl.plugin_param_stamp(instance).unwrap().serial,
            stamp.serial + 1
        );
        assert!(ctl.plugin_changes_pending());
        driver.render(256).context("Missing retry callback")?;
        ctl.commit_plugin_changes()?;
        ctl.stop()?;
        Ok(())
    }

    #[test]
    #[ignore = "requires RIZZ_TEST_PLUGIN pointing to the built project-owned CLAP fixture"]
    fn same_id_restart_expires_gain_gesture_without_a_document_edit() -> Result<()> {
        let mut ctl = fixture_session("RIZZ_TEST_PLUGIN")?;
        let target = DeviceTarget::Track(ctl.project().tracks()[0].id());
        let device = ctl.add_effect(target, "org.rizzdaw.test-plugin")?;
        let before = ctl.project().clone();
        let slot = slots(&before).find(|d| d.id() == device).unwrap();
        let DeviceKind::Clap { instance, .. } = slot.kind() else {
            unreachable!()
        };
        let instance = *instance;
        let stamp = ctl.plugin_param_stamp(instance).unwrap();
        let reports = ctl.plugin_param_reports(instance).unwrap().clone();
        let rows = ctl.effect_params(instance)?;
        let gain = rows.iter().find(|row| row.info.id == 1).unwrap();
        let action = rows.iter().find(|row| row.info.id == 3).unwrap();
        // 0.01 * 7 rounds to zero: no queue admission or dirty debounce.
        assert!(
            ctl.commit_effect_param(
                target,
                device,
                instance,
                reports.guard(stamp, 3),
                action,
                0.01
            )?
            .is_none()
        );
        assert_eq!(ctl.plugin_param_stamp(instance), Some(stamp));
        assert!(!ctl.plugin_changes_pending());

        // Drive the fixture's RequestRestart through the real processor. No
        // controller send, dirty mark, undo or selection change to mask a bug.
        ctl.play()?;
        ctl.audio.plugins.host.set_param(instance, 3, 1.)?;
        let start = std::time::Instant::now();
        while ctl.plugin_activation(instance) == Some(stamp.activation) {
            let status = ctl.poll_plugins();
            ensure!(
                start.elapsed().as_secs() < 4,
                "Restart not observed: {status:?}"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        settle(&mut ctl)?;
        let fresh = ctl
            .plugin_param_stamp(instance)
            .context("Fixture did not reactivate")?;
        assert_ne!(fresh.activation, stamp.activation);
        assert_eq!(fresh.serial, stamp.serial);
        assert_eq!(fresh.revision, stamp.revision);
        assert!(Arc::ptr_eq(&before, ctl.project()));
        let err = ctl
            .commit_effect_param(
                target,
                device,
                instance,
                reports.guard(stamp, 1),
                gain,
                0.75,
            )
            .unwrap_err();
        assert!(err.to_string().contains("gesture expired"));
        assert!(!ctl.plugin_changes_pending());
        let current = ctl.plugin_param_reports(instance).unwrap().clone();

        // A host-side gain change can also race dispatch *within* the new
        // activation. Wait for the fixture to expose a different readback,
        // without using a controller write to invalidate the serial.
        ctl.audio.plugins.host.set_param(instance, 1, 1.5)?;
        let start = std::time::Instant::now();
        let changed = loop {
            let rows = ctl.effect_params(instance)?;
            let row = rows.into_iter().find(|row| row.info.id == 1).unwrap();
            if row.value == Some(1.5) {
                break row;
            }
            ensure!(start.elapsed().as_secs() < 4, "No gain readback");
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        let err = ctl
            .commit_effect_param(
                target,
                device,
                instance,
                current.guard(fresh, 1),
                gain,
                0.125,
            )
            .unwrap_err();
        assert!(err.to_string().contains("changed elsewhere"));
        assert_eq!(ctl.plugin_param_stamp(instance), Some(fresh));
        assert!(!ctl.plugin_changes_pending());

        // One native batch leaves the gain readback exactly where it began.
        // No inspector refresh, timestamp change or history push between reports.
        let batch = [0.25, 1.5]
            .into_iter()
            .map(|value| PluginHostEvent::ParamValueChanged {
                instance,
                param: 1,
                value,
            })
            .collect();
        assert!(ctl.receive_plugin_events(batch).is_none());
        let after = ctl.plugin_param_reports(instance).unwrap().clone();
        assert_eq!(
            after.guard(fresh, 1).reported,
            current.guard(fresh, 1).reported + 2
        );
        assert_eq!(after.guard(fresh, 3), current.guard(fresh, 3));
        assert_eq!(ctl.plugin_param_stamp(instance), Some(fresh));
        let dirty = ctl.audio.plugins.dirty.clone();
        let err = ctl
            .commit_effect_param(
                target,
                device,
                instance,
                current.guard(fresh, 1),
                &changed,
                0.125,
            )
            .unwrap_err();
        assert!(err.to_string().contains("gesture expired"));
        assert_eq!(ctl.audio.plugins.dirty, dirty);
        assert!(
            ctl.commit_effect_param(
                target,
                device,
                instance,
                current.guard(fresh, 3),
                action,
                0.01
            )?
            .is_none()
        );
        let queued = ctl
            .commit_effect_param(
                target,
                device,
                instance,
                after.guard(fresh, 1),
                &changed,
                0.125,
            )?
            .unwrap();
        assert_eq!(queued.stamp, fresh);
        settle(&mut ctl)?;
        ctl.stop()?;
        let rows = ctl.effect_params(instance)?;
        assert_eq!(
            rows.iter().find(|row| row.info.id == 1).unwrap().value,
            Some(0.25)
        );
        Ok(())
    }

    #[test]
    #[ignore = "requires RIZZ_TEST_PLUGIN pointing to the built project-owned CLAP fixture"]
    fn approved_effect_survives_reopen_and_reactivation() -> Result<()> {
        let root = Dir(std::env::temp_dir().join(format!("rune-host-{}", Id::new())));
        fs::create_dir(&root.0)?;
        let path = root.0.join("effect.clap");
        fs::copy(
            std::env::var_os("RIZZ_TEST_PLUGIN").context("RIZZ_TEST_PLUGIN")?,
            &path,
        )?;
        let plugins = rizz_plugin_clap::scan_one(&path)?;
        let mut cache = ScanCache::new();
        cache.upsert(CacheEntry {
            key: FileKey::from_file(&path)?,
            status: EntryStatus::Ok { plugins },
        });
        let source = Controller::create(&root.0.join("Fixture.rizz"))?;
        let mut ctl = Controller::open(&source, true)?;
        let track = ctl.project().tracks()[0].id();
        ctl.import_audio(
            &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/afterglow/break.wav"),
            track,
            0,
        )?;
        let target = DeviceTarget::Track(track);
        let plugin = "org.rizzdaw.test-plugin";
        assert!(ctl.add_effect(target, plugin).is_err());
        ctl.adopt_scan(cache.clone());
        let id = ctl.add_effect(target, plugin)?;
        let slot = ctl.project().tracks()[0].devices()[0].clone();
        let DeviceKind::Clap { instance, .. } = slot.kind() else {
            unreachable!()
        };
        assert!(ctl.plugin_live(*instance));
        assert!(!ctl.effect_params(*instance)?.is_empty());
        if std::env::var_os("RIZZ_TEST_EDITOR").is_some() {
            assert_eq!(ctl.plugin_editor(*instance), Some(false));
            ctl.set_plugin_editor(target, id, true)?;
            assert_eq!(ctl.plugin_editor(*instance), Some(true));
            ctl.set_plugin_editor(target, id, false)?;
            assert_eq!(ctl.plugin_editor(*instance), Some(false));
            settle(&mut ctl)?;
            assert_eq!(slot.kind(), ctl.project().tracks()[0].devices()[0].kind());
        }
        ctl.change_effect(target, id, Some(false))?;
        ctl.undo()?;
        assert!(ctl.project().tracks()[0].devices()[0].enabled());
        let saved = ctl.save_copy()?;
        drop(ctl);
        let mut ctl = Controller::open_preserving(&saved, true)?;
        assert_eq!(ctl.offline_inserts(), 1);
        assert!(ctl.activate_effect(id).is_err());
        assert!(ctl.export_wav().is_err());
        ctl.adopt_scan(cache);
        ctl.activate_effect(id)?;
        assert_eq!(ctl.offline_inserts(), 0);
        assert_eq!(slot.kind(), ctl.project().tracks()[0].devices()[0].kind());
        assert!(ctl.export_wav()?.metadata()?.len() > 44);
        ctl.change_effect(target, id, None)?;
        assert!(ctl.project().tracks()[0].devices().is_empty());
        assert!(ctl.undo()?);
        settle(&mut ctl)?;
        assert!(ctl.plugin_live(*instance));
        assert!(ctl.redo()?);
        assert!(ctl.undo()?);
        settle(&mut ctl)?;
        ctl.play()?;
        ctl.set_effect_param(target, id, 1, 0.125)?;
        assert!(ctl.save_copy().is_err());
        settle(&mut ctl)?;
        let gain = |ctl: &Controller| {
            ctl.effect_params(*instance)
                .unwrap()
                .into_iter()
                .find(|p| p.info.id == 1)
                .unwrap()
                .value
        };
        assert_eq!(gain(&ctl), Some(0.25));
        assert!(ctl.undo()?);
        settle(&mut ctl)?;
        assert_eq!(gain(&ctl), Some(1.));
        assert!(ctl.redo()?);
        settle(&mut ctl)?;
        assert_eq!(gain(&ctl), Some(0.25));
        let updated = ctl.save_copy()?;
        let cache = ctl.plugin_cache().clone();
        drop(ctl);
        let mut ctl = Controller::open_preserving(&updated, true)?;
        ctl.adopt_scan(cache);
        ctl.activate_effect(id)?;
        assert_eq!(gain(&ctl), Some(0.25));
        Ok(())
    }

    // Commercial matrix probe: point RIZZ_TEST_VST3_EFFECT at an installed
    // supported stereo VST3 (the Windows verification machine uses TDR Nova).
    // Exercises scan, insert, live render params, reopen and reactivation
    // through the same controller path as the project-owned fixture.
    #[test]
    #[ignore = "requires RIZZ_TEST_VST3_EFFECT pointing to an installed commercial VST3"]
    fn commercial_vst3_effect_activates_and_reopens() -> Result<()> {
        let module = PathBuf::from(
            std::env::var_os("RIZZ_TEST_VST3_EFFECT").context("RIZZ_TEST_VST3_EFFECT")?,
        );
        let plugins = rizz_plugin_clap::scan_one(&module)?;
        let desc = plugins
            .iter()
            .find(|d| !d.is_instrument && d.is_supported())
            .context("no supported effect in module")?;
        let plugin = desc.id.clone();
        let mut cache = ScanCache::new();
        cache.upsert(CacheEntry {
            key: FileKey::from_file(&module)?,
            status: EntryStatus::Ok { plugins },
        });
        let root = Dir(std::env::temp_dir().join(format!("rune-comm-{}", Id::new())));
        fs::create_dir(&root.0)?;
        let source = Controller::create(&root.0.join("Commercial.rizz"))?;
        let mut ctl = Controller::open(&source, true)?;
        let track = ctl.project().tracks()[0].id();
        ctl.import_audio(
            &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/afterglow/break.wav"),
            track,
            0,
        )?;
        let target = DeviceTarget::Track(track);
        ctl.adopt_scan(cache.clone());
        let id = ctl.add_effect(target, &plugin)?;
        let slot = ctl.project().tracks()[0].devices()[0].clone();
        let DeviceKind::Clap { instance, .. } = slot.kind() else {
            unreachable!()
        };
        assert!(ctl.plugin_live(*instance));
        assert!(!ctl.effect_params(*instance)?.is_empty());
        ctl.play()?;
        settle(&mut ctl)?;
        let saved = ctl.save_copy()?;
        let cache = ctl.plugin_cache().clone();
        drop(ctl);
        let mut ctl = Controller::open_preserving(&saved, true)?;
        assert_eq!(ctl.offline_inserts(), 1);
        ctl.adopt_scan(cache);
        ctl.activate_effect(id)?;
        assert_eq!(ctl.offline_inserts(), 0);
        assert!(ctl.plugin_live(*instance));
        assert!(ctl.export_wav()?.metadata()?.len() > 44);
        if std::env::var_os("RIZZ_TEST_EDITOR").is_some() {
            ctl.set_plugin_editor(target, id, true)?;
            assert_eq!(ctl.plugin_editor(*instance), Some(true));
            settle(&mut ctl)?;
            ctl.set_plugin_editor(target, id, false)?;
            assert_eq!(ctl.plugin_editor(*instance), Some(false));
        }
        Ok(())
    }
}
