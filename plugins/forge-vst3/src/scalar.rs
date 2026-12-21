//! Consumer-owned headless scalar adapter over the shared Forge control model.
//!
//! This module is control/UI-thread machinery only. It uses the canonical
//! `rizz-vm` transaction for conversion, freshness and cancellation semantics,
//! while VST3 host automation notification remains adapter-owned.
use super::*;
use rizz_core::{DeviceId, TrackId};
use rizz_dsp::forge::recipes;
use rizz_vm::forge::{
    Draft, FactoryModification, ForgeEditState, Preset as ForgePreset, Target,
    analysis::{Frames, Response},
    compare::{DraftCompare, DraftCompareView, PatchDiffView, patch_diff_view},
    control::{
        Gesture, RotaryControlDrag, RotaryInputModifiers, ScalarControl, ScalarGestureEnd,
        ScalarSnapshot, ScalarTransaction, rotary_control_drag_begin, rotary_control_drag_input,
    },
    envelope::reset_envelope,
    filter::{
        FilterDrag, FilterFrequencyEdit, FilterFrequencyPitchStepUnit,
        FilterFrequencyRollbackStatus, FilterResponseSectionView, filter_linked_transpose_edit,
        filter_response_view,
    },
    lfo::{LfoSyncFitPairPreview, LfoSyncFitPairRequest, LfoSyncToFreeConversion},
    macro_strip::MACRO_KEYS,
    matrix::MATRIX_SECTION_MAX_ROWS,
    modulation::RouteField,
    oscillator::{
        OSCILLATOR_SECTION_VALUE_SUFFIXES, OscillatorSectionView, oscillator_key,
        oscillator_section_view_with_frames,
    },
    performance::{
        self, performance_mapping_set_position, performance_mapping_step,
        performance_mapping_transaction_begin, performance_mapping_transaction_set_position,
        performance_mapping_type, performance_mapping_view,
    },
};

pub(crate) const ENV1_LOCAL_KEYS: [&str; 8] = [
    "env1.attack",
    "env1.decay",
    "env1.sustain",
    "env1.release",
    "env1.attack_curve",
    "env1.decay_curve",
    "env1.release_curve",
    "env1.retrigger",
];
pub(crate) const ENV1_CONTINUOUS_LOCAL_COUNT: usize = 7;
pub(crate) const ENV_LOCAL_KEYS: [&str; 24] = [
    "env1.attack",
    "env1.decay",
    "env1.sustain",
    "env1.release",
    "env1.attack_curve",
    "env1.decay_curve",
    "env1.release_curve",
    "env1.retrigger",
    "env2.attack",
    "env2.decay",
    "env2.sustain",
    "env2.release",
    "env2.attack_curve",
    "env2.decay_curve",
    "env2.release_curve",
    "env2.retrigger",
    "env3.attack",
    "env3.decay",
    "env3.sustain",
    "env3.release",
    "env3.attack_curve",
    "env3.decay_curve",
    "env3.release_curve",
    "env3.retrigger",
];
pub(crate) const FILTER_LOCAL_KEYS: [&str; 8] = [
    "filter1.resonance",
    "filter1.mode",
    "filter1.cascade",
    "filter1.negative",
    "filter2.resonance",
    "filter2.mode",
    "filter2.cascade",
    "filter2.negative",
];
pub(crate) const OSCILLATOR_LOCAL_KEYS: [&str; 18] = [
    "osc1.table",
    "osc1.warp.mode",
    "osc1.warp.amount",
    "osc1.unison",
    "osc1.detune",
    "osc1.curve",
    "osc1.spread",
    "osc1.blend",
    "osc1.random",
    "osc2.table",
    "osc2.warp.mode",
    "osc2.warp.amount",
    "osc2.unison",
    "osc2.detune",
    "osc2.curve",
    "osc2.spread",
    "osc2.blend",
    "osc2.random",
];
pub(crate) const PERFORMANCE_MAPPING_LIMIT: usize = 4;
pub(crate) const VOICE_LOCAL_KEYS: [&str; 5] = [
    "mode",
    "polyphony",
    "routing",
    "glide.trigger",
    "glide.type",
];
pub(crate) const LFO_LOCAL_KEYS: [&str; 48] = [
    "lfo1.shape",
    "lfo1.sync",
    "lfo1.origin",
    "lfo1.global",
    "lfo1.bipolar",
    "lfo1.rate",
    "lfo1.fine",
    "lfo1.phase",
    "lfo1.delay",
    "lfo1.fade",
    "lfo1.width",
    "lfo1.count",
    "lfo2.shape",
    "lfo2.sync",
    "lfo2.origin",
    "lfo2.global",
    "lfo2.bipolar",
    "lfo2.rate",
    "lfo2.fine",
    "lfo2.phase",
    "lfo2.delay",
    "lfo2.fade",
    "lfo2.width",
    "lfo2.count",
    "lfo3.shape",
    "lfo3.sync",
    "lfo3.origin",
    "lfo3.global",
    "lfo3.bipolar",
    "lfo3.rate",
    "lfo3.fine",
    "lfo3.phase",
    "lfo3.delay",
    "lfo3.fade",
    "lfo3.width",
    "lfo3.count",
    "lfo4.shape",
    "lfo4.sync",
    "lfo4.origin",
    "lfo4.global",
    "lfo4.bipolar",
    "lfo4.rate",
    "lfo4.fine",
    "lfo4.phase",
    "lfo4.delay",
    "lfo4.fade",
    "lfo4.width",
    "lfo4.count",
];

const LOCAL_SCALAR_INDEX: usize = usize::MAX;

fn matrix_depth_key(key: &str) -> bool {
    key.strip_prefix("matrix.")
        .and_then(|rest| rest.strip_suffix(".depth"))
        .and_then(|slot| slot.parse::<u64>().ok())
        .is_some_and(|slot| (1..=MATRIX_SECTION_MAX_ROWS as u64).contains(&slot))
}

fn local_scalar_key(key: &str) -> bool {
    ENV_LOCAL_KEYS.contains(&key)
        || FILTER_LOCAL_KEYS.contains(&key)
        || OSCILLATOR_LOCAL_KEYS.contains(&key)
        || LFO_LOCAL_KEYS.contains(&key)
        || VOICE_LOCAL_KEYS.contains(&key)
        || MACRO_KEYS.contains(&key)
        || matrix_depth_key(key)
}

struct SharedScalarGesture {
    index: usize,
    revision: u64,
    local: bool,
    draft: Draft,
    transaction: ScalarTransaction,
    drag: Option<RotaryControlDrag>,
}

/// Captured host-wire generation for a linked two-filter transpose preview.
/// Commit revalidates both normalized cutoff wires and both host-write
/// generations before either automation write; the canonical shared edit
/// remains the authoritative atomic range validator.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FilterLinkedTransposeCapture {
    first_index: usize,
    second_index: usize,
    first_hz: f64,
    second_hz: f64,
    first_wire: f64,
    second_wire: f64,
    first_revision: u64,
    second_revision: u64,
    first_write_sequence: u64,
    second_write_sequence: u64,
    first_descriptor: &'static rizz_dsp::forge::params::Descriptor,
    second_descriptor: &'static rizz_dsp::forge::params::Descriptor,
}

struct SharedPerformanceGesture {
    mapping_index: usize,
    mapping: rizz_vm::forge::Mapping,
    structural_revision: u64,
    draft: Draft,
    opening_patch: serde_json::Value,
    transaction: Option<ScalarTransaction>,
}

struct SharedFilterGesture {
    filter: usize,
    host_index: usize,
    structural_revision: u64,
    host_revision: u64,
    draft: Draft,
    drag: FilterDrag,
}

