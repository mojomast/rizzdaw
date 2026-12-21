//! Host-neutral binding between a native Forge instrument slot and a local
//! patch draft. Consumers keep document ownership, undo publication, print
//! rendering and plugin gesture calls; this session only proves that edits
//! still belong to the exact slot state that opened them.

use super::{Draft, Request, Target};
use rizz_core::{NativeInstrumentSlot, Track};
use serde_json::Value;

/// One open editor session for a typed native Forge instrument slot.
///
/// Native hosts should construct this after resolving track selection and an
/// undo/project revision, render or mutate only `draft()`, and call
/// [`SlotEditor::apply_request`] immediately before publishing their single
/// undoable Apply. Cancel is local and must not create an undo entry. Plugin
/// hosts can use the same identity checks around their consumer-owned stable
/// parameter IDs, but keep `beginEdit`/`performEdit`/`endEdit` in the plugin
/// adapter.
pub struct SlotEditor {
    draft: Draft,
    target: Target,
    original_patch: Value,
    original_patch_json: String,
}

impl std::fmt::Debug for SlotEditor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SlotEditor")
            .field("target", &self.target)
            .field("dirty", &self.draft.dirty())
            .finish_non_exhaustive()
    }
}

impl SlotEditor {
    /// Open the enabled typed native instrument on `track` at the host's
    /// current undo/project revision.
    pub fn open(track: &Track, revision: u64) -> Result<Self, String> {
        let slot = enabled_slot(track)?;
        let patch: Value = serde_json::from_str(&slot.patch_json)
            .map_err(|e| format!("Invalid Forge patch: {e}"))?;
        let target = Target {
            track: track.id(),
            slot: slot.id,
            revision,
        };
        let draft = Draft::new(target, patch.clone())?;
        Ok(Self {
            draft,
            target,
            original_patch: patch,
            original_patch_json: slot.patch_json.clone(),
        })
    }

    pub fn draft(&self) -> &Draft {
        &self.draft
    }

    pub fn draft_mut(&mut self) -> &mut Draft {
        &mut self.draft
    }

    /// Validate that `track` and `revision` still identify the exact state
    /// that opened this editor. The exact patch string check is deliberately
    /// conservative: any replacement of the slot must be accompanied by a new
    /// host revision and a reopened editor.
    fn validate_draft_binding(&self) -> Result<(), String> {
        if self.draft.target() != self.target {
            return Err("Forge editor draft was replaced".into());
        }
        if self.draft.original() != &self.original_patch {
            return Err("Forge editor draft original does not match the opened patch".into());
        }
        Ok(())
    }

    pub fn validate(&self, track: &Track, revision: u64) -> Result<(), String> {
        self.validate_draft_binding()?;
        let target = self.target;
        if track.id() != target.track {
            return Err("Forge editor target track mismatch".into());
        }
        if revision != target.revision {
            return Err("Forge editor target revision is stale".into());
        }
        let slot = enabled_slot(track)?;
        if slot.id != target.slot {
            return Err("Forge editor target slot mismatch".into());
        }
        if slot.patch_json != self.original_patch_json {
            return Err("Forge instrument patch changed outside the editor".into());
        }
        Ok(())
    }

    /// Return the validated host Apply request, or `None` for a clean draft.
    /// This does not mutate the draft or host state. The consumer remains
    /// responsible for canonical patch staging, print rendering, undo and
    /// automation publication.
    pub fn apply_request(&self, track: &Track, revision: u64) -> Result<Option<Request>, String> {
        self.validate(track, revision)?;
        Ok(self.draft.request())
    }

    /// Discard local edits. Cancellation never retargets or publishes.
    pub fn cancel(&mut self) -> Result<(), String> {
        self.validate_draft_binding()?;
        self.draft.cancel();
        Ok(())
    }
}

