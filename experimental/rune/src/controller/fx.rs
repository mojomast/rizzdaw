//! Built-in inserts. Resolve the owner again at edit time; a stale selection must
//! never move a device between chains or bypass a frozen track's lock.

use std::sync::Arc;

use anyhow::{Context, Result, bail, ensure};
use rizz_core::edit::{DeviceTarget, EditCommand};
use rizz_core::params::find_param;
use rizz_core::{BuiltinKind, DeviceId, DeviceKind, DeviceSlot, Document, TrackId};
use rizz_dsp::builtin_params;
use rizz_engine::{automation::Lanes, freeze, mix::v2, mix::validate_graph};

use super::DocumentController;

/// A configured steady-state ceiling before the master fader, never an
/// observation of programme level or an assurance about rendered peaks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MasterCeiling {
    Absent,
    Bypassed,
    FollowedByFx,
    Unavailable,
    Variable,
    Fixed(f32),
}

impl DocumentController {
    pub fn master_ceiling(&self) -> MasterCeiling {
        let mut bypassed = false;
        let mut downstream = false;
        for slot in self.project().master().devices().iter().rev() {
            if !matches!(slot.kind(), DeviceKind::Builtin(BuiltinKind::Limiter)) {
                downstream |= slot.enabled();
                continue;
            }
            if !slot.enabled() {
                bypassed = true;
                continue;
            }
            if downstream {
                return MasterCeiling::FollowedByFx;
            }
            let id = slot.id();
            let plan = &self.audio.plan;
            let key = "ceiling_db";
            if plan.device_available(id) != Some(true) {
                return MasterCeiling::Unavailable;
            }
            match plan.builtin_param_automated(id, key) {
                None => return MasterCeiling::Unavailable,
                Some(true) => return MasterCeiling::Variable,
                Some(false) => {}
            }
            if self.builtin_modulation_range(id, key).is_some() {
                return MasterCeiling::Variable;
            }
            let Some((_, desc)) = find_param(builtin_params(BuiltinKind::Limiter), key) else {
                return MasterCeiling::Unavailable;
            };
            return MasterCeiling::Fixed(
                desc.clamp(slot.params().get(key).unwrap_or(desc.default)),
            );
        }
        if bypassed {
            MasterCeiling::Bypassed
        } else {
            MasterCeiling::Absent
        }
    }

    pub(super) fn editable_chain(&self, target: DeviceTarget) -> Result<&[Arc<DeviceSlot>]> {
        match target {
            DeviceTarget::Master => Ok(self.project().master().devices()),
            DeviceTarget::Track(id) => {
                let track = self.project().track(id).context("Track no longer exists")?;
                freeze::ensure_editable(track).map_err(anyhow::Error::msg)?;
                Ok(track.devices())
            }
        }
    }

    fn builtin_slot(
        &self,
        target: DeviceTarget,
        device: DeviceId,
    ) -> Result<(usize, &DeviceSlot, BuiltinKind)> {
        let (index, slot) = self
            .editable_chain(target)?
            .iter()
            .enumerate()
            .find(|(_, slot)| slot.id() == device)
            .context("Device not found in this chain")?;
        let DeviceKind::Builtin(kind) = slot.kind() else {
            bail!("External devices are read-only");
        };
        Ok((index, slot, *kind))
    }

    /// Locate a built-in in whichever chain currently owns it. `MoveDevice`'s
    /// target is the destination chain, so unlike the same-chain convenience
    /// path above, cross-chain moves cannot use the destination as proof of
    /// the current owner.
    fn builtin_location(&self, device: DeviceId) -> Result<(DeviceTarget, usize, BuiltinKind)> {
        let mut found = None;
        for (target, slots) in [(DeviceTarget::Master, self.project().master().devices())]
            .into_iter()
            .chain(
                self.project()
                    .tracks()
                    .iter()
                    .map(|track| (DeviceTarget::Track(track.id()), track.devices())),
            )
        {
            if let Some(index) = slots.iter().position(|slot| slot.id() == device) {
                ensure!(found.is_none(), "Device id appears in multiple chains");
                found = Some((target, index, slots[index].clone()));
            }
        }
        let (target, index, slot) = found.context("Device not found in this chain")?;
        self.editable_chain(target)?;
        let DeviceKind::Builtin(kind) = slot.kind() else {
            bail!("External devices are read-only");
        };
        Ok((target, index, *kind))
    }