struct SharedFilterFrequencyGesture {
    filter: usize,
    host_index: usize,
    structural_revision: u64,
    host_revision: u64,
    draft: Draft,
    edit: FilterFrequencyEdit,
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FilterFrequencyRollbackEvidence {
    pub cancel: bool,
    pub active: bool,
    pub predicted: bool,
    pub observed: bool,
}

type FilterSectionCacheEntry = (Response, u32, u32, FilterResponseSectionView);
type OscillatorSectionCacheEntry = (
    [serde_json::Value; OSCILLATOR_SECTION_VALUE_SUFFIXES.len()],
    u32,
    u32,
    OscillatorSectionView,
);

fn oscillator_section_settings(
    draft: &Draft,
    number: usize,
) -> Option<[serde_json::Value; OSCILLATOR_SECTION_VALUE_SUFFIXES.len()]> {
    if !(1..=2).contains(&number) {
        return None;
    }
    Some(std::array::from_fn(|index| {
        oscillator_key(number, OSCILLATOR_SECTION_VALUE_SUFFIXES[index])
            .and_then(|key| draft.value(key))
            .unwrap_or_default()
    }))
}

/// Headless scalar session binding for one host editor instance.
///
/// The adapter mirrors the seven currently host-backed continuous scalars into
/// a validated canonical draft at gesture begin. Continuous wire values are
/// normalized positions for this first-phase subset, so the shared control's
/// canonical normalized value is exactly the VST3 normalized value. Structural
/// patch replacement and host automation remain outside scalar transactions.
pub(crate) struct HeadlessScalarAdapter {
    channel: HostGestureChannel,
    gesture: Option<SharedScalarGesture>,
    filter_gesture: Option<SharedFilterGesture>,
    filter_frequency_gesture: Option<SharedFilterFrequencyGesture>,
    performance_gesture: Option<SharedPerformanceGesture>,
    filter_section_cache: [Option<FilterSectionCacheEntry>; 2],
    oscillator_frames: [Option<Frames>; 2],
    oscillator_section_cache: [Option<OscillatorSectionCacheEntry>; 2],
    session_baseline: Option<(u64, serde_json::Value)>,
    compare_mirror: Option<(serde_json::Value, u64)>,
    #[cfg(test)]
    last_filter_frequency_rollback: Option<FilterFrequencyRollbackEvidence>,
}

#[allow(dead_code)] // View binding is next; teardown already uses close_without_writeback.
impl HeadlessScalarAdapter {
    pub(crate) fn new(channel: HostGestureChannel) -> Self {
        Self {
            channel,
            gesture: None,
            filter_gesture: None,
            filter_frequency_gesture: None,
            performance_gesture: None,
            filter_section_cache: std::array::from_fn(|_| None),
            oscillator_frames: std::array::from_fn(|_| None),
            oscillator_section_cache: std::array::from_fn(|_| None),
            session_baseline: None,
            compare_mirror: None,
            #[cfg(test)]
            last_filter_frequency_rollback: None,
        }
    }

    fn mirror_target() -> Target {
        // The VST3 adapter has no RizzDAW track/device identity. This draft is
        // an interaction mirror only; publication remains the host parameter
        // bank rather than a document Apply request.
        Target {
            track: TrackId::from_u128(0x0046_4f52_4745_504c_5547_494e_0000_0001),
            slot: DeviceId::from_u128(0x0046_4f52_4745_504c_5547_494e_0000_0002),
            revision: 0,
        }
    }