fn enabled_slot(track: &Track) -> Result<&NativeInstrumentSlot, String> {
    let slot = track
        .native_instrument()
        .ok_or("Forge instrument is missing")?;
    if !slot.enabled {
        return Err("Forge instrument is disabled".into());
    }
    Ok(slot)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rizz_core::{DeviceId, Rgb, TrackId};
    use serde_json::json;

    fn fixture() -> Track {
        let preset = rizz_dsp::forge::presets::find("Wobble 1/8T").unwrap();
        Track::new(TrackId::new(), "Forge bass", Rgb::new(30, 180, 200)).with_native_instrument(
            Some(NativeInstrumentSlot {
                id: DeviceId::new(),
                enabled: true,
                patch_json: preset.patch_json(),
            }),
        )
    }

    #[test]
    fn editor_binds_real_slot_state_and_cancel_is_lossless() {
        let track = fixture();
        let slot = track.native_instrument().unwrap().clone();
        let mut editor = SlotEditor::open(&track, 41).unwrap();
        assert_eq!(editor.draft().target().track, track.id());
        assert_eq!(editor.draft().target().slot, slot.id);
        assert_eq!(editor.draft().target().revision, 41);
        assert_eq!(editor.draft().name(), "Wobble 1/8T");
        assert!(editor.apply_request(&track, 41).unwrap().is_none());

        editor.draft_mut().set_plain("osc1.pos", 0.625).unwrap();
        editor
            .draft_mut()
            .set_plain("filter1.cutoff", 2400.)
            .unwrap();
        editor.draft_mut().set_plain("env1.attack", 0.08).unwrap();
        assert!(editor.draft().dirty());
        let request = editor.apply_request(&track, 41).unwrap().unwrap();
        assert_eq!(request.target, editor.draft().target());
        assert!(request.body["set"].get("osc1.pos").is_some());
        assert!(request.body["set"].get("filter1.cutoff").is_some());
        assert!(request.body["set"].get("env1.attack").is_some());

        editor.cancel().unwrap();
        assert!(!editor.draft().dirty());
        assert_eq!(
            editor.draft().patch(),
            &serde_json::from_str::<Value>(&slot.patch_json).unwrap()
        );
        assert!(editor.apply_request(&track, 41).unwrap().is_none());
    }

    #[test]
    fn apply_rejects_stale_target_revision_slot_or_patch_before_use() {
        let track = fixture();
        let mut editor = SlotEditor::open(&track, 7).unwrap();
        editor.draft_mut().set_plain("osc1.pos", 0.875).unwrap();
        assert!(editor.draft().dirty());

        let wrong_track = Track::new(TrackId::new(), "Other", Rgb::new(1, 2, 3))
            .with_native_instrument(track.native_instrument().cloned());
        assert!(
            editor
                .apply_request(&wrong_track, 7)
                .unwrap_err()
                .contains("track")
        );
        assert!(
            editor
                .apply_request(&track, 8)
                .unwrap_err()
                .contains("revision")
        );

        let wrong_slot = track
            .clone()
            .with_native_instrument(Some(NativeInstrumentSlot {
                id: DeviceId::new(),
                ..track.native_instrument().unwrap().clone()
            }));
        assert!(
            editor
                .apply_request(&wrong_slot, 7)
                .unwrap_err()
                .contains("slot")
        );

        let mut changed = track.native_instrument().unwrap().clone();
        changed.patch_json = json!({"version":1,"set":{"osc1.pos":0.25}}).to_string();
        let changed = track.clone().with_native_instrument(Some(changed));
        assert!(
            editor
                .apply_request(&changed, 7)
                .unwrap_err()
                .contains("patch changed")
        );
        assert!(editor.draft().dirty());
    }

    #[test]
    fn staged_request_fixture_covers_replace_edit_route_depth_and_cancel() {
        let track = fixture();
        let factory = rizz_dsp::forge::presets::find("Deep Diction").unwrap();
        let replacement = crate::forge::Preset {
            name: factory.name.into(),
            patch: serde_json::from_str(&factory.patch_json()).unwrap(),
            mappings: Vec::new(),
        };
        assert!(
            replacement.patch["route"]
                .as_array()
                .unwrap()
                .iter()
                .any(|route| route["dest"] == "osc1.pos"),
            "fixture should use a preset with a moving oscillator table"
        );

        let mut editor = SlotEditor::open(&track, 31).unwrap();
        editor.draft_mut().select(&replacement).unwrap();
        editor.draft_mut().set_plain("osc1.pos", 0.62).unwrap();
        editor.draft_mut().set_plain("matrix.1.depth", 0.5).unwrap();

        let request = editor.apply_request(&track, 31).unwrap().unwrap();
        assert!(request.replace);
        assert_eq!(request.body["preset"], json!("Deep Diction"));
        assert_eq!(request.body["set"], editor.draft().patch()["set"]);
        assert_eq!(request.body["route"], editor.draft().patch()["route"]);
        assert_eq!(request.body["set"]["osc1.pos"], json!(0.62));
        assert_eq!(request.body["set"]["matrix.1.depth"], json!(0.75));
        assert!(
            request.body["route"]
                .as_array()
                .unwrap()
                .iter()
                .any(|route| route["dest"] == "osc1.pos")
        );

        editor.cancel().unwrap();
        assert!(editor.apply_request(&track, 31).unwrap().is_none());
        assert_eq!(
            editor.draft().patch(),
            &serde_json::from_str::<Value>(&track.native_instrument().unwrap().patch_json).unwrap()
        );
    }

    #[test]
    fn apply_and_cancel_reject_a_swapped_foreign_target_draft() {
        let track_a = fixture();
        let track_b = fixture();
        let mut editor_a = SlotEditor::open(&track_a, 1).unwrap();
        let mut editor_b = SlotEditor::open(&track_b, 2).unwrap();
        editor_b.draft_mut().set_plain("osc1.pos", 0.875).unwrap();
        std::mem::swap(editor_a.draft_mut(), editor_b.draft_mut());

        assert!(
            editor_a
                .apply_request(&track_b, 2)
                .unwrap_err()
                .contains("draft was replaced")
        );
        assert!(
            editor_a
                .cancel()
                .unwrap_err()
                .contains("draft was replaced")
        );
        assert!(
            editor_a.draft().dirty(),
            "rejected cancel must not discard the foreign draft"
        );

        let reopened = SlotEditor::open(&track_a, 1).unwrap();
        assert!(!reopened.draft().dirty());
    }

    #[test]
    fn apply_and_cancel_reject_a_same_target_foreign_original() {
        let track = fixture();
        let mut editor = SlotEditor::open(&track, 9).unwrap();
        let mut foreign = Draft::new(
            editor.draft().target(),
            json!({"version":1,"set":{"osc1.pos":0.25}}),
        )
        .unwrap();
        std::mem::swap(editor.draft_mut(), &mut foreign);

        assert!(
            editor
                .apply_request(&track, 9)
                .unwrap_err()
                .contains("original does not match")
        );
        assert!(
            editor
                .cancel()
                .unwrap_err()
                .contains("original does not match")
        );
        assert_eq!(editor.draft().patch()["set"]["osc1.pos"], json!(0.25));
    }

    #[test]
    fn open_rejects_missing_disabled_or_malformed_slot_state() {
        let missing = Track::new(TrackId::new(), "Audio", Rgb::new(1, 2, 3));
        assert!(
            SlotEditor::open(&missing, 1)
                .unwrap_err()
                .contains("missing")
        );

        let mut slot = fixture().native_instrument().unwrap().clone();
        slot.enabled = false;
        let disabled = missing.clone().with_native_instrument(Some(slot));
        assert!(
            SlotEditor::open(&disabled, 1)
                .unwrap_err()
                .contains("disabled")
        );

        let malformed = missing.with_native_instrument(Some(NativeInstrumentSlot {
            id: DeviceId::new(),
            enabled: true,
            patch_json: "not json".into(),
        }));
        assert!(
            SlotEditor::open(&malformed, 1)
                .unwrap_err()
                .contains("Invalid Forge patch")
        );
    }
}