    /// Apply a device removal or chain move together with removal of that
    /// device's key binding on its original track. Unlike a begin/end gesture
    /// pair this produces one history entry: undo and redo atomically restore
    /// or remove both the device and the binding, and a validation/audio-plan
    /// failure leaves the current document untouched.
    pub(super) fn edit_device_with_key_unbind(
        &mut self,
        command: EditCommand,
        device: DeviceId,
        destination: Option<DeviceTarget>,
    ) -> Result<()> {
        let doc = self.project().clone();
        let Some((owner_index, owner)) = doc.tracks().iter().enumerate().find(|(_, track)| {
            destination != Some(DeviceTarget::Track(track.id()))
                && track.devices().iter().any(|slot| slot.id() == device)
        }) else {
            return self.edit(command);
        };
        let mut patch = v2::Patch::read(owner).map_err(anyhow::Error::msg)?;
        if !patch.device_keys.iter().any(|key| key.device == device) {
            return self.edit(command);
        }
        let slot = owner
            .devices()
            .iter()
            .find(|slot| slot.id() == device)
            .context("Key device removed")?;
        self.guard_device_key(owner.id(), slot)?;
        patch.disconnect_key(device);
        let unbound = patch.apply(owner).map_err(anyhow::Error::msg)?;
        let mut tracks = doc.tracks().to_vec();
        tracks[owner_index] = Arc::new(unbound);
        let intermediate = Arc::new(doc.as_ref().clone().with_tracks(tracks));
        let next = rizz_core::edit::apply(&intermediate, &command)?;
        validate_graph(&next).map_err(anyhow::Error::msg)?;
        self.audio.rebuild(&next)?;
        self.history.push(command.label(), next);
        Ok(())
    }

    pub fn insert_builtin(
        &mut self,
        target: DeviceTarget,
        index: usize,
        kind: BuiltinKind,
    ) -> Result<DeviceId> {
        // Reserved wire IDs have no processor in this build configuration.
        // The menu filters them through available_builtins; reject them here
        // as well so browser drops, agent edits and any non-menu path cannot
        // insert a device that can never render.
        ensure!(
            !rizz_dsp::builtin_params(kind).is_empty(),
            "Device is not available in this build"
        );
        self.editable_chain(target)?;
        let id = DeviceId::new();
        self.edit(EditCommand::AddDevice {
            target,
            index,
            id,
            kind: DeviceKind::Builtin(kind),
        })?;
        Ok(id)
    }

    /// `target` is the destination chain and `index` the final position after
    /// removal. Same-chain moves keep their key binding; moving away from the
    /// owning track atomically unbinds it with the move.
    pub fn move_builtin(
        &mut self,
        target: DeviceTarget,
        device: DeviceId,
        index: usize,
    ) -> Result<()> {
        let (source, old, ..) = self.builtin_location(device)?;
        self.editable_chain(target)?;
        if target == source && index == old {
            return self.audio.ensure_ready();
        }
        self.edit_device_with_key_unbind(
            EditCommand::MoveDevice {
                device,
                target,
                index,
            },
            device,
            Some(target),
        )
    }

    pub fn remove_builtin(&mut self, target: DeviceTarget, device: DeviceId) -> Result<()> {
        let (_, slot, kind) = self.builtin_slot(target, device)?;
        // Unknown fields belong to the slot, so deleting it would also drop
        // them at the next save. Unknown numeric keys may be in ParamValues.
        ensure!(
            slot.passthrough().is_empty()
                && slot
                    .params()
                    .iter()
                    .all(|(key, _)| find_param(builtin_params(kind), key).is_some()),
            "Device contains unrecognized data · bypass it instead"
        );
        // Master lanes can be stored on a track too. Never strand a lane.
        for track in self.project().tracks() {
            let automation = Lanes::read(track).map_err(anyhow::Error::msg)?;
            ensure!(
                !automation.lanes.iter().any(|lane| lane.device == device),
                "Device has automation · bypass it instead"
            );
        }
        self.edit_device_with_key_unbind(EditCommand::RemoveDevice { device }, device, None)
    }

    pub fn set_builtin_enabled(
        &mut self,
        target: DeviceTarget,
        device: DeviceId,
        enabled: bool,
    ) -> Result<()> {
        let (_, slot, _) = self.builtin_slot(target, device)?;
        if slot.enabled() == enabled {
            return self.audio.ensure_ready();
        }
        self.edit(EditCommand::SetDeviceEnabled { device, enabled })
    }

    /// Roll back a live drag before `end_gesture`. Writing the default on
    /// cancellation would materialize an absent key and invalidate redo.
    pub fn cancel_builtin_drag(
        &mut self,
        start: &Arc<Document>,
        device: DeviceId,
        key: &str,
    ) -> Result<()> {
        if !self.history.in_gesture() || Arc::ptr_eq(start, self.project()) {
            return Ok(());
        }
        let previous = self
            .history
            .clone()
            .undo()
            .context("Gesture already ended")?;
        ensure!(Arc::ptr_eq(&previous, start), "Gesture changed during drag");
        let slot = previous
            .tracks()
            .iter()
            .flat_map(|t| t.devices())
            .chain(previous.master().devices())
            .find(|d| d.id() == device)
            .context("Device no longer present")?;
        let DeviceKind::Builtin(kind) = slot.kind() else {
            bail!("Expected built-in device");
        };
        let (_, desc) = find_param(builtin_params(*kind), key).context("Unknown parameter")?;
        let value = slot.params().get(key).unwrap_or(desc.default);
        if !self.audio.write_param(device, key, value) {
            self.audio.rebuild(&previous)?;
        }
        self.history.push("Cancel adjustment", previous);
        Ok(())
    }