    fn mirrored_draft_with_probe(
        &self,
        index: usize,
        probe: &mut dyn FnMut(&'static str),
    ) -> Option<(u64, Draft)> {
        // Host value writes publish the value before their revision. Read the
        // revision on both sides of the bank snapshot and retry a bounded number
        // of times so a concurrent host write cannot pair an old baseline with
        // a newer revision. This is control-thread retry only; the audio path
        // itself never waits.
        for _ in 0..4 {
            let sequence_before = self.channel.host_write_sequence(index);
            if self.channel.host_write_in_progress(index) {
                continue;
            }
            let revision_before = self.channel.revision(index);
            let control = self.channel.control.lock().ok()?;
            let mut patch: serde_json::Value = serde_json::from_str(&control.patch_json).ok()?;
            if !patch.get("set").is_some_and(|set| set.is_object()) {
                patch["set"] = serde_json::json!({});
            }
            let set = patch.get_mut("set")?.as_object_mut()?;
            for scalar in 0..7 {
                let value = f64::from_bits(control.current_params.values[scalar].load(Relaxed));
                set.insert(DESCRIPTORS[scalar].key.into(), serde_json::json!(value));
            }
            drop(control);
            probe("begin_after_snapshot");
            let revision = self.channel.revision(index);
            let sequence_after = self.channel.host_write_sequence(index);
            if revision != revision_before
                || sequence_after != sequence_before
                || self.channel.host_write_in_progress(index)
            {
                continue;
            }
            let draft = Draft::new(Self::mirror_target(), patch).ok()?;
            return Some((revision, draft));
        }
        None
    }

    pub(crate) fn scalar_snapshot(&self, index: usize) -> Option<(ScalarSnapshot, u64)> {
        let key = DESCRIPTORS[..7].get(index)?.key;
        let (revision, draft) = self.mirrored_draft_with_probe(index, &mut |_| {})?;
        let snapshot = ScalarSnapshot::bind(&draft, key)?;
        snapshot.validate(&draft).ok()?;
        Some((snapshot, revision))
    }

    pub(crate) fn osc1_position_snapshot(&self) -> Option<(ScalarSnapshot, u64)> {
        let index = DESCRIPTORS[..7]
            .iter()
            .position(|descriptor| descriptor.key == "osc1.pos")?;
        self.scalar_snapshot(index)
    }

    pub(crate) fn key_scalar_snapshot(&self, key: &str) -> Option<(ScalarSnapshot, u64)> {
        let (revision, draft) = self.mirrored_draft_with_probe(0, &mut |_| {})?;
        let snapshot = ScalarSnapshot::bind(&draft, key)?;
        snapshot.validate(&draft).ok()?;
        Some((snapshot, revision))
    }

    pub(crate) fn structural_sequence(&self) -> u64 {
        self.channel.structural_sequence()
    }

    pub(crate) fn host_replacement_sequence(&self) -> u64 {
        self.channel.host_replacement_sequence()
    }

    pub(crate) fn matrix_route_membership(&mut self) -> Option<(Vec<u64>, Option<u64>)> {
        let (draft, _) = self.mirrored_session_draft()?;
        let slots = draft
            .routes()
            .iter()
            .filter_map(|route| route["slot"].as_u64())
            .collect();
        Some((slots, draft.first_free_route_slot()))
    }

    pub(crate) fn host_visual_state(&self, index: usize) -> (u64, f64, bool) {
        (
            self.channel.revision(index),
            self.channel.value(index),
            self.channel.host_write_in_progress(index),
        )
    }

    pub(crate) fn mirrored_session_draft(&mut self) -> Option<(Draft, bool)> {
        let draft = if let Some(gesture) = self.gesture.as_ref() {
            Draft::new(gesture.draft.target(), gesture.draft.patch().clone()).ok()?
        } else if let Some(gesture) = self.filter_gesture.as_ref() {
            Draft::new(gesture.draft.target(), gesture.draft.patch().clone()).ok()?
        } else if let Some(gesture) = self.filter_frequency_gesture.as_ref() {
            Draft::new(gesture.draft.target(), gesture.draft.patch().clone()).ok()?
        } else if let Some(gesture) = self.performance_gesture.as_ref() {
            Draft::new(gesture.draft.target(), gesture.draft.patch().clone()).ok()?
        } else {
            self.mirrored_draft_with_probe(0, &mut |_| {})?.1
        };
        let sequence = self.channel.structural_sequence();
        let current = draft.patch().clone();
        let local_edit_sequence = self.channel.local_edit_sequence();
        let baseline_matches = self
            .session_baseline
            .as_ref()
            .is_some_and(|(baseline_sequence, _)| *baseline_sequence == sequence);
        if self.session_baseline.is_none() || (!baseline_matches && sequence != local_edit_sequence)
        {
            self.session_baseline = Some((sequence, current.clone()));
        }
        let local_changes = self
            .session_baseline
            .as_ref()
            .is_some_and(|(_, baseline)| *baseline != current);
        Some((draft, local_changes))
    }

    fn compare_bound_draft(&mut self) -> Option<Draft> {
        let (current_draft, _) = self.mirrored_session_draft()?;
        let current = current_draft.patch().clone();
        let loaded = self
            .session_baseline
            .as_ref()
            .map(|(_, patch)| patch.clone())
            .unwrap_or_else(|| current.clone());
        let revision = match self.compare_mirror.as_ref() {
            Some((mirror, revision)) if mirror == &current => *revision,
            Some((_, revision)) => revision.wrapping_add(1),
            None => 0,
        };
        self.compare_mirror = Some((current.clone(), revision));
        let mut target = Self::mirror_target();
        target.revision = revision;
        let mut draft = Draft::new(target, loaded).ok()?;
        if draft.patch() != &current {
            let name = current["preset"]
                .as_str()
                .unwrap_or("Custom patch")
                .to_owned();
            draft
                .select(&ForgePreset {
                    name,
                    patch: current,
                    mappings: Vec::new(),
                })
                .ok()?;
        }
        Some(draft)
    }

    pub(crate) fn compare_view(&mut self, compare: &mut DraftCompare) -> Option<DraftCompareView> {
        let draft = self.compare_bound_draft()?;
        compare.view(&draft).ok()
    }

    pub(crate) fn patch_diff_view(
        &mut self,
        query: &str,
        bounds: rizz_vm::forge::control::LogicalRect,
    ) -> Option<PatchDiffView> {
        let draft = self.compare_bound_draft()?;
        patch_diff_view(&draft, query, bounds).ok()
    }

    pub(crate) fn begin_compare(&mut self, compare: &mut DraftCompare) -> bool {
        let Some(draft) = self.compare_bound_draft() else {
            return false;
        };
        compare.begin(&draft).unwrap_or(false)
    }

    pub(crate) fn restore_compare(&mut self, compare: &mut DraftCompare) -> bool {
        let Some(draft) = self.compare_bound_draft() else {
            return false;
        };
        compare.restore(&draft).unwrap_or(false)
    }

    fn replacement_subject_revision(&self) -> u64 {
        // This mirror has no host document revision. Sum only monotonically
        // increasing control mutation sequences: any structural replacement,
        // accepted host automation write, or editor-published scalar write
        // strictly advances the identity used by the shared replacement
        // confirmation without changing scalar-transaction freshness rules.
        let mut revision = self.channel.structural_sequence();
        for index in 0..7 {
            revision = revision
                .wrapping_add(self.channel.host_write_sequence(index))
                .wrapping_add(self.channel.revision(index))
                .wrapping_add(self.channel.editor_echo_write_sequences[index].load(SeqCst));
        }
        revision
    }

    /// Rebind the control-thread mirror with a mutation-sensitive subject
    /// revision for the shared replacement confirmation. This remains a view
    /// of the live host state; it never publishes or rolls back edits.
    pub(crate) fn replacement_session_draft(&mut self) -> Option<Draft> {
        let (draft, _) = self.mirrored_session_draft()?;
        let mut target = Self::mirror_target();
        target.revision = self.replacement_subject_revision();
        Draft::new(target, draft.patch().clone()).ok()
    }

    pub(crate) fn choose_factory_preset(
        &mut self,
        browser: &mut rizz_vm::forge::browser::PresetBrowser,
        candidate: &ForgePreset,
    ) -> bool {
        let Some((mut draft, _)) = self.mirrored_session_draft() else {
            return false;
        };
        if browser.choose(&mut draft, candidate).is_err() {
            return false;
        }
        if !self.channel.select_factory_preset(&candidate.name) {
            return false;
        }
        let _ = self.channel.notify_param_values_changed();
        true
    }

    pub(crate) fn factory_session_status(
        &mut self,
    ) -> Option<(String, FactoryModification, ForgeEditState)> {
        let (draft, local_changes) = self.mirrored_session_draft()?;
        Some((
            draft.name().to_owned(),
            draft.factory_modification(),
            if local_changes {
                ForgeEditState::LocalChanges
            } else {
                ForgeEditState::SavedPatch
            },
        ))
    }

    pub(crate) fn choose_factory_match(
        &mut self,
        browser: &mut rizz_vm::forge::browser::PresetBrowser,
        presets: &[ForgePreset],
        match_index: usize,
        expected_name: &str,
    ) -> bool {
        let Some((mut draft, _)) = self.mirrored_session_draft() else {
            return false;
        };
        let Ok(preset) =
            browser.choose_match_named(&mut draft, presets, match_index, expected_name)
        else {
            return false;
        };
        let name = preset.name.clone();
        if !self.channel.select_factory_preset(&name) {
            return false;
        }
        let _ = self.channel.notify_param_values_changed();
        true
    }

    pub(crate) fn capture_filter_linked_transpose(
        &mut self,
    ) -> Result<FilterLinkedTransposeCapture, String> {
        if self.gesture.is_some()
            || self.filter_gesture.is_some()
            || self.filter_frequency_gesture.is_some()
            || self.performance_gesture.is_some()
        {
            return Err("linked filter transpose is unavailable during another host gesture".into());
        }
        let Some((_, draft)) = self.mirrored_draft_with_probe(0, &mut |_| {}) else {
            return Err("Forge document is unavailable".into());
        };
        let first_index = DESCRIPTORS[..7]
            .iter()
            .position(|descriptor| descriptor.key == "filter1.cutoff")
            .ok_or("missing host-backed filter1.cutoff")?;
        let second_index = DESCRIPTORS[..7]
            .iter()
            .position(|descriptor| descriptor.key == "filter2.cutoff")
            .ok_or("missing host-backed filter2.cutoff")?;
        let first_control = ScalarControl::bind(&draft, "filter1.cutoff")
            .ok_or("missing canonical filter1.cutoff control")?;
        let second_control = ScalarControl::bind(&draft, "filter2.cutoff")
            .ok_or("missing canonical filter2.cutoff control")?;
        let first_hz = first_control
            .plain()
            .ok_or("filter1.cutoff has no frequency conversion")?;
        let second_hz = second_control
            .plain()
            .ok_or("filter2.cutoff has no frequency conversion")?;
        Ok(FilterLinkedTransposeCapture {
            first_index,
            second_index,
            first_hz,
            second_hz,
            first_wire: first_control.normalized(),
            second_wire: second_control.normalized(),
            first_revision: self.channel.revision(first_index),
            second_revision: self.channel.revision(second_index),
            first_write_sequence: self.channel.host_write_sequence(first_index),
            second_write_sequence: self.channel.host_write_sequence(second_index),
            first_descriptor: first_control.descriptor(),
            second_descriptor: second_control.descriptor(),
        })
    }

    fn filter_linked_capture_fresh(
        channel: &HostGestureChannel,
        capture: &FilterLinkedTransposeCapture,
    ) -> bool {
        channel.revision(capture.first_index) == capture.first_revision
            && channel.revision(capture.second_index) == capture.second_revision
            && channel.host_write_sequence(capture.first_index) == capture.first_write_sequence
            && channel.host_write_sequence(capture.second_index) == capture.second_write_sequence
            && !channel.host_write_in_progress(capture.first_index)
            && !channel.host_write_in_progress(capture.second_index)
            && channel.value(capture.first_index).to_bits() == capture.first_wire.to_bits()
            && channel.value(capture.second_index).to_bits() == capture.second_wire.to_bits()
    }

    /// Commit a captured linked transpose through the existing cutoff host
    /// parameters. Both gestures are opened before either write and closed in
    /// reverse order after both writes. A stale cutoff wire or generation is
    /// rejected before either `performEdit`; if a later race still wins after
    /// validation, best-effort rollback restores any lane already written.
    pub(crate) fn commit_filter_linked_transpose(
        &mut self,
        capture: &FilterLinkedTransposeCapture,
        semitones: f64,
    ) -> Result<bool, String> {
        if self.gesture.is_some()
            || self.filter_gesture.is_some()
            || self.filter_frequency_gesture.is_some()
            || self.performance_gesture.is_some()
        {
            return Err("linked filter transpose is unavailable during another host gesture".into());
        }
        let stale = || {
            "stale filter cutoff automation; neither linked transpose write was emitted".to_owned()
        };
        let channel = self.channel.clone();
        if !Self::filter_linked_capture_fresh(&channel, capture) {
            return Err(stale());
        }
        let edit = filter_linked_transpose_edit(capture.first_hz, capture.second_hz, semitones)
            .map_err(|rejection| rejection.reason)?;
        let first_normalized = capture
            .first_descriptor
            .normalize(edit.first_new_hz)
            .ok_or("filter1 linked transpose result has no normalized wire")?;
        let second_normalized = capture
            .second_descriptor
            .normalize(edit.second_new_hz)
            .ok_or("filter2 linked transpose result has no normalized wire")?;
        if !(0.0..=1.0).contains(&first_normalized)
            || !(0.0..=1.0).contains(&second_normalized)
        {
            return Err("linked transpose result is outside the normalized host wires".into());
        }
        if first_normalized.to_bits() == capture.first_wire.to_bits()
            && second_normalized.to_bits() == capture.second_wire.to_bits()
        {
            return Ok(false);
        }
        if !Self::filter_linked_capture_fresh(&channel, capture) {
            return Err(stale());
        }

        if channel.begin_edit(capture.first_index) != kResultOk {
            return Err("filter1 cutoff host gesture could not begin".into());
        }
        if channel.begin_edit(capture.second_index) != kResultOk {
            let _ = channel.end_edit(capture.first_index);
            return Err("filter2 cutoff host gesture could not begin".into());
        }
        if !Self::filter_linked_capture_fresh(&channel, capture) {
            let _ = channel.end_edit(capture.second_index);
            let _ = channel.end_edit(capture.first_index);
            return Err(stale());
        }

        let first_result = Self::perform_preserving_host(
            &channel,
            capture.first_index,
            capture.first_revision,
            first_normalized,
        );
        let second_result = if first_result == kResultOk {
            Self::perform_preserving_host(
                &channel,
                capture.second_index,
                capture.second_revision,
                second_normalized,
            )
        } else {
            kResultFalse
        };
        if first_result != kResultOk || second_result != kResultOk {
            let _ = Self::perform_preserving_host(
                &channel,
                capture.first_index,
                capture.first_revision,
                capture.first_wire,
            );
            if first_result == kResultOk {
                let _ = Self::perform_preserving_host(
                    &channel,
                    capture.second_index,
                    capture.second_revision,
                    capture.second_wire,
                );
            }
            let _ = channel.end_edit(capture.second_index);
            let _ = channel.end_edit(capture.first_index);
            return Err(
                "superseding filter cutoff automation interrupted the linked transpose".into(),
            );
        }

        let second_end = channel.end_edit(capture.second_index);
        let first_end = channel.end_edit(capture.first_index);
        if first_end != kResultOk || second_end != kResultOk {
            return Err("linked filter cutoff host gestures could not close".into());
        }
        Ok(true)
    }

    fn mutate_local_patch_detailed(
        &mut self,
        mutate: impl FnOnce(&mut Draft) -> Result<bool, String>,
    ) -> Result<bool, String> {
        if self.gesture.is_some()
            || self.filter_gesture.is_some()
            || self.filter_frequency_gesture.is_some()
            || self.performance_gesture.is_some()
        {
            return Err("Forge structural edit is unavailable during a host gesture".into());
        }
        let mut mirrored = None;
        for _ in 0..4 {
            let structural_revision = self.channel.structural_sequence();
            let Some((_, mut draft)) = self.mirrored_draft_with_probe(0, &mut |_| {}) else {
                return Err("Forge structural edit mirror is unavailable".into());
            };
            if structural_revision != self.channel.structural_sequence() {
                continue;
            }
            let opening_patch = draft.patch().clone();
            mutate(&mut draft)?;
            mirrored = Some((structural_revision, draft, opening_patch));
            break;
        }
        let Some((structural_revision, draft, opening_patch)) = mirrored else {
            return Err("Forge structural edit was superseded before validation".into());
        };
        if structural_revision != self.channel.structural_sequence() {
            return Err("Forge structural edit was superseded before publication".into());
        }
        if draft.patch() == &opening_patch {
            return Ok(false);
        }
        if self.session_baseline.is_none() {
            self.session_baseline = Some((structural_revision, opening_patch));
        }
        if self.channel.replace_local_patch(draft.patch()) {
            let _ = self.channel.notify_param_values_changed();
            Ok(true)
        } else {
            Err("Forge structural edit publication failed".into())
        }
    }

    fn mutate_local_patch(
        &mut self,
        mutate: impl FnOnce(&mut Draft) -> Result<(), String>,
    ) -> tresult {
        let mut mutation_failed = false;
        let result = self.mutate_local_patch_detailed(|draft| {
            mutate(draft).map(|_| true).inspect_err(|_| {
                mutation_failed = true;
            })
        });
        match result {
            Ok(_) => kResultOk,
            Err(_) if mutation_failed => kInvalidArgument,
            Err(_) => kResultFalse,
        }
    }

    pub(crate) fn set_local_choice_wire(&mut self, key: &str, wire: &serde_json::Value) -> tresult {
        let voice_choice = matches!(key, "mode" | "routing" | "glide.trigger" | "glide.type");
        if !LFO_LOCAL_KEYS.contains(&key) && !voice_choice {
            return kInvalidArgument;
        }
        self.mutate_local_patch(|draft| draft.set(key, wire.clone()))
    }

    pub(crate) fn capture_lfo_sync_fit_pair(
        &mut self,
        request: LfoSyncFitPairRequest,
    ) -> Result<LfoSyncFitPairPreview, String> {
        let Some((_, draft)) = self.mirrored_draft_with_probe(0, &mut |_| {}) else {
            return Err("Forge document is unavailable".into());
        };
        LfoSyncFitPairPreview::capture(
            &draft,
            request,
            rizz_vm::forge::control::LogicalRect::new(0., 0., 320., 36.),
        )
    }

    pub(crate) fn commit_lfo_sync_fit_pair(
        &mut self,
        preview: &LfoSyncFitPairPreview,
    ) -> Result<bool, String> {
        self.mutate_local_patch_detailed(|draft| {
            let control = preview.view(
                draft,
                rizz_vm::forge::control::LogicalRect::new(0., 0., 320., 36.),
            );
            if !control.enabled {
                return Err(control.error.unwrap_or(control.text));
            }
            preview.commit(draft)
        })
    }

    pub(crate) fn capture_lfo_sync_to_free(
        &mut self,
        lfo: usize,
        bpm: Option<f64>,
    ) -> Result<LfoSyncToFreeConversion, String> {
        let Some((draft, _)) = self.mirrored_session_draft() else {
            return Err("Forge document is unavailable".into());
        };
        LfoSyncToFreeConversion::capture(&draft, lfo, bpm)
    }

    pub(crate) fn commit_lfo_sync_to_free(
        &mut self,
        conversion: &LfoSyncToFreeConversion,
        bpm: Option<f64>,
        host_replacement_sequence: u64,
    ) -> tresult {
        let channel = self.channel.clone();
        self.mutate_local_patch(|draft| {
            if channel.host_replacement_sequence() != host_replacement_sequence {
                return Err(
                    "host state was restored since capture; recapture the conversion preview before writing"
                        .into(),
                );
            }
            conversion.commit(draft, bpm).map(|_| ())
        })
    }

    pub(crate) fn reset_envelope_controls(&mut self, envelope: usize) -> tresult {
        if !(1..=3).contains(&envelope) {
            return kInvalidArgument;
        }
        self.mutate_local_patch(|draft| reset_envelope(draft, envelope).map(|_| ()))
    }

    pub(crate) fn set_matrix_route_present(&mut self, slot: u64, present: bool) -> tresult {
        self.mutate_local_patch(|draft| draft.set_route_present(slot, present))
    }

    pub(crate) fn set_matrix_route_field(
        &mut self,
        slot: u64,
        field: RouteField,
        wire: &serde_json::Value,
    ) -> tresult {
        let value = match wire {
            serde_json::Value::Null => None,
            serde_json::Value::String(value) => Some(value.as_str()),
            _ => return kInvalidArgument,
        };
        self.mutate_local_patch(|draft| draft.set_route_field(slot, field, value))
    }

    fn performance_mappings_for_draft(draft: &Draft) -> Vec<rizz_vm::forge::Mapping> {
        let Some(factory) = presets::find(draft.name()) else {
            return Vec::new();
        };
        ForgePreset::from_factory(factory)
            .map(|preset| preset.mappings)
            .unwrap_or_default()
    }

    pub(crate) fn performance_mapping_views(
        &mut self,
    ) -> Option<Vec<rizz_vm::forge::performance::PerformanceMappingView>> {
        let (draft, _) = self.mirrored_session_draft()?;
        let mappings = Self::performance_mappings_for_draft(&draft);
        let views = mappings
            .iter()
            .take(PERFORMANCE_MAPPING_LIMIT)
            .map(|mapping| performance_mapping_view(&draft, mapping))
            .collect::<Result<Vec<_>, _>>()
            .ok()?;
        (views.len() == mappings.len().min(PERFORMANCE_MAPPING_LIMIT)).then_some(views)
    }

    fn begin_performance_impl(&mut self, mapping_index: usize) -> tresult {
        if mapping_index >= PERFORMANCE_MAPPING_LIMIT
            || self.gesture.is_some()
            || self.filter_gesture.is_some()
            || self.filter_frequency_gesture.is_some()
            || self.performance_gesture.is_some()
        {
            return kResultFalse;
        }
        let mut mirrored = None;
        for _ in 0..4 {
            let structural_revision = self.channel.structural_sequence();
            let Some((_, draft)) = self.mirrored_draft_with_probe(0, &mut |_| {}) else {
                return kResultFalse;
            };
            if structural_revision == self.channel.structural_sequence() {
                mirrored = Some((structural_revision, draft));
                break;
            }
        }
        let Some((structural_revision, draft)) = mirrored else {
            return kResultFalse;
        };
        let mappings = Self::performance_mappings_for_draft(&draft);
        let Some(mapping) = mappings.get(mapping_index).cloned() else {
            return kInvalidArgument;
        };
        let view = performance_mapping_view(&draft, &mapping);
        if view.is_err() || view.is_ok_and(|view| !view.enabled) {
            return kResultFalse;
        }
        let transaction = if performance::is_wobble_rate_mapping(&mapping) {
            None
        } else {
            performance_mapping_transaction_begin(&draft, &mapping).ok()
        };
        if transaction.is_none() && !performance::is_wobble_rate_mapping(&mapping) {
            return kResultFalse;
        }
        if self.session_baseline.is_none() {
            self.session_baseline = Some((structural_revision, draft.patch().clone()));
        }
        self.performance_gesture = Some(SharedPerformanceGesture {
            mapping_index,
            mapping,
            structural_revision,
            opening_patch: draft.patch().clone(),
            draft,
            transaction,
        });
        kResultOk
    }

    pub(crate) fn begin_performance_mapping(&mut self, mapping_index: usize) -> tresult {
        self.begin_performance_impl(mapping_index)
    }

    fn performance_fresh(gesture: &SharedPerformanceGesture, channel: &HostGestureChannel) -> bool {
        channel.structural_sequence() == gesture.structural_revision
    }

    fn mutate_performance(
        &mut self,
        mutate: impl FnOnce(&mut SharedPerformanceGesture) -> Result<bool, String>,
    ) -> tresult {
        let Some(gesture) = self.performance_gesture.as_mut() else {
            return kResultFalse;
        };
        if !Self::performance_fresh(gesture, &self.channel) {
            return kResultFalse;
        }
        match mutate(gesture) {
            Ok(_) => kResultOk,
            Err(_) => kResultFalse,
        }
    }

    pub(crate) fn set_performance_position(&mut self, position: f64) -> tresult {
        if !position.is_finite() || !(0. ..=1.).contains(&position) {
            return kResultFalse;
        }
        self.mutate_performance(|gesture| {
            if let Some(transaction) = gesture.transaction.as_mut() {
                performance_mapping_transaction_set_position(
                    transaction,
                    &mut gesture.draft,
                    &gesture.mapping,
                    position,
                )
            } else {
                performance_mapping_set_position(&mut gesture.draft, &gesture.mapping, position)
            }
        })
    }

    pub(crate) fn step_performance_mapping(&mut self, steps: f64, fine: bool) -> tresult {
        if !steps.is_finite() {
            return kResultFalse;
        }
        self.mutate_performance(|gesture| {
            performance_mapping_step(&mut gesture.draft, &gesture.mapping, steps, fine)
        })
    }

    pub(crate) fn type_performance_mapping(&mut self, text: &str) -> tresult {
        self.mutate_performance(|gesture| {
            performance_mapping_type(&mut gesture.draft, &gesture.mapping, text)
        })
    }

    pub(crate) fn performance_mapping_parse_error(
        &self,
        mapping_index: usize,
        text: &str,
    ) -> Option<String> {
        let (_, draft) = self.mirrored_draft_with_probe(0, &mut |_| {})?;
        let mappings = Self::performance_mappings_for_draft(&draft);
        let mapping = mappings.get(mapping_index)?.clone();
        let mut probe = Draft::new(draft.target(), draft.patch().clone()).ok()?;
        performance_mapping_type(&mut probe, &mapping, text).err()
    }

    fn finish_performance(&mut self, cancel: bool, close: bool) -> tresult {
        let Some(mut gesture) = self.performance_gesture.take() else {
            return kResultFalse;
        };
        if close || cancel {
            // The adapter mirrors performance edits locally until commit, so
            // abandoning the draft restores the opening representation exactly
            // without touching unrelated host state.
            return kResultOk;
        }
        if !Self::performance_fresh(&gesture, &self.channel) {
            return kResultFalse;
        }
        let mut changed = gesture.draft.patch() != &gesture.opening_patch;
        if let Some(transaction) = gesture.transaction.take() {
            match transaction.commit(&mut gesture.draft) {
                Ok(ScalarGestureEnd::Commit {
                    changed: scalar_changed,
                }) => {
                    changed |= scalar_changed;
                }
                Ok(ScalarGestureEnd::Cancel { .. }) => return kResultFalse,
                Err(_) => return kResultFalse,
            }
        }
        if changed {
            if !self.channel.replace_local_patch(gesture.draft.patch()) {
                return kResultFalse;
            }
            let _ = self.channel.notify_param_values_changed();
        }
        let _ = gesture.mapping_index;
        kResultOk
    }

    pub(crate) fn cached_filter_response_view(
        &mut self,
        draft: &Draft,
        n: usize,
        width: f32,
        height: f32,
    ) -> Result<FilterResponseSectionView, String> {
        if !(1..=2).contains(&n)
            || !width.is_finite()
            || !height.is_finite()
            || width <= 0.
            || height <= 0.
        {
            return Err("Invalid Forge filter response view request".into());
        }
        let index = n - 1;
        let response = Response::read(draft, n);
        let width_bits = width.to_bits();
        let height_bits = height.to_bits();
        if let Some((cached_response, cached_width, cached_height, view)) =
            self.filter_section_cache[index].as_ref()
            && cached_response == &response
            && *cached_width == width_bits
            && *cached_height == height_bits
        {
            return Ok(view.clone());
        }
        let view = filter_response_view(draft, n, width, height)?;
        self.filter_section_cache[index] = Some((response, width_bits, height_bits, view.clone()));
        Ok(view)
    }

    pub(crate) fn cached_oscillator_section_view(
        &mut self,
        draft: &Draft,
        number: usize,
        width: f32,
        height: f32,
    ) -> Result<OscillatorSectionView, String> {
        if !(1..=2).contains(&number) {
            return Err("Forge oscillator number must be 1 or 2".into());
        }
        let index = number - 1;
        let settings = oscillator_section_settings(draft, number)
            .ok_or("Forge oscillator settings are unavailable")?;
        let table = settings[0]
            .as_str()
            .ok_or("Forge oscillator table is unavailable")?;
        let recipe = recipes::find(table)
            .ok_or_else(|| format!("Unknown Forge oscillator table {table}"))?;
        if self.oscillator_frames[index]
            .as_ref()
            .is_none_or(|frames| frames.name != recipe.name)
        {
            self.oscillator_frames[index] = Some(Frames::build(recipe));
            self.oscillator_section_cache[index] = None;
        }
        let width_bits = width.to_bits();
        let height_bits = height.to_bits();
        if let Some((cached_settings, cached_width, cached_height, view)) =
            self.oscillator_section_cache[index].as_ref()
            && cached_settings == &settings
            && *cached_width == width_bits
            && *cached_height == height_bits
        {
            return Ok(view.clone());
        }
        let frames = self.oscillator_frames[index]
            .as_ref()
            .ok_or("Forge oscillator frame bank is unavailable")?;
        let view = oscillator_section_view_with_frames(draft, number, width, height, frames)?;
        self.oscillator_section_cache[index] =
            Some((settings, width_bits, height_bits, view.clone()));
        Ok(view)
    }

    pub(crate) fn begin_filter_drag(&mut self, filter: usize) -> tresult {
        if !(1..=2).contains(&filter)
            || self.gesture.is_some()
            || self.filter_gesture.is_some()
            || self.filter_frequency_gesture.is_some()
            || self.performance_gesture.is_some()
        {
            return kResultFalse;
        }
        let host_index = filter - 1;
        let mut mirrored = None;
        for _ in 0..4 {
            let structural_revision = self.channel.structural_sequence();
            let Some((host_revision, draft)) =
                self.mirrored_draft_with_probe(host_index, &mut |_| {})
            else {
                return kResultFalse;
            };
            if structural_revision == self.channel.structural_sequence() {
                mirrored = Some((structural_revision, host_revision, draft));
                break;
            }
        }
        let Some((structural_revision, host_revision, draft)) = mirrored else {
            return kResultFalse;
        };
        let Some(drag) = FilterDrag::begin(&draft, filter) else {
            return kResultFalse;
        };
        if self.session_baseline.is_none() {
            self.session_baseline = Some((structural_revision, draft.patch().clone()));
        }
        self.filter_gesture = Some(SharedFilterGesture {
            filter,
            host_index,
            structural_revision,
            host_revision,
            draft,
            drag,
        });
        kResultOk
    }

    fn filter_fresh(gesture: &SharedFilterGesture, channel: &HostGestureChannel) -> bool {
        channel.structural_sequence() == gesture.structural_revision
            && channel.revision(gesture.host_index) == gesture.host_revision
            && !channel.host_write_in_progress(gesture.host_index)
    }

    pub(crate) fn drag_filter(&mut self, cutoff_delta: f64, resonance_delta: f64) -> tresult {
        if !cutoff_delta.is_finite() || !resonance_delta.is_finite() {
            return kResultFalse;
        }
        let Some(gesture) = self.filter_gesture.as_mut() else {
            return kResultFalse;
        };
        if !Self::filter_fresh(gesture, &self.channel) {
            return kResultFalse;
        }
        match gesture
            .drag
            .change(&mut gesture.draft, cutoff_delta, resonance_delta)
        {
            Ok(_) => kResultOk,
            Err(_) => kResultFalse,
        }
    }

    fn finish_filter(&mut self, cancel: bool, close: bool) -> tresult {
        let Some(mut gesture) = self.filter_gesture.take() else {
            return kResultFalse;
        };
        if close {
            // No host automation gesture is opened for direct filter graph
            // manipulation; closing only abandons the unpublished local draft.
            return kResultOk;
        }
        let fresh = Self::filter_fresh(&gesture, &self.channel);
        if !fresh {
            return kResultFalse;
        }
        let end = if cancel {
            gesture.drag.cancel(&mut gesture.draft)
        } else {
            gesture.drag.commit(&mut gesture.draft)
        };
        match end {
            Ok(ScalarGestureEnd::Commit { changed: true }) => {
                let cutoff_key = format!("filter{}.cutoff", gesture.filter);
                let Some(cutoff) = ScalarControl::bind(&gesture.draft, &cutoff_key) else {
                    return kResultFalse;
                };
                if self.channel.replace_local_patch_with_host_scalar(
                    gesture.draft.patch(),
                    gesture.host_index,
                    cutoff.normalized(),
                ) {
                    let _ = self.channel.notify_param_values_changed();
                    kResultOk
                } else {
                    kResultFalse
                }
            }
            Ok(ScalarGestureEnd::Commit { .. }) | Ok(ScalarGestureEnd::Cancel { .. }) => kResultOk,
            Err(_) => kResultFalse,
        }
    }

    pub(crate) fn commit_filter_drag(&mut self) -> tresult {
        self.finish_filter(false, false)
    }

    pub(crate) fn cancel_filter_drag(&mut self) -> tresult {
        self.finish_filter(true, false)
    }

    fn filter_frequency_fresh(
        gesture: &SharedFilterFrequencyGesture,
        channel: &HostGestureChannel,
    ) -> bool {
        channel.structural_sequence() == gesture.structural_revision
            && channel.revision(gesture.host_index) == gesture.host_revision
            && !channel.host_write_in_progress(gesture.host_index)
    }

    fn filter_frequency_normalized(draft: &Draft, filter: usize) -> Option<f64> {
        ScalarControl::bind(draft, &format!("filter{filter}.cutoff"))
            .map(|control| control.normalized())
    }

    fn perform_filter_frequency_gesture(
        gesture: &SharedFilterFrequencyGesture,
        channel: &HostGestureChannel,
    ) -> tresult {
        let Some(normalized) = Self::filter_frequency_normalized(&gesture.draft, gesture.filter)
        else {
            return kResultFalse;
        };
        if Self::host_superseded(gesture.host_index, gesture.host_revision, channel) {
            kResultFalse
        } else {
            Self::perform_preserving_host(channel, gesture.host_index, gesture.host_revision, normalized)
        }
    }

    fn prepare_filter_frequency_drag(&self, filter: usize) -> Option<SharedFilterFrequencyGesture> {
        if !(1..=2).contains(&filter)
            || self.gesture.is_some()
            || self.filter_gesture.is_some()
            || self.filter_frequency_gesture.is_some()
            || self.performance_gesture.is_some()
        {
            return None;
        }
        let host_index = filter - 1;
        let mut mirrored = None;
        for _ in 0..4 {
            let structural_revision = self.channel.structural_sequence();
            let (host_revision, draft) =
                self.mirrored_draft_with_probe(host_index, &mut |_| {})?;
            if structural_revision == self.channel.structural_sequence() {
                mirrored = Some((structural_revision, host_revision, draft));
                break;
            }
        }
        let (structural_revision, host_revision, draft) = mirrored?;
        let edit = FilterFrequencyEdit::begin(&draft, filter)?;
        Some(SharedFilterFrequencyGesture {
            filter,
            host_index,
            structural_revision,
            host_revision,
            draft,
            edit,
        })
    }

    pub(crate) fn begin_filter_frequency_drag(&mut self, filter: usize) -> tresult {
        let Some(gesture) = self.prepare_filter_frequency_drag(filter) else {
            return kResultFalse;
        };
        let Some(baseline) = Self::filter_frequency_normalized(&gesture.draft, filter) else {
            return kResultFalse;
        };
        let result = self.channel.begin_edit(gesture.host_index);
        if result == kResultOk {
            self.channel
                .note_editor_gesture_baseline(gesture.host_index, baseline);
            self.filter_frequency_gesture = Some(gesture);
        }
        result
    }

    pub(crate) fn drag_filter_frequency(&mut self, travel: f64) -> tresult {
        if !travel.is_finite() {
            return kResultFalse;
        }
        let Some(gesture) = self.filter_frequency_gesture.as_mut() else {
            return kResultFalse;
        };
        if !Self::filter_frequency_fresh(gesture, &self.channel) {
            return kResultFalse;
        }
        match gesture.edit.drag_axis(&mut gesture.draft, travel) {
            Ok(true) => Self::perform_filter_frequency_gesture(gesture, &self.channel),
            Ok(false) => kResultOk,
            Err(_) => kResultFalse,
        }
    }

    fn finish_filter_frequency(&mut self, cancel: bool, close: bool) -> tresult {
        let Some(mut gesture) = self.filter_frequency_gesture.take() else {
            return kResultFalse;
        };
        if close {
            return self.channel.end_edit(gesture.host_index);
        }
        let fresh = Self::filter_frequency_fresh(&gesture, &self.channel);
        let filter = gesture.filter;
        let host_index = gesture.host_index;
        let host_revision = gesture.host_revision;
        let mut result = if fresh { kResultOk } else { kResultFalse };
        #[cfg(test)]
        let mut rollback_evidence = FilterFrequencyRollbackEvidence {
            cancel,
            active: false,
            predicted: false,
            observed: false,
        };
        if fresh {
            let rollback = gesture.edit.rollback_state(&gesture.draft).ok();
            let rollback_active = rollback.as_ref().is_some_and(|state| {
                state.status == FilterFrequencyRollbackStatus::Active
                    && state.focus_escape_is_host_cancellation
                    && state.incoming_host_replacement_invalidates
            });
            #[cfg(test)]
            {
                rollback_evidence.active = rollback_active;
            }
            if !rollback_active {
                result = kResultFalse;
            } else {
                let end = if cancel {
                    gesture.edit.focus_escape(&mut gesture.draft)
                } else {
                    gesture.edit.commit(&mut gesture.draft)
                };
                match end {
                    Ok(ScalarGestureEnd::Cancel { restored }) => {
                        #[cfg(test)]
                        {
                            rollback_evidence.predicted = rollback
                                .as_ref()
                                .and_then(|state| state.cancel_would_restore)
                                .unwrap_or(false);
                            rollback_evidence.observed = restored;
                        }
                        if rollback
                            .as_ref()
                            .and_then(|state| state.cancel_would_restore)
                            != Some(restored)
                        {
                            result = kResultFalse;
                        } else if restored {
                            if let Some(normalized) =
                                Self::filter_frequency_normalized(&gesture.draft, filter)
                            {
                                let restore = if Self::host_superseded(
                                    host_index,
                                    host_revision,
                                    &self.channel,
                                ) {
                                    kResultFalse
                                } else {
                                    Self::perform_preserving_host(
                                        &self.channel,
                                        host_index,
                                        host_revision,
                                        normalized,
                                    )
                                };
                                if restore != kResultOk {
                                    result = restore;
                                }
                            } else {
                                result = kResultFalse;
                            }
                        }
                    }
                    Ok(ScalarGestureEnd::Commit { changed }) => {
                        #[cfg(test)]
                        {
                            rollback_evidence.predicted = rollback
                                .as_ref()
                                .and_then(|state| state.commit_would_change)
                                .unwrap_or(false);
                            rollback_evidence.observed = changed;
                        }
                        if rollback
                            .as_ref()
                            .and_then(|state| state.commit_would_change)
                            != Some(changed)
                        {
                            result = kResultFalse;
                        }
                    }
                    Err(_) => result = kResultFalse,
                }
            }
        }
        if !fresh {
            let _ = Self::reconcile_host_value(&self.channel, host_index);
        }
        let end = self.channel.end_edit(host_index);
        #[cfg(test)]
        {
            self.last_filter_frequency_rollback = Some(rollback_evidence);
        }
        if result == kResultOk { end } else { result }
    }

    #[cfg(test)]
    pub(crate) fn test_filter_frequency_rollback_evidence(
        &self,
    ) -> Option<FilterFrequencyRollbackEvidence> {
        self.last_filter_frequency_rollback
    }

    pub(crate) fn commit_filter_frequency_drag(&mut self) -> tresult {
        self.finish_filter_frequency(false, false)
    }

    pub(crate) fn cancel_filter_frequency_drag(&mut self) -> tresult {
        self.finish_filter_frequency(true, false)
    }

    fn move_filter_frequency_once(&mut self, filter: usize, amount: f64, cents: bool) -> tresult {
        if !amount.is_finite() || self.begin_filter_frequency_drag(filter) != kResultOk {
            return kResultFalse;
        }
        let moved = {
            let Some(gesture) = self.filter_frequency_gesture.as_mut() else {
                return kResultFalse;
            };
            if !Self::filter_frequency_fresh(gesture, &self.channel) {
                kResultFalse
            } else {
                let result = if cents {
                    gesture.edit.move_cents(&mut gesture.draft, amount)
                } else {
                    gesture.edit.move_octaves(&mut gesture.draft, amount)
                };
                match result {
                    Ok(true) => Self::perform_filter_frequency_gesture(gesture, &self.channel),
                    Ok(false) => kResultOk,
                    Err(_) => kResultFalse,
                }
            }
        };
        if moved != kResultOk {
            let _ = self.cancel_filter_frequency_drag();
            return kResultFalse;
        }
        self.commit_filter_frequency_drag()
    }

    pub(crate) fn move_filter_frequency_octaves_once(
        &mut self,
        filter: usize,
        octaves: f64,
    ) -> tresult {
        self.move_filter_frequency_once(filter, octaves, false)
    }

    pub(crate) fn move_filter_frequency_cents_once(&mut self, filter: usize, cents: f64) -> tresult {
        self.move_filter_frequency_once(filter, cents, true)
    }

    /// Commit one strict whole-semitone/octave keyboard step through the
    /// shared normalized-axis transaction. The shared refusal is evaluated
    /// before `beginEdit`, so endpoint overflow emits no host gesture at all.
    pub(crate) fn step_filter_frequency_pitch_once(
        &mut self,
        filter: usize,
        unit: FilterFrequencyPitchStepUnit,
        steps: i32,
    ) -> Result<bool, String> {
        let mut gesture = self
            .prepare_filter_frequency_drag(filter)
            .ok_or_else(|| "Forge cutoff pitch step gesture is unavailable".to_owned())?;
        let baseline = Self::filter_frequency_normalized(&gesture.draft, filter)
            .ok_or_else(|| "Forge cutoff pitch step baseline is unavailable".to_owned())?;
        if !Self::filter_frequency_fresh(&gesture, &self.channel) {
            return Err("Forge cutoff pitch step was superseded before input".into());
        }
        let changed = gesture.edit.step_pitch(&mut gesture.draft, unit, steps)?;
        if !Self::filter_frequency_fresh(&gesture, &self.channel) {
            return Err("Forge cutoff pitch step was superseded before host notification".into());
        }
        if self.channel.begin_edit(gesture.host_index) != kResultOk {
            return Err("Forge cutoff pitch step host gesture is unavailable".into());
        }
        self.channel
            .note_editor_gesture_baseline(gesture.host_index, baseline);
        self.filter_frequency_gesture = Some(gesture);
        if changed {
            let performed = {
                let Some(gesture) = self.filter_frequency_gesture.as_ref() else {
                    return Err("Forge cutoff pitch step gesture is unavailable".into());
                };
                Self::perform_filter_frequency_gesture(gesture, &self.channel)
            };
            if performed != kResultOk {
                let _ = self.cancel_filter_frequency_drag();
                return Err("Forge cutoff pitch step host write was superseded".into());
            }
        }
        if self.commit_filter_frequency_drag() != kResultOk {
            return Err("Forge cutoff pitch step commit failed".into());
        }
        Ok(changed)
    }

    fn begin_transaction_with_probe(
        &self,
        key: &str,
        index: usize,
        local: bool,
        probe: &mut dyn FnMut(&'static str),
    ) -> Option<SharedScalarGesture> {
        let (host_revision, draft, structural_revision) = if local {
            let mut mirrored = None;
            for _ in 0..4 {
                let before = self.channel.structural_sequence();
                let (host_revision, draft) = self.mirrored_draft_with_probe(index, probe)?;
                if before == self.channel.structural_sequence() {
                    mirrored = Some((host_revision, draft, before));
                    break;
                }
            }
            mirrored?
        } else {
            let (host_revision, draft) = self.mirrored_draft_with_probe(index, probe)?;
            (host_revision, draft, 0)
        };
        let transaction = ScalarTransaction::begin(&draft, key)?;
        let revision = if local {
            structural_revision
        } else {
            host_revision
        };
        Some(SharedScalarGesture {
            index: if local { LOCAL_SCALAR_INDEX } else { index },
            revision,
            local,
            draft,
            transaction,
            drag: None,
        })
    }

    fn begin_impl(&mut self, key: &str, probe: &mut dyn FnMut(&'static str)) -> tresult {
        let host_index = DESCRIPTORS[..7]
            .iter()
            .position(|descriptor| descriptor.key == key);
        let local = host_index.is_none() && local_scalar_key(key);
        if host_index.is_none() && !local {
            return kInvalidArgument;
        }
        if self.gesture.is_some()
            || self.filter_gesture.is_some()
            || self.filter_frequency_gesture.is_some()
            || self.performance_gesture.is_some()
        {
            return kResultFalse;
        }
        let mirror_index = host_index.unwrap_or(0);
        let Some(gesture) = self.begin_transaction_with_probe(key, mirror_index, local, probe)
        else {
            return kResultFalse;
        };
        if local {
            if self.session_baseline.is_none() {
                self.session_baseline = Some((
                    self.channel.structural_sequence(),
                    gesture.draft.patch().clone(),
                ));
            }
            self.gesture = Some(gesture);
            return kResultOk;
        }
        let index = host_index.unwrap();
        let baseline = gesture.transaction.baseline_normalized();
        let result = self.channel.begin_edit(index);
        if result == kResultOk {
            self.channel.note_editor_gesture_baseline(index, baseline);
            self.gesture = Some(gesture);
        }
        result
    }

    pub(crate) fn begin(&mut self, key: &str) -> tresult {
        self.begin_impl(key, &mut |_| {})
    }

    #[cfg(test)]
    pub(crate) fn begin_with_probe(
        &mut self,
        key: &str,
        probe: &mut dyn FnMut(&'static str),
    ) -> tresult {
        self.begin_impl(key, probe)
    }

    fn fresh(gesture: &SharedScalarGesture, channel: &HostGestureChannel) -> bool {
        if gesture.local {
            channel.structural_sequence() == gesture.revision
        } else {
            channel.revision(gesture.index) == gesture.revision
                && !channel.host_write_in_progress(gesture.index)
        }
    }

    fn host_superseded(index: usize, revision: u64, channel: &HostGestureChannel) -> bool {
        channel.revision(index) != revision || channel.host_write_in_progress(index)
    }

    fn reconcile_host_value_with_probe(
        channel: &HostGestureChannel,
        index: usize,
        probe: &mut dyn FnMut(&'static str),
    ) -> bool {
        // The mirror can advance between reading it and acquiring the control
        // lock. Treat repair as a bounded seqlock-style transaction: validate
        // the mirror/bank snapshot before writing, then prove no host writer
        // started or finished anywhere in the write window and no writer
        // remains active. Revision validation removes the even/odd sequence
        // ABA case. The bank write itself is a guarded compare-exchange against
        // the bank value captured with the mirror, so a concurrent host bank
        // write makes the repair fail instead of being overwritten by a stale
        // mirror. If another write overlaps, retry with the newer mirror. A
        // host write that starts after the final validation writes the bank
        // later and therefore wins without repair.
        for _ in 0..4 {
            let sequence_before = channel.host_write_sequence(index);
            let revision_before = channel.revision(index);
            let host = channel.authoritative_host_value(index);
            let bank_before = channel.value(index);
            probe("reconcile_after_mirror_before_write");
            let sequence_validated = channel.host_write_sequence(index);
            let revision_validated = channel.revision(index);
            if sequence_validated != sequence_before
                || revision_validated != revision_before
                || channel.host_write_in_progress(index)
            {
                continue;
            }
            probe("reconcile_after_validation_before_write");
            if !channel.write_value_if_current(index, bank_before, host) {
                continue;
            }
            let sequence_after = channel.host_write_sequence(index);
            let revision_after = channel.revision(index);
            if sequence_after == sequence_before
                && revision_after == revision_before
                && !channel.host_write_in_progress(index)
            {
                return true;
            }
        }
        false
    }

    fn reconcile_host_value(channel: &HostGestureChannel, index: usize) -> bool {
        Self::reconcile_host_value_with_probe(channel, index, &mut |_| {})
    }

    fn perform_preserving_host_with_probe(
        channel: &HostGestureChannel,
        index: usize,
        revision: u64,
        value: f64,
        probe: &mut dyn FnMut(&'static str),
    ) -> tresult {
        // Write locally first, then validate before notifying. A host write
        // completed before this validation suppresses the stale performEdit
        // instead of relying on a late repair that cannot unsend the callback.
        // The validation/notify gap cannot be closed lock-free; a host write
        // there is repaired after notification and reported as superseding.
        if !channel.write_value_only(index, value) {
            return kResultFalse;
        }
        probe("perform_after_write_before_validate");
        if Self::host_superseded(index, revision, channel) {
            let _ = Self::reconcile_host_value_with_probe(channel, index, probe);
            return kResultFalse;
        }
        probe("perform_after_validation_before_notify");
        let result = channel.notify_perform_edit(index, value);
        if Self::host_superseded(index, revision, channel) {
            let _ = Self::reconcile_host_value_with_probe(channel, index, probe);
            return kResultFalse;
        }
        result
    }

    fn perform_preserving_host(
        channel: &HostGestureChannel,
        index: usize,
        revision: u64,
        value: f64,
    ) -> tresult {
        Self::perform_preserving_host_with_probe(channel, index, revision, value, &mut |_| {})
    }

    fn change(&mut self, input: Gesture) -> tresult {
        let Some(gesture) = self.gesture.as_mut() else {
            return kResultFalse;
        };
        if !Self::fresh(gesture, &self.channel) {
            return kResultFalse;
        }
        match gesture.transaction.change(&mut gesture.draft, input) {
            Ok(true) => {
                if gesture.local {
                    kResultOk
                } else {
                    let normalized = gesture.transaction.control().normalized();
                    if Self::host_superseded(gesture.index, gesture.revision, &self.channel) {
                        kResultFalse
                    } else {
                        Self::perform_preserving_host(
                            &self.channel,
                            gesture.index,
                            gesture.revision,
                            normalized,
                        )
                    }
                }
            }
            Ok(false) => kResultOk,
            Err(_) => kResultFalse,
        }
    }

    pub(crate) fn change_position(&mut self, value: f64) -> tresult {
        if !(0.0..=1.0).contains(&value) {
            return kResultFalse;
        }
        self.change(Gesture::SetPosition(value))
    }

    pub(crate) fn drag_rotary(
        &mut self,
        dx: f32,
        dy: f32,
        modifiers: RotaryInputModifiers,
    ) -> tresult {
        let Some(gesture) = self.gesture.as_mut() else {
            return kResultFalse;
        };
        if !Self::fresh(gesture, &self.channel) {
            return kResultFalse;
        }
        let drag = gesture
            .drag
            .get_or_insert_with(|| rotary_control_drag_begin(&gesture.transaction, modifiers));
        match rotary_control_drag_input(
            drag,
            &mut gesture.transaction,
            &mut gesture.draft,
            dx,
            dy,
            modifiers,
        ) {
            Ok(true) => {
                if gesture.local {
                    kResultOk
                } else {
                    let normalized = gesture.transaction.control().normalized();
                    if Self::host_superseded(gesture.index, gesture.revision, &self.channel) {
                        kResultFalse
                    } else {
                        Self::perform_preserving_host(
                            &self.channel,
                            gesture.index,
                            gesture.revision,
                            normalized,
                        )
                    }
                }
            }
            Ok(false) => kResultOk,
            Err(_) => kResultFalse,
        }
    }

    #[cfg(test)]
    pub(crate) fn drag_osc1_position(&mut self, dx: f32, dy: f32, fine: bool) -> tresult {
        self.drag_rotary(
            dx,
            dy,
            rizz_vm::forge::control::rotary_input_modifiers(fine, false, false, false),
        )
    }

    pub(crate) fn step_with_fine(&mut self, units: f64, fine: bool) -> tresult {
        if !units.is_finite() {
            return kResultFalse;
        }
        let input = {
            let Some(gesture) = self.gesture.as_ref() else {
                return kResultFalse;
            };
            gesture.transaction.control().step_gesture(units, fine)
        };
        self.change(input)
    }

    pub(crate) fn step(&mut self, units: f64) -> tresult {
        self.step_with_fine(units, false)
    }

    pub(crate) fn change_plain(&mut self, plain: f64) -> tresult {
        if !plain.is_finite() {
            return kResultFalse;
        }
        self.change(Gesture::SetPlain(plain))
    }

    pub(crate) fn type_text(&mut self, text: &str) -> tresult {
        self.change(Gesture::Type(text.into()))
    }

    pub(crate) fn reset(&mut self) -> tresult {
        self.change(Gesture::Reset)
    }

    fn finish_with_probe(
        &mut self,
        cancel: bool,
        close: bool,
        probe: &mut dyn FnMut(&'static str),
    ) -> tresult {
        if self.performance_gesture.is_some() {
            return self.finish_performance(cancel, close);
        }
        let Some(mut gesture) = self.gesture.take() else {
            return kResultFalse;
        };
        let fresh = Self::fresh(&gesture, &self.channel);
        probe("finish_after_freshness");
        let mut result = if fresh || close {
            kResultOk
        } else {
            kResultFalse
        };
        if !close && fresh {
            let end = if cancel {
                gesture.transaction.cancel(&mut gesture.draft)
            } else {
                gesture.transaction.commit(&mut gesture.draft)
            };
            match end {
                Ok(ScalarGestureEnd::Cancel { restored: true }) if !gesture.local => {
                    if let Some(control) =
                        ScalarControl::bind(&gesture.draft, DESCRIPTORS[gesture.index].key)
                    {
                        if Self::host_superseded(gesture.index, gesture.revision, &self.channel) {
                            result = kResultFalse;
                        } else {
                            let restore = Self::perform_preserving_host_with_probe(
                                &self.channel,
                                gesture.index,
                                gesture.revision,
                                control.normalized(),
                                probe,
                            );
                            if restore != kResultOk {
                                result = restore;
                            }
                        }
                    } else {
                        result = kResultFalse;
                    }
                }
                Ok(ScalarGestureEnd::Commit { changed: true }) if gesture.local => {
                    if !self.channel.replace_local_patch(gesture.draft.patch()) {
                        result = kResultFalse;
                    } else {
                        // Structural lanes have no host parameter IDs, so the
                        // one available dirty notification is the same
                        // restartComponent(kParamValuesChanged) batch signal
                        // used for factory selection. It is not an automation
                        // gesture and does not expose or alias a parameter.
                        let _ = self.channel.notify_param_values_changed();
                    }
                }
                Ok(ScalarGestureEnd::Cancel { .. }) | Ok(ScalarGestureEnd::Commit { .. }) => {}
                Err(_) => result = kResultFalse,
            }
        }
        if !fresh && !gesture.local {
            // A superseding host write owns the bank even if a perform race
            // already wrote a later local draft into it. Repairing to the last
            // validated authoritative host value is not user writeback: it
            // prevents the stale draft from being serialized after the host
            // wins and then stops emitting parameter-change queues.
            let _ = Self::reconcile_host_value(&self.channel, gesture.index);
        }
        if gesture.local {
            return result;
        }
        // Closing the editor never writes a baseline or current value back.
        // It only closes the host gesture so automation recording is not left open.
        let end = self.channel.end_edit(gesture.index);
        if result == kResultOk { end } else { result }
    }

    fn finish(&mut self, cancel: bool, close: bool) -> tresult {
        self.finish_with_probe(cancel, close, &mut |_| {})
    }

    pub(crate) fn commit(&mut self) -> tresult {
        self.finish(false, false)
    }

    pub(crate) fn cancel(&mut self) -> tresult {
        self.finish(true, false)
    }

    #[cfg(test)]
    pub(crate) fn cancel_with_probe(&mut self, probe: &mut dyn FnMut(&'static str)) -> tresult {
        self.finish_with_probe(true, false, probe)
    }

    pub(crate) fn close_without_writeback(&mut self) -> tresult {
        let result = if self.gesture.is_some() {
            self.finish(false, true)
        } else {
            kResultOk
        };
        let frequency_result = if self.filter_frequency_gesture.is_some() {
            self.finish_filter_frequency(false, true)
        } else {
            kResultOk
        };
        self.filter_gesture.take();
        self.performance_gesture.take();
        if result == kResultOk {
            frequency_result
        } else {
            result
        }
    }
}