    /// Plain descriptor units, including exact choice indices. Do not replace an
    /// uninterpreted token stored under a key this version happens to recognize.
    pub fn set_builtin_param(
        &mut self,
        target: DeviceTarget,
        device: DeviceId,
        key: &str,
        value: f32,
    ) -> Result<()> {
        let (_, slot, kind) = self.builtin_slot(target, device)?;
        let (_, desc) =
            find_param(builtin_params(kind), key).context("Unknown device parameter")?;
        ensure!(
            !self
                .extensions()
                .params
                .get(&device)
                .is_some_and(|raw| raw.contains_key(key)),
            "Unrecognized saved value · parameter is read-only"
        );
        ensure!(
            value.is_finite() && desc.clamp(value) == value,
            "Invalid value for {}",
            desc.name
        );
        if slot.params().get(key).unwrap_or(desc.default) == value {
            return self.audio.ensure_ready();
        }
        self.edit(EditCommand::SetParam {
            device,
            key: key.into(),
            value,
        })
    }

    /// The fixed detector choice, not a reading of its input. Pump has no
    /// selector. Never substitute a descriptor default for an opaque value or
    /// present an automated base as the current choice.
    pub fn external_key_setting(&self, owner: TrackId, device: DeviceId) -> Option<bool> {
        let (_, slot, kind) = self.builtin_slot(DeviceTarget::Track(owner), device).ok()?;
        let (_, desc) = find_param(builtin_params(kind), "key")?;
        let plan = &self.audio.plan;
        if desc.choices != ["internal", "external"]
            || !slot.enabled()
            || plan.device_available(device) != Some(true)
            || plan.builtin_param_automated(device, "key") != Some(false)
            || self.builtin_modulation_range(device, "key").is_some()
            || self
                .extensions()
                .params
                .get(&device)
                .is_some_and(|raw| raw.contains_key("key"))
        {
            return None;
        }
        match slot.params().get("key").unwrap_or(desc.default) {
            0. => Some(false),
            1. => Some(true),
            _ => None,
        }
    }

    /// Change only the detector on an existing assignment. Routing and its tap
    /// stay intact, including when the musician switches back to Internal.
    pub fn set_key_detector(
        &mut self,
        revision: u64,
        owner: TrackId,
        device: DeviceId,
        external: bool,
    ) -> Result<()> {
        ensure!(revision == self.document_revision(), "Key routing changed");
        let target = DeviceTarget::Track(owner);
        let (_, slot, _) = self.builtin_slot(target, device)?;
        self.guard_device_key(owner, slot)?;
        let doc = self.project();
        let patch = v2::Patch::read(doc.track(owner).context("Missing channel")?)
            .map_err(anyhow::Error::msg)?;
        ensure!(
            patch
                .device_keys
                .iter()
                .any(|k| k.device == device && k.source != owner && doc.track(k.source).is_some()),
            "Choose a key source first"
        );
        ensure!(
            self.external_key_setting(owner, device).is_some(),
            "Detector setting unavailable"
        );
        self.set_builtin_param(target, device, "key", if external { 1. } else { 0. })
    }

    /// Real normalized modulation travel `[low, applied base, high]` from the
    /// pinned render plan. This is M2 display metadata, not a UI-side depth
    /// estimate: absent, invalid, disabled, external, or unmodulated targets
    /// return `None`, exactly as required for omitting decorative range rings.
    pub fn builtin_modulation_range(&self, device: DeviceId, key: &str) -> Option<[f32; 3]> {
        self.audio.plan.modulation_range(device, key)
    }

    /// Last observed normalized modulation target, or `None` whenever the
    /// reading cannot represent audible playback: the playback engine has not
    /// acknowledged the pinned plan's generation (never rendered, mid-edit
    /// submission, or replacement in flight), the device is bypassed or has no
    /// live instance, the span is invalid, or no target was ever rendered at
    /// the current base. The rolling receipt separates live writes from stale
    /// ones across seeks and plan swaps by construction, so no positional
    /// margin or generation comparison is needed here. Submission of a plan
    /// is never sufficient for display.
    pub fn builtin_modulation_observed(&self, device: DeviceId, key: &str) -> Option<f32> {
        let reading = self
            .audio
            .handle
            .live_modulation(&self.audio.plan, device, key)?;
        let plain = reading.target_plain?;
        plain.is_finite().then(|| reading.desc.normalize(plain))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::{
        fs,
        path::{Path, PathBuf},
    };

    struct Folder(PathBuf);

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Shared fixture: Afterglow with an LFO-modulated compressor on track 1.
    fn modulated_fixture(tag: &str) -> Result<(Folder, PathBuf, DeviceId)> {
        let dir = Folder(
            std::env::temp_dir().join(format!("fx-obs-{tag}-{}", rizz_core::ProjectId::new())),
        );
        fs::create_dir(&dir.0)?;
        let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/afterglow");
        for file in [
            "Afterglow.rizz.json",
            "break.wav",
            "sub.wav",
            "chords.wav",
            "glass.wav",
        ] {
            fs::copy(example.join(file), dir.0.join(file))?;
        }
        let path = dir.0.join("Afterglow.rizz.json");
        let mut file: Value = serde_json::from_slice(&fs::read(&path)?)?;
        let device = DeviceId::new();
        file["project"]["tracks"][1]["devices"] = json!([{
            "type": "builtin.compressor",
            "enabled": true,
            "id": device.to_string(),
        }]);
        file["project"]["tracks"][1][rizz_engine::modulators::KEY] = json!({
            "version": 1,
            "modulators": [{
                "slot": 0,
                "source": { "type": "lfo", "sync": "1/4", "retrigger": "transport", "shape": "sine" },
                "targets": [{ "device": device.to_string(), "param": "threshold_db", "depth": 0.25, "polarity": "bipolar" }],
            }],
        });
        fs::write(&path, serde_json::to_vec(&file)?)?;
        Ok((dir, path, device))
    }

    fn poll_observed(
        ctl: &DocumentController,
        device: DeviceId,
        within: std::time::Duration,
    ) -> Option<f32> {
        let deadline = std::time::Instant::now() + within;
        loop {
            if let Some(v) = ctl.builtin_modulation_observed(device, "threshold_db") {
                return Some(v);
            }
            if std::time::Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    /// Deterministic driven playback for the modulation fixture: a fake
    /// backend renders exactly when the test drives it, so ordering
    /// assertions are never timing races.
    fn fake_modulated_controller(
        tag: &str,
    ) -> Result<(
        Folder,
        DocumentController,
        rizz_audio_io::fake::FakeBackend,
        DeviceId,
    )> {
        use rizz_audio_io::fake::{FakeBackend, FakeDevice};

        let (dir, path, device) = modulated_fixture(tag)?;
        let loaded = crate::controller::project::load(&path)?;
        let backend = FakeBackend::new();
        backend.add_device(FakeDevice::new("test", "Test"));
        backend.set_default(Some("test"));
        let mut warnings = Vec::new();
        let audio = crate::controller::Audio::with_backend(
            &loaded.document,
            &path,
            false,
            &mut warnings,
            Box::new(backend.clone()),
        )?;
        let ctl = DocumentController {
            auto_crossfade: false,
            import_remaining: 256 << 20,
            audio,
            history: crate::controller::History::new(loaded.document.clone()),
            source: std::path::absolute(&path)?,
            extensions: loaded.extensions,
            warnings,
            browser_import: None,
            forge_job: None,
        };
        Ok((dir, ctl, backend, device))
    }

    fn drive_until_observed(
        ctl: &DocumentController,
        backend: &rizz_audio_io::fake::FakeBackend,
        device: DeviceId,
        renders: usize,
    ) -> bool {
        for _ in 0..renders {
            let _ = backend.render(512);
            if ctl
                .builtin_modulation_observed(device, "threshold_db")
                .is_some()
            {
                return true;
            }
        }
        false
    }

    #[test]
    fn modulation_observed_requires_an_acknowledged_rendered_plan() -> Result<()> {
        let (_dir, path, device) = modulated_fixture("ack")?;
        let mut ctl = DocumentController::open(&path, true)?;
        assert!(
            ctl.builtin_modulation_range(device, "threshold_db")
                .is_some()
        );
        ctl.play()?;
        let value = poll_observed(&ctl, device, std::time::Duration::from_secs(5))
            .expect("observed marker never appeared on the acknowledged plan");
        assert!((0.0..=1.0).contains(&value), "normalized reading in range");
        Ok(())
    }

    #[test]
    fn modulation_observed_hides_through_same_plan_seek_padding() -> Result<()> {
        // Linux review of 07a0be44: `playing` stays true across a seek and the
        // plan generation is unchanged, but the observation mailbox retains the
        // pre-seek write through the compensation padding. The marker must hide
        // from the seek command until the playhead rolls past the latency+block
        // margin, then reappear once spans render at the new position. No fixed
        // frame counts are asserted — only ordering and eventual re-admission.
        let (_dir, path, device) = modulated_fixture("seek")?;
        let mut ctl = DocumentController::open(&path, true)?;
        ctl.play()?;
        assert!(
            poll_observed(&ctl, device, std::time::Duration::from_secs(5)).is_some(),
            "marker never appeared during initial playback"
        );
        // Seek forward within the same plan. The margin is the plan's output
        // latency plus two blocks, so the marker must be absent immediately.
        ctl.seek(960 * 8)?;
        assert!(
            ctl.builtin_modulation_observed(device, "threshold_db")
                .is_none(),
            "pre-seek observation still displayed inside the padding window"
        );
        // The position margin self-clears: once playback rolls past it, spans
        // at the new position repopulate the mailbox and the marker returns.
        assert!(
            poll_observed(&ctl, device, std::time::Duration::from_secs(5)).is_some(),
            "marker never returned after the padding window closed"
        );
        Ok(())
    }

    #[test]
    fn two_edits_before_one_callback_hide_observed_until_acknowledged() -> Result<()> {
        // Linux review of 07a0be44, second case: two rapid plan submissions
        // within one callback interval. The fake backend renders only when
        // driven, so no acknowledgment can happen before the first drive —
        // the pending-interval absence is deterministic, never a timing race.
        use rizz_audio_io::fake::{FakeBackend, FakeDevice};

        let (_dir, path, device) = modulated_fixture("edits")?;
        let loaded = crate::controller::project::load(&path)?;
        let backend = FakeBackend::new();
        backend.add_device(FakeDevice::new("test", "Test"));
        backend.set_default(Some("test"));
        let mut warnings = Vec::new();
        let audio = crate::controller::Audio::with_backend(
            &loaded.document,
            &path,
            false,
            &mut warnings,
            Box::new(backend.clone()),
        )?;
        let mut ctl = DocumentController {
            auto_crossfade: false,
            import_remaining: 256 << 20,
            audio,
            history: crate::controller::History::new(loaded.document.clone()),
            source: std::path::absolute(&path)?,
            extensions: loaded.extensions,
            warnings,
            browser_import: None,
            forge_job: None,
        };
        // Steady state first: play and drive callbacks until the engine
        // acknowledges the plan and the LFO writes spans. Fully deterministic —
        // each render() is one device callback, no wall-clock involvement.
        ctl.play()?;
        let mut appeared = false;
        for _ in 0..64 {
            let _ = backend.render(512);
            if ctl
                .builtin_modulation_observed(device, "threshold_db")
                .is_some()
            {
                appeared = true;
                break;
            }
        }
        assert!(appeared, "marker never appeared in driven steady state");

        // Two successive structural edits before one callback. SetParam would
        // fast-mix through shared controls without a plan swap — correctly,
        // since the reading's base-bits comparison hides the pre-edit target
        // in that case — so the generation pending interval only exists for
        // edits that rebuild the plan. Mute toggles on an unrelated track are
        // the minimal structural change: each rebuilds and resubmits, neither
        // touches the modulated chain. No callback has run since the edits,
        // so the pinned generation cannot be acknowledged: the marker must
        // hide.
        let other = loaded.document.tracks()[0].id();
        ctl.set_mute(other, true)?;
        ctl.set_mute(other, false)?;
        assert!(
            ctl.builtin_modulation_observed(device, "threshold_db")
                .is_none(),
            "observed marker displayed before the edited plan was acknowledged"
        );

        // A seek inside the pending interval must not rescue the stale
        // reading either: generation still mismatches regardless of position.
        ctl.seek(960 * 4)?;
        assert!(
            ctl.builtin_modulation_observed(device, "threshold_db")
                .is_none(),
            "seek inside the pending interval exposed the stale reading"
        );

        // Drive the callback that installs the newest plan: the marker returns
        // once spans render under the acknowledged generation and the receipt
        // re-admits fresh spans after the intervening seek.
        let mut returned = false;
        for _ in 0..64 {
            let _ = backend.render(512);
            if ctl
                .builtin_modulation_observed(device, "threshold_db")
                .is_some()
            {
                returned = true;
                break;
            }
        }
        assert!(returned, "marker never returned after acknowledgment");
        Ok(())
    }

    #[test]
    fn modulation_observed_hides_immediately_on_backward_seek() -> Result<()> {
        // T-300 adapter: the rolling receipt invalidates on the accepted seek
        // command itself — no positional margin — so a backward seek hides the
        // marker before any further rendering, and fresh aligned spans re-admit
        // it. The seek must be genuinely backward: drive past the retired
        // margin, confirm the measured position, then seek to zero.
        let (_dir, mut ctl, backend, device) = fake_modulated_controller("bseek")?;
        ctl.play()?;
        assert!(
            drive_until_observed(&ctl, &backend, device, 64),
            "marker never appeared during initial playback"
        );
        // Keep driving until the playhead is unambiguously past the retired
        // latency-plus-two-blocks margin, so the seek back to zero really is
        // backward rather than forward.
        let mut position = ctl.telemetry().status.position_samples;
        for _ in 0..64 {
            if position > 16_000 {
                break;
            }
            let _ = backend.render(512);
            position = ctl.telemetry().status.position_samples;
        }
        assert!(
            position > 16_000,
            "playback never advanced past the retired margin: position {position}"
        );
        ctl.seek(0)?;
        assert!(
            ctl.builtin_modulation_observed(device, "threshold_db")
                .is_none(),
            "pre-seek observation survived the backward seek command"
        );
        assert!(
            drive_until_observed(&ctl, &backend, device, 64),
            "marker never returned after spans rendered at the seek destination"
        );
        Ok(())
    }

    #[test]
    fn modulation_observed_reappears_inside_loop_shorter_than_former_margin() -> Result<()> {
        // T-300 adapter: the retired margin was output latency plus two blocks
        // of samples past the seek target. A loop shorter than that span never
        // let the playhead roll past it before wrapping, so the marker hid for
        // the rest of the loop. The receipt admits fresh aligned spans without
        // any positional arithmetic, so the marker must return even here.
        let (_dir, mut ctl, backend, device) = fake_modulated_controller("loop")?;
        // 48 ticks at 120 BPM is 1,200 samples — inside the former margin for
        // any output latency above a few blocks.
        ctl.set_loop(Some((0, 48)), true)?;
        ctl.play()?;
        assert!(
            drive_until_observed(&ctl, &backend, device, 64),
            "marker never appeared during initial looped playback"
        );
        ctl.seek(0)?;
        assert!(
            ctl.builtin_modulation_observed(device, "threshold_db")
                .is_none(),
            "pre-seek observation survived the seek into the short loop"
        );
        assert!(
            drive_until_observed(&ctl, &backend, device, 96),
            "marker never reappeared inside a loop shorter than the former margin"
        );
        Ok(())
    }

    #[test]
    fn modulation_observed_hides_on_stop() -> Result<()> {
        // T-300 adapter: stop is an accepted transport command, so the receipt
        // invalidates immediately and the marker must not represent playback
        // that is no longer audible.
        let (_dir, mut ctl, backend, device) = fake_modulated_controller("stop")?;
        ctl.play()?;
        assert!(
            drive_until_observed(&ctl, &backend, device, 64),
            "marker never appeared during initial playback"
        );
        ctl.stop()?;
        assert!(
            ctl.builtin_modulation_observed(device, "threshold_db")
                .is_none(),
            "observed marker still displayed after stop"
        );
        Ok(())
    }

    #[test]
    fn nl2_effects_edit_and_compressed_recall_roundtrip() -> Result<()> {
        // The nl2-effects feature is enabled for Rune: all 24 descriptors
        // must be populated, inserts accepted through the availability guard,
        // edits applied live, and everything recalled through a compressed
        // save/reopen.
        assert_eq!(
            rizz_dsp::available_builtins().count(),
            24,
            "the combined branch exposes all 24 devices"
        );
        let (_dir, mut ctl) = afterglow_controller()?;
        let master = DeviceTarget::Master;
        let mut inserted = Vec::new();
        for kind in [
            BuiltinKind::FreqShift,
            BuiltinKind::Transient,
            BuiltinKind::Formant,
        ] {
            let id = ctl.insert_builtin(master, 0, kind)?;
            let desc = rizz_dsp::builtin_params(kind);
            assert!(!desc.is_empty(), "{kind:?} descriptor populated");
            ctl.set_builtin_param(master, id, desc[0].key, desc[0].default)?;
            inserted.push((kind, desc[0].key, desc[0].default));
        }
        let before = ctl.project().clone();
        let reopened = DocumentController::open(ctl.save_copy()?, true)?;
        assert_eq!(reopened.project().master(), before.master());
        let kinds: Vec<_> = reopened
            .project()
            .master()
            .devices()
            .iter()
            .filter_map(|slot| match slot.kind() {
                DeviceKind::Builtin(kind) => Some(kind),
                _ => None,
            })
            .collect();
        for (kind, ..) in &inserted {
            assert!(kinds.contains(&kind), "{kind:?} survived compressed recall");
        }
        Ok(())
    }

    #[test]
    fn opaque_and_frozen_values_survive_chain_edits_and_reopen() -> Result<()> {
        let dir = Folder(std::env::temp_dir().join(format!("fx-{}", rizz_core::ProjectId::new())));
        fs::create_dir(&dir.0)?;
        let path = dir.0.join("test.rizz.json");
        let mut file: Value = serde_json::from_str(include_str!(
            "../../../../examples/afterglow/Afterglow.rizz.json"
        ))?;
        let project = &mut file["project"];
        project["tracks"] = json!([project["tracks"][0]]);
        project["media"] = json!([project["media"][0]]);
        project["tracks"][0]["clips"][0]["org.rizzdaw.freeze"] = json!({});
        let device = DeviceId::new();
        project["master"]["devices"] = json!([{
            "type": "builtin.filter", "enabled": true, "id": device.to_string(),
            "future": [1, 2], "params": {"mode": "future_mode", "extra": 9007199254740993_u64}
        }]);
        fs::write(
            dir.0.join("break.wav"),
            include_bytes!("../../../../examples/afterglow/break.wav"),
        )?;
        fs::write(&path, serde_json::to_vec(&file)?)?;
        let mut ctl = DocumentController::open(&path, true)?;
        let frozen = DeviceTarget::Track(ctl.project().tracks()[0].id());
        let master = DeviceTarget::Master;
        assert!(ctl.insert_builtin(frozen, 0, BuiltinKind::Filter).is_err());
        assert!(ctl.move_builtin(frozen, device, 0).is_err());
        assert!(ctl.remove_builtin(master, device).is_err());
        for (key, value) in [
            ("mode", 1.),
            ("extra", 1.),
            ("q", f32::NAN),
            ("freq_hz", 19.),
        ] {
            assert!(ctl.set_builtin_param(master, device, key, value).is_err());
        }
        assert!(!ctl.undo_stack().can_undo());
        let added = ctl.insert_builtin(master, 0, BuiltinKind::Filter)?;
        assert!(ctl.set_builtin_param(master, added, "mode", 1.5).is_err());
        ctl.set_builtin_param(master, added, "mode", 2.)?;
        ctl.set_builtin_enabled(master, device, false)?;
        ctl.move_builtin(master, device, 0)?;
        ctl.set_builtin_param(master, device, "freq_hz", 800.)?;
        let before = ctl.project().clone();
        ctl.remove_builtin(master, added)?;
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(ctl.project(), &before));
        ctl.set_builtin_param(master, device, "freq_hz", 800.)?;
        assert!(ctl.undo_stack().can_redo());
        let reopened = DocumentController::open(ctl.save_copy()?, true)?;
        assert_eq!(reopened.project().master(), before.master());
        assert_eq!(reopened.extensions().params, ctl.extensions().params);
        assert_eq!(reopened.extensions().devices, ctl.extensions().devices);
        Ok(())
    }

    fn afterglow_controller() -> Result<(Folder, DocumentController)> {
        let dir =
            Folder(std::env::temp_dir().join(format!("fx-key-{}", rizz_core::ProjectId::new())));
        fs::create_dir(&dir.0)?;
        let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/afterglow");
        for file in [
            "Afterglow.rizz.json",
            "break.wav",
            "sub.wav",
            "chords.wav",
            "glass.wav",
        ] {
            fs::copy(example.join(file), dir.0.join(file))?;
        }
        let ctl = DocumentController::open(dir.0.join("Afterglow.rizz.json"), true)?;
        Ok((dir, ctl))
    }

    fn bind_key(
        ctl: &mut DocumentController,
        owner: rizz_core::TrackId,
        source: rizz_core::TrackId,
        device: DeviceId,
    ) -> Result<()> {
        let strip = ctl
            .mixer_strips()
            .into_iter()
            .find(|strip| strip.track == owner)
            .context("missing mixer strip")?;
        let intent = strip
            .intent(crate::mixer::Action::Key {
                device,
                source: Some(source),
            })
            .context("key intent rejected")?;
        ctl.apply_mixer_intent(intent)
    }

    fn key_source(
        ctl: &DocumentController,
        owner: rizz_core::TrackId,
        device: DeviceId,
    ) -> Option<rizz_core::TrackId> {
        let track = ctl.project().track(owner).unwrap();
        v2::Patch::read(track)
            .unwrap()
            .device_keys
            .iter()
            .find(|key| key.device == device)
            .map(|key| key.source)
    }

    #[test]
    fn key_detector_rejects_reassigned_and_opaque_controls_without_history() -> Result<()> {
        let (_dir, mut ctl) = afterglow_controller()?;
        let source = ctl.project().tracks()[0].id();
        let owner = ctl.project().tracks()[1].id();
        let other = ctl.project().tracks()[2].id();
        let device = ctl.insert_builtin(DeviceTarget::Track(owner), 0, BuiltinKind::Gate)?;
        bind_key(&mut ctl, owner, source, device)?;
        let stale = ctl.document_revision();
        bind_key(&mut ctl, owner, other, device)?;
        let current = ctl.document_revision();
        let before = ctl.project().clone();
        assert_eq!(ctl.external_key_setting(owner, device), Some(false));
        assert!(ctl.set_key_detector(stale, owner, device, true).is_err());
        assert!(ctl.set_key_detector(current, source, device, true).is_err());
        ctl.extensions
            .params
            .entry(device)
            .or_default()
            .insert("key".into(), json!("future_detector"));
        assert_eq!(ctl.external_key_setting(owner, device), None);
        assert!(ctl.set_key_detector(current, owner, device, true).is_err());
        assert!(Arc::ptr_eq(ctl.project(), &before));
        assert_eq!(ctl.document_revision(), current);
        assert_eq!(key_source(&ctl, owner, device), Some(other));
        Ok(())
    }

    #[test]
    fn device_key_unbinds_atomically_with_remove_and_undo_restores_both() -> Result<()> {
        let (_dir, mut ctl) = afterglow_controller()?;
        let source = ctl.project().tracks()[0].id();
        let owner = ctl.project().tracks()[1].id();
        let chain = DeviceTarget::Track(owner);
        let device = ctl.insert_builtin(chain, 0, BuiltinKind::Compressor)?;
        bind_key(&mut ctl, owner, source, device)?;
        assert_eq!(key_source(&ctl, owner, device), Some(source));
        let undo_len = ctl.undo_stack().undo_len();

        ctl.remove_builtin(chain, device)?;
        assert!(ctl.project().track(owner).unwrap().devices().is_empty());
        assert_eq!(key_source(&ctl, owner, device), None);
        assert_eq!(ctl.undo_stack().undo_len(), undo_len + 1);

        assert!(ctl.undo()?);
        assert_eq!(ctl.project().track(owner).unwrap().devices().len(), 1);
        assert_eq!(key_source(&ctl, owner, device), Some(source));
        assert!(ctl.redo()?);
        assert!(ctl.project().track(owner).unwrap().devices().is_empty());
        assert_eq!(key_source(&ctl, owner, device), None);
        Ok(())
    }

    #[test]
    fn moving_away_from_owner_unbinds_key_but_same_chain_move_retains_it() -> Result<()> {
        let (_dir, mut ctl) = afterglow_controller()?;
        let source = ctl.project().tracks()[0].id();
        let owner = ctl.project().tracks()[1].id();
        let chain = DeviceTarget::Track(owner);
        let device = ctl.insert_builtin(chain, 0, BuiltinKind::Compressor)?;
        ctl.insert_builtin(chain, 0, BuiltinKind::GainPan)?;
        bind_key(&mut ctl, owner, source, device)?;

        // Compressor starts after GainPan. Moving it to the front of the same
        // chain is a reorder, not a change of control-input owner.
        ctl.move_builtin(chain, device, 0)?;
        assert_eq!(key_source(&ctl, owner, device), Some(source));

        let undo_len = ctl.undo_stack().undo_len();
        ctl.move_builtin(DeviceTarget::Master, device, 0)?;
        assert!(
            ctl.project()
                .master()
                .devices()
                .iter()
                .any(|slot| slot.id() == device)
        );
        assert_eq!(key_source(&ctl, owner, device), None);
        assert_eq!(ctl.undo_stack().undo_len(), undo_len + 1);

        assert!(ctl.undo()?);
        assert!(
            ctl.project()
                .track(owner)
                .unwrap()
                .devices()
                .iter()
                .any(|slot| slot.id() == device)
        );
        assert_eq!(key_source(&ctl, owner, device), Some(source));
        Ok(())
    }

    fn render_offline(ctl: &DocumentController, frames: usize) -> Result<(Vec<f32>, Vec<f32>)> {
        use rizz_engine::{
            DspProcessorFactory, EngineConfig, MediaCacheProvider, NoPlugins, OfflineRenderer,
            compile,
        };
        let rate = ctl.render_rate();
        let plan = compile(
            ctl.project(),
            &MediaCacheProvider::new(ctl.audio.cache.clone()),
            &DspProcessorFactory::new(),
            &NoPlugins,
            EngineConfig::new(rate, 256),
        )
        .map_err(|e| anyhow::anyhow!("{:?}", e.errors))?;
        let mut renderer = OfflineRenderer::new(Arc::new(plan), 256)?;
        Ok(renderer.render(frames))
    }

    #[test]
    fn multiband_crossovers_reach_plan_params_offline_audio_and_keep_automation() -> Result<()> {
        use rizz_engine::automation::{Point, Shape};

        let (_dir, mut ctl) = afterglow_controller()?;
        let master = DeviceTarget::Master;
        let device = ctl.insert_builtin(master, 0, BuiltinKind::Multiband)?;
        // Make the band dynamics clearly active so a crossover change is
        // audible on the fixture instead of relying on programme level.
        for (key, value) in [
            ("low_threshold_db", -45.),
            ("low_ratio", 8.),
            ("high_threshold_db", -45.),
            ("high_ratio", 8.),
        ] {
            ctl.set_builtin_param(master, device, key, value)?;
        }
        let frames = ctl.render_rate() as usize * 2;
        let baseline = render_offline(&ctl, frames)?;
        let rms =
            |pcm: &[f32]| (pcm.iter().map(|x| x * x).sum::<f32>() / pcm.len().max(1) as f32).sqrt();
        assert!(rms(&baseline.0) > 1e-4, "fixture must be audible");

        let descs = ctl
            .audio
            .plan
            .device_param_descs(device)
            .context("pinned multiband descriptors")?;
        let low_index = descs
            .iter()
            .position(|d| d.key == "low_hz")
            .context("low_hz descriptor")?;
        let high_index = descs
            .iter()
            .position(|d| d.key == "high_hz")
            .context("high_hz descriptor")?;
        {
            let block = ctl
                .audio
                .plan
                .device_params(device)
                .context("pinned multiband block")?;
            assert_eq!(block.get(low_index), 160.);
            assert_eq!(block.get(high_index), 3200.);
        }

        // These are the exact parameters the crossover graph writes.
        ctl.set_builtin_param(master, device, "low_hz", 700.)?;
        ctl.set_builtin_param(master, device, "high_hz", 1100.)?;
        {
            let block = ctl
                .audio
                .plan
                .device_params(device)
                .context("pinned multiband block")?;
            assert_eq!(block.get(low_index), 700.);
            assert_eq!(block.get(high_index), 1100.);
        }
        let changed = render_offline(&ctl, frames)?;
        let max_diff = baseline
            .0
            .iter()
            .zip(&changed.0)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f32, f32::max);
        assert!(
            max_diff > 1e-3,
            "crossover edits change rendered PCM: max diff {max_diff}"
        );

        // Whole-device bypass removes the multiband processing from output.
        ctl.set_builtin_enabled(master, device, false)?;
        let bypassed = render_offline(&ctl, frames)?;
        let bypass_diff = changed
            .0
            .iter()
            .zip(&bypassed.0)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f32, f32::max);
        assert!(
            bypass_diff > 1e-4,
            "bypass changes rendered PCM: max diff {bypass_diff}"
        );
        ctl.set_builtin_enabled(master, device, true)?;

        // Automation lane ownership: editing the base crossover never edits
        // the lane, and the compiled plan keeps the curve bound.
        let point = Point {
            tick: 0,
            value: 400.0,
            shape: Shape::Linear,
        };
        ctl.edit_automation(master, device, "low_hz", None, Some(point))?;
        assert_eq!(
            ctl.audio.plan.builtin_param_automated(device, "low_hz"),
            Some(true)
        );
        let lane = ctl.automation_lane(master, device, "low_hz")?;
        let history = ctl.undo_stack().undo_len();
        ctl.set_builtin_param(master, device, "low_hz", 650.)?;
        assert_eq!(
            ctl.automation_lane(master, device, "low_hz")?,
            lane,
            "base crossover edit leaves the automation lane intact"
        );
        assert_eq!(
            ctl.audio.plan.builtin_param_automated(device, "low_hz"),
            Some(true)
        );
        assert_eq!(ctl.undo_stack().undo_len(), history + 1);
        assert!(ctl.undo()?);
        assert_eq!(ctl.automation_lane(master, device, "low_hz")?, lane);
        Ok(())
    }
}
