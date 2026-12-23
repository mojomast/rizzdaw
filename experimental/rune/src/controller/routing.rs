//! Mix Map changes are one validated document + plan swap, including bus creation.
use super::DocumentController;
use crate::mixer::{Intent, ReturnKind, Strip};
use anyhow::{Context, Error, Result, bail, ensure};
use rizz_core::{BuiltinKind, DeviceKind, DeviceSlot, Document, ParamValues, Rgb, Track, TrackId};
use rizz_engine::mix::{Point as MixPoint, Role, v2, validate_graph};
use serde_json::Value;
use std::sync::Arc;

pub use rizz_vm::mixer::routing::map_fields;

/// Mix Map automation is separate from faders and insert parameters. Volume
/// and pan are relative; the optional low-pass uses absolute Hz.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MixAutomationLane {
    Volume,
    Pan,
    Filter,
}

impl MixAutomationLane {
    pub fn range(self) -> (f32, f32) {
        match self {
            Self::Volume => (-60., 12.),
            Self::Pan => (-1., 1.),
            Self::Filter => (20., 20_000.),
        }
    }

    pub fn normalize(self, value: f32) -> f32 {
        let (min, max) = self.range();
        let value = value.clamp(min, max);
        match self {
            Self::Filter => (value / min).ln() / (max / min).ln(),
            _ => (value - min) / (max - min),
        }
        .clamp(0., 1.)
    }

    pub fn denormalize(self, normalized: f32) -> f32 {
        let (min, max) = self.range();
        let n = if normalized.is_finite() {
            normalized.clamp(0., 1.)
        } else {
            0.
        };
        match self {
            Self::Filter => min * (max / min).powf(n),
            _ => min + n * (max - min),
        }
    }
}

fn mix_points_mut(patch: &mut v2::Patch, lane: MixAutomationLane) -> &mut Vec<MixPoint> {
    match lane {
        MixAutomationLane::Volume => &mut patch.volume,
        MixAutomationLane::Pan => &mut patch.pan,
        MixAutomationLane::Filter => &mut patch.cutoff,
    }
}

fn put_mix_point(points: &mut Vec<MixPoint>, point: MixPoint) -> Result<()> {
    ensure!(
        point.tick >= 0 && point.value.is_finite(),
        "Invalid automation point"
    );
    match points.binary_search_by_key(&point.tick, |p| p.tick) {
        Ok(i) => points[i] = point,
        Err(_) if points.len() >= 1024 => bail!("Automation lane is full"),
        Err(i) => points.insert(i, point),
    }
    Ok(())
}

impl DocumentController {
    fn commit_routing(&mut self, label: &str, next: Document) -> Result<()> {
        ensure!(
            self.extensions.newer_schema.is_none(),
            "Newer project is read-only"
        );
        ensure!(
            !self.history.in_gesture(),
            "Finish the current gesture first"
        );
        validate_graph(&next).map_err(Error::msg)?;
        self.audio.rebuild(&next)?;
        self.history.push(label, next.into());
        Ok(())
    }

    /// Decode routing patches once per document revision for mixer strips.
    /// Destination and source lists are shared by every strip projection.
    pub fn mixer_strips(&self) -> Vec<Strip> {
        rizz_vm::mixer::routing::strips(self.project(), self.document_revision())
    }

    fn editable_route_track(&self, id: TrackId) -> Result<usize> {
        let doc = self.project();
        let index = doc
            .tracks()
            .iter()
            .position(|t| t.id() == id)
            .context("Channel no longer exists")?;
        let track = &doc.tracks()[index];
        let fields: Value = serde_json::from_str(track.passthrough().as_json().unwrap_or("{}"))?;
        ensure!(
            !["locked", "org.rizzdaw.locked"]
                .iter()
                .any(|&k| fields[k].as_bool() == Some(true)),
            "Channel is locked"
        );
        if let Some(legacy) = self.extensions.tracks.get(&id) {
            ensure!(
                legacy.keys().all(|k| fields.get(k).is_some()),
                "Channel has metadata outside the undo snapshot"
            );
        }
        Ok(index)
    }

    /// Apply one semantic mixer intent. The projection and intent are checked
    /// against the same live revision immediately before merging, so undo,
    /// redo or any unrelated document edit makes a stale control inert.
    pub fn apply_mixer_intent(&mut self, intent: Intent) -> Result<()> {
        // Shared semantic planning: the projection and intent are re-checked
        // against the same immutable document snapshot and live revision, so
        // undo, redo or any unrelated document edit makes a stale control inert.
        let doc = self.project().clone();
        let edit = rizz_vm::mixer::routing::plan(&doc, Some(self.document_revision()), intent)
            .map_err(Error::msg)?;
        match edit {
            // Rune assigns return identities and builds the modern dry return
            // with its explicit wet insert.
            rizz_vm::mixer::routing::Edit::Add(kind) => self.add_return(kind).map(drop),
            rizz_vm::mixer::routing::Edit::Replace { label, track } => {
                // Host guards the shared planner cannot own: lock and legacy
                // metadata editability on the exact target track.
                let index = self.editable_route_track(intent.track)?;
                let mut tracks = doc.tracks().to_vec();
                tracks[index] = track;
                let next = doc.as_ref().clone().with_tracks(tracks);
                // commit_routing validates the completed graph, performs the
                // audio rebuild before the history entry (failed-swap guard)
                // and refuses mid-gesture edits (Undo/Redo guard).
                self.commit_routing(label, next)
            }
        }
    }

    pub fn add_mix_bus(&mut self, role: Role) -> Result<TrackId> {
        let (base, color) = match role {
            Role::Group => ("Group", Rgb::new(84, 196, 180)),
            Role::Echo => ("Echo", Rgb::new(183, 151, 246)),
            Role::Room => ("Room", Rgb::new(104, 177, 238)),
            Role::Track => bail!("Choose a group, echo or room"),
        };
        let names: std::collections::HashSet<_> =
            self.project().tracks().iter().map(|t| t.name()).collect();
        let mut number = 1;
        while names.contains(format!("{base} {number}").as_str()) {
            number += 1;
        }
        let id = TrackId::new();
        let track = Track::new(id, format!("{base} {number}"), color);
        let bus = v2::Patch {
            role: match role {
                Role::Track => unreachable!("track role rejected above"),
                Role::Group => v2::Role::Group,
                Role::Echo => v2::Role::Echo,
                Role::Room => v2::Role::Room,
            },
            ..Default::default()
        }
        .apply(&track)
        .map_err(Error::msg)?;
        let next = self.project().as_ref().clone().with_track(bus.into());
        self.commit_routing(&format!("Add {base}"), next)?;
        Ok(id)
    }

    /// Add a modern return. Reverb and delay returns are dry Role::Return
    /// buses whose first insert is explicitly 100% wet; classic Echo/Room
    /// roles remain available only through the legacy Mix Map buttons.
    pub fn add_return(&mut self, kind: ReturnKind) -> Result<TrackId> {
        let (base, role, color, effect) = match kind {
            ReturnKind::Reverb => (
                "Reverb",
                v2::Role::Return,
                Rgb::new(104, 177, 238),
                Some(BuiltinKind::Reverb),
            ),
            ReturnKind::Delay => (
                "Delay",
                v2::Role::Return,
                Rgb::new(183, 151, 246),
                Some(BuiltinKind::Delay),
            ),
            ReturnKind::Empty => ("Return", v2::Role::Return, Rgb::new(150, 164, 178), None),
            ReturnKind::Group => ("Group", v2::Role::Group, Rgb::new(84, 196, 180), None),
        };
        let names: std::collections::HashSet<_> =
            self.project().tracks().iter().map(|t| t.name()).collect();
        let mut number = 1;
        while names.contains(format!("{base} {number}").as_str()) {
            number += 1;
        }
        let id = TrackId::new();
        let mut track = Track::new(id, format!("{base} {number}"), color);
        if let Some(effect) = effect {
            let device = DeviceSlot::new(rizz_core::DeviceId::new(), DeviceKind::Builtin(effect))
                .with_params(ParamValues::new().with("mix", 100.0));
            track = track.with_devices(vec![Arc::new(device)]);
        }
        let patch = v2::Patch {
            role,
            ..Default::default()
        };
        let track = patch.apply(&track).map_err(Error::msg)?;
        let next = self.project().as_ref().clone().with_track(track.into());
        self.commit_routing(&format!("Add {base}"), next)?;
        Ok(id)
    }

    pub fn edit_mix_automation(
        &mut self,
        id: TrackId,
        lane: MixAutomationLane,
        old: Option<MixPoint>,
        new: Option<MixPoint>,
    ) -> Result<()> {
        self.change_mix_points(id, lane, |points| {
            if let Some(point) = old {
                let i = points
                    .iter()
                    .position(|p| *p == point)
                    .context("Point changed · select again")?;
                points.remove(i);
            }
            if let Some(point) = new {
                put_mix_point(points, point)?;
            }
            Ok(())
        })
    }

    /// Replace a whole lane from an immutable editor snapshot. An undo can
    /// restore the same document pointer after an intervening edit; require
    /// the original revision too. The routing codec validates the final lane.
    pub fn replace_mix_points(
        &mut self,
        snapshot: &Arc<Document>,
        revision: u64,
        id: TrackId,
        lane: MixAutomationLane,
        points: Vec<MixPoint>,
    ) -> Result<()> {
        ensure!(
            Arc::ptr_eq(snapshot, self.project()) && revision == self.document_revision(),
            "Project changed · select the range again"
        );
        ensure!(points.len() <= 1024, "Mixer lane point limit reached");
        self.change_mix_points(id, lane, |dest| {
            *dest = points;
            Ok(())
        })
    }

    fn change_mix_points(
        &mut self,
        id: TrackId,
        lane: MixAutomationLane,
        edit: impl FnOnce(&mut Vec<MixPoint>) -> Result<()>,
    ) -> Result<()> {
        ensure!(
            self.extensions.newer_schema.is_none(),
            "Newer project is read-only"
        );
        ensure!(
            !self.history.in_gesture() && !self.plugin_changes_pending(),
            "Finish the current gesture first"
        );
        ensure!(!self.track_locked(id)?, "Unlock the track first");
        let doc = self.project().clone();
        let index = self.editable_route_track(id)?;
        let track = &doc.tracks()[index];
        let mut patch = v2::Patch::read(track).map_err(Error::msg)?;
        let points = mix_points_mut(&mut patch, lane);
        let before = points.clone();
        edit(points)?;
        if *points == before {
            return self.audio.ensure_ready();
        }
        let mut tracks = doc.tracks().to_vec();
        tracks[index] = patch.apply(track).map_err(Error::msg)?.into();
        let next = doc.as_ref().clone().with_tracks(tracks);
        self.commit_routing("Edit mixer automation", next)
    }

    fn change_route(
        &mut self,
        id: TrackId,
        target: Option<TrackId>,
        change: impl FnOnce(&mut v2::Patch),
    ) -> Result<()> {
        let doc = self.project().clone();
        let index = self.editable_route_track(id)?;
        let track = &doc.tracks()[index];
        // The compiler tolerates dangling links in imported projects. Never
        // create one, but allow repairing them individually.
        if let Some(dest) = target {
            ensure!(doc.track(dest).is_some(), "Routing target no longer exists");
        }
        // Routing follows the frozen source. Only mutate the requested edge;
        // keep extra sends, device keys, automation, card position and
        // unrelated passthrough intact.
        let old = v2::Patch::read(track).map_err(Error::msg)?;
        let mut patch = old.clone();
        change(&mut patch);
        if patch == old {
            return self.audio.ensure_ready();
        }
        let mut tracks = doc.tracks().to_vec();
        tracks[index] = patch.apply(track).map_err(Error::msg)?.into();
        let next = doc.as_ref().clone().with_tracks(tracks);
        self.commit_routing("Edit Routing", next)
    }

    pub fn set_mix_output(&mut self, id: TrackId, output: Option<TrackId>) -> Result<()> {
        self.change_route(id, output, |p| p.output = output)
    }

    // A key can also disappear as part of a device removal or move. Require
    // the same writable snapshot in either case, including imported locks.
    pub(super) fn guard_device_key(&self, owner: TrackId, slot: &DeviceSlot) -> Result<()> {
        ensure!(
            self.extensions().newer_schema.is_none(),
            "Newer project is read-only"
        );
        ensure!(
            !self.history.in_gesture() && !self.plugin_changes_pending(),
            "Finish the current edit before changing the key"
        );
        ensure!(!self.track_locked(owner)?, "Channel is locked");
        let fields: serde_json::Map<String, Value> =
            serde_json::from_str(slot.passthrough().as_json().unwrap_or("{}"))?;
        for map in std::iter::once(&fields).chain(self.extensions().devices.get(&slot.id())) {
            for key in ["locked", "org.rizzdaw.locked"] {
                ensure!(
                    map.get(key).is_none_or(|v| v.as_bool() == Some(false)),
                    "Key routing is locked"
                );
            }
        }
        Ok(())
    }

    /// The existing v2 device edge carries the source and the tap through
    /// undo, project saves, graph validation, delay compensation and bounce.
    /// A stale picker must never replace a newer route, even after undo.
    pub fn set_effect_key(
        &mut self,
        revision: u64,
        owner: TrackId,
        device: rizz_core::DeviceId,
        instance: rizz_core::PluginInstanceId,
        source: Option<TrackId>,
        tap: v2::Tap,
    ) -> Result<()> {
        ensure!(
            revision == self.document_revision(),
            "Routing changed · select the insert again"
        );
        let chain = self.editable_chain(rizz_core::edit::DeviceTarget::Track(owner))?;
        let slot = chain
            .iter()
            .find(|slot| slot.id() == device)
            .context("Insert no longer on this track")?;
        let DeviceKind::Clap {
            instance: live,
            plugin_id,
            ..
        } = slot.kind()
        else {
            anyhow::bail!("Select an external effect on this track");
        };
        ensure!(*live == instance, "Select the same effect on this track");
        self.guard_device_key(owner, slot)?;
        if let Some(id) = source {
            ensure!(id != owner, "A track cannot key its own insert");
            // Adding or replacing a source requires the exact approved live
            // processor. Disconnect remains possible offline or during retirement.
            self.verify_key_target(slot, instance)?;
        }
        let binding = (!plugin_id.starts_with("vst3:")).then(|| v2::ClapKeyBinding {
            device,
            instance,
            plugin_id: plugin_id.clone(),
        });
        self.change_route(owner, source, |patch| {
            if let Some(source) = source {
                let route = v2::DeviceKey {
                    device,
                    source,
                    tap,
                };
                if let Some(old) = patch
                    .device_keys
                    .iter_mut()
                    .find(|key| key.device == device)
                {
                    *old = route;
                } else {
                    patch.device_keys.push(route);
                    patch.clap_keys.extend(binding);
                }
            } else {
                patch.disconnect_key(device);
            }
        })
    }

    pub fn set_mix_send(&mut self, id: TrackId, send: Option<TrackId>, db: f32) -> Result<()> {
        // This is the legacy Mix Map editor: keep its v1 range even though
        // routing v2 strip rows may raise a send to +6 dB.
        ensure!((-60.0..=0.).contains(&db), "Unsupported routing settings");
        self.change_route(id, send, |p| {
            match (p.sends.first_mut(), send) {
                (Some(existing), Some(target)) => {
                    existing.target = target;
                    existing.db = db;
                }
                (None, Some(target)) => {
                    p.sends.push(v2::Send {
                        target,
                        db,
                        tap: v2::Tap::PostFader,
                    });
                    // The unassigned v1 knob moved into slot zero. Its parked
                    // value returns to the default rather than acting as an
                    // independent hidden control.
                    p.idle_send_db = -12.;
                }
                (Some(_), None) => {
                    let removed = p.sends.remove(0);
                    if p.sends.is_empty() {
                        p.idle_send_db = removed.db.min(0.);
                    }
                }
                (None, None) => p.idle_send_db = db,
            }
        })
    }

    pub fn set_mix_duck(&mut self, id: TrackId, source: Option<TrackId>, db: f32) -> Result<()> {
        self.change_route(id, source, |p| {
            p.duck_from = source;
            p.duck.amount_db = db;
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mixer::{Action, Duck, SendSlot};
    use rizz_core::Passthrough;
    use rizz_engine::mix::{Patch, Point};
    use std::{fs, path::PathBuf};

    struct Folder(PathBuf);
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn song() -> Result<(Folder, DocumentController, TrackId)> {
        let dir = Folder(std::env::temp_dir().join(format!("routing-{}", TrackId::new())));
        fs::create_dir(&dir.0)?;
        let file = DocumentController::create(&dir.0.join("song.rizz"))?;
        let ctl = DocumentController::open(file, true)?;
        let id = ctl.project().tracks()[0].id();
        Ok((dir, ctl, id))
    }

    #[test]
    fn newer_schema_blocks_route_replacement_and_bus_creation_before_publication() -> Result<()> {
        let (_dir, mut ctl, source) = song()?;
        let bus = ctl.add_return(ReturnKind::Empty)?;
        let before = ctl.project().clone();
        let revision = ctl.document_revision();
        let depth = ctl.undo_stack().undo_len();
        let send = ctl
            .mixer_strips()
            .into_iter()
            .find(|s| s.track == source)
            .unwrap()
            .intent(Action::Send {
                index: 0,
                value: Some(SendSlot {
                    target: bus,
                    db: -12.,
                    pre: false,
                }),
            })
            .unwrap();
        ctl.extensions.newer_schema = Some(u32::MAX);
        for error in [
            ctl.apply_mixer_intent(send).unwrap_err(),
            ctl.add_return(ReturnKind::Reverb).unwrap_err(),
            ctl.set_mix_send(source, Some(bus), -9.).unwrap_err(),
        ] {
            assert_eq!(error.to_string(), "Newer project is read-only");
        }
        assert!(Arc::ptr_eq(ctl.project(), &before));
        assert_eq!(ctl.document_revision(), revision);
        assert_eq!(ctl.undo_stack().undo_len(), depth);
        Ok(())
    }

    #[test]
    fn mixer_point_edits_validate_stale_originals_and_round_trip() -> Result<()> {
        let (_dir, mut c, id) = song()?;
        let point = |tick, value| Point { tick, value };
        let first = point(240, -6.);
        c.edit_mix_automation(id, MixAutomationLane::Volume, None, Some(first))?;
        let moved = point(480, -2.);
        c.edit_mix_automation(id, MixAutomationLane::Volume, Some(first), Some(moved))?;
        let lane = |ctl: &DocumentController| {
            v2::Patch::read(ctl.project().track(id).unwrap())
                .unwrap()
                .volume
        };
        assert_eq!(lane(&c), vec![moved]);
        let before = c.project().clone();
        let undo_depth = c.undo_stack().undo_len();
        assert!(
            c.edit_mix_automation(id, MixAutomationLane::Volume, Some(first), None)
                .is_err(),
            "the original point must match exactly"
        );
        assert!(
            c.edit_mix_automation(id, MixAutomationLane::Volume, None, Some(point(720, 12.1)))
                .is_err(),
            "the patch's persisted range is enforced"
        );
        assert!(
            c.edit_mix_automation(
                id,
                MixAutomationLane::Volume,
                None,
                Some(point(720, f32::NAN)),
            )
            .is_err(),
            "non-finite values are rejected"
        );
        assert!(Arc::ptr_eq(&before, c.project()));
        assert_eq!(c.undo_stack().undo_len(), undo_depth);
        c.edit_mix_automation(id, MixAutomationLane::Volume, Some(moved), None)?;
        assert!(lane(&c).is_empty());
        assert!(c.undo()?);
        assert_eq!(lane(&c), vec![moved]);
        let reopened = DocumentController::open(c.save_copy()?, true)?;
        assert_eq!(lane(&reopened), vec![moved]);
        Ok(())
    }

    #[test]
    fn mixer_range_rejects_reused_snapshots_invalid_lanes_and_swap_faults() -> Result<()> {
        let (_dir, mut ctl, id) = song()?;
        let lane = MixAutomationLane::Pan;
        let snapshot = ctl.project().clone();
        let old = ctl.document_revision();
        let a = Point {
            tick: 120,
            value: -0.75,
        };
        let b = Point {
            tick: 480,
            value: 0.25,
        };
        ctl.replace_mix_points(&snapshot, old, id, lane, vec![a, b])?;
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(ctl.project(), &snapshot));
        let revision = ctl.document_revision();
        let depth = ctl.undo_stack().undo_len();
        assert!(
            ctl.replace_mix_points(&snapshot, old, id, lane, vec![a])
                .is_err()
        );
        for points in [
            vec![a, a],
            vec![b, a],
            vec![
                a,
                Point {
                    value: f32::NAN,
                    ..b
                },
            ],
            vec![Point { tick: -1, ..a }],
            vec![a, Point { value: 1.1, ..b }],
            (0..1025).map(|tick| Point { tick, ..a }).collect(),
        ] {
            assert!(
                ctl.replace_mix_points(&snapshot, revision, id, lane, points)
                    .is_err()
            );
        }
        assert_eq!(ctl.undo_stack().undo_len(), depth);
        assert!(Arc::ptr_eq(ctl.project(), &snapshot));
        assert!(ctl.redo()?);
        assert_eq!(
            v2::Patch::read(ctl.project().track(id).unwrap())
                .map_err(Error::msg)?
                .pan,
            [a, b]
        );
        let snapshot = ctl.project().clone();
        let revision = ctl.document_revision();
        ctl.audio.inject_fault(true);
        assert!(
            ctl.replace_mix_points(&snapshot, revision, id, lane, vec![])
                .is_err()
        );
        assert!(Arc::ptr_eq(ctl.project(), &snapshot));
        assert_eq!(ctl.undo_stack().undo_len(), depth + 1);
        Ok(())
    }

    #[test]
    fn mix_points_preserve_faders_and_reject_locks_gestures_and_swap_failure() -> Result<()> {
        let (_dir, mut c, id) = song()?;
        let original = c.project().clone();
        let edit = |ctl: &mut DocumentController| {
            ctl.edit_mix_automation(
                id,
                MixAutomationLane::Pan,
                None,
                Some(Point {
                    tick: 9,
                    value: -0.5,
                }),
            )
        };
        c.set_track_locked(id, true)?;
        let locked = c.project().clone();
        assert!(edit(&mut c).is_err());
        assert!(Arc::ptr_eq(&locked, c.project()));
        assert!(c.undo()?);
        c.begin_gesture("busy");
        assert!(edit(&mut c).is_err());
        c.end_gesture();
        assert!(Arc::ptr_eq(&original, c.project()));
        edit(&mut c)?;
        let track = c.project().track(id).unwrap();
        assert_eq!(track.pan(), original.track(id).unwrap().pan());
        assert_eq!(track.volume_db(), original.track(id).unwrap().volume_db());
        assert!(c.undo()?);
        c.audio.inject_fault(true);
        assert!(edit(&mut c).is_err());
        assert!(Arc::ptr_eq(&original, c.project()));
        Ok(())
    }

    #[test]
    fn routing_rejects_feedback_invalid_edges_and_failed_swaps_atomically() -> Result<()> {
        let (_dir, mut c, id) = song()?;
        let group = c.add_mix_bus(Role::Group)?;
        let echo = c.add_mix_bus(Role::Echo)?;
        c.set_mix_output(id, Some(group))?;
        c.set_mix_send(group, Some(echo), -6.)?;
        c.set_mix_send(id, Some(echo), -60.)?;
        assert!(c.undo()?);
        let before = c.project().clone();
        assert!(c.set_mix_output(echo, Some(group)).is_err());
        assert!(c.set_mix_duck(id, Some(echo), 9.).is_err());
        assert!(c.set_mix_output(id, Some(echo)).is_err());
        assert!(c.set_mix_send(id, Some(group), -3.).is_err());
        assert!(c.set_mix_send(group, Some(group), -3.).is_err());
        assert!(c.set_mix_send(id, Some(TrackId::new()), -3.).is_err());
        for db in [f32::NAN, -60.1, 0.1] {
            assert!(c.set_mix_send(id, Some(echo), db).is_err());
        }
        c.set_mix_output(id, Some(group))?;
        assert!(Arc::ptr_eq(&before, c.project()));
        assert!(c.redo()?);
        let before = c.project().clone();
        c.audio.inject_fault(true);
        assert!(c.set_mix_output(id, None).is_err());
        assert!(Arc::ptr_eq(&before, c.project()));
        Ok(())
    }

    #[test]
    fn send_and_disconnect_round_trip_preserving_opaque_data_and_automation() -> Result<()> {
        let (_dir, mut c, id) = song()?;
        let track =
            c.project().tracks()[0]
                .as_ref()
                .clone()
                .with_passthrough(Passthrough::from_json(
                    r#"{"future":{"values":[1,"keep"]}}"#,
                ));
        let original = Patch {
            position: Some([22., 80.]),
            volume: vec![Point {
                tick: 0,
                value: -2.,
            }],
            ..Default::default()
        };
        let track = original.apply(&track).map_err(Error::msg)?;
        let original_json = track.passthrough().as_json().unwrap().to_owned();
        let doc = c.project().as_ref().clone().with_tracks(vec![track.into()]);
        c.commit_routing("Fixture", doc)?;
        let room = c.add_mix_bus(Role::Room)?;
        assert!(c.undo()?);
        assert!(c.project().track(room).is_none());
        assert!(c.redo()?);
        c.set_mix_send(id, Some(room), -12.)?;
        let mut reopened = DocumentController::open(c.save_copy()?, true)?;
        let read = |ctl: &DocumentController| {
            map_fields(&v2::Patch::read(ctl.project().track(id).unwrap()).unwrap())
        };
        assert_eq!(read(&reopened).send, Some(room));
        reopened.set_mix_send(id, None, -12.)?;
        let saved = DocumentController::open(reopened.save_copy()?, true)?;
        assert_eq!(read(&saved), original);
        assert_eq!(
            saved.project().track(id).unwrap().passthrough().as_json(),
            Some(original_json.as_str()),
            "v1 connect/disconnect must be bit-exact"
        );
        assert_eq!(
            saved.extensions().tracks[&id]["future"],
            serde_json::json!({"values":[1,"keep"]})
        );
        Ok(())
    }

    #[test]
    fn document_revision_advances_on_push_undo_and_redo() -> Result<()> {
        let (_dir, mut c, id) = song()?;
        let group = c.add_mix_bus(Role::Group)?;
        let initial = c.document_revision();
        c.set_mix_output(id, Some(group))?;
        let pushed = c.document_revision();
        assert!(pushed > initial);
        assert!(c.undo()?);
        let undone = c.document_revision();
        assert!(undone > pushed);
        assert!(c.redo()?);
        assert!(c.document_revision() > undone);
        Ok(())
    }

    #[test]
    fn strip_projection_and_intent_staleness_cover_v2_routes() -> Result<()> {
        let (_dir, mut c, id) = song()?;
        let room = c.add_return(ReturnKind::Reverb)?;
        let empty = c.add_return(ReturnKind::Empty)?;
        let strips = c.mixer_strips();
        let owner = strips.iter().find(|s| s.track == id).unwrap();
        assert_eq!(owner.revision, c.document_revision());
        assert!(owner.visible(false) <= 2);
        assert!(owner.visible(true) <= 8);
        assert!(owner.destinations.iter().any(|(target, _)| *target == room));
        let first = owner
            .intent(Action::Send {
                index: 0,
                value: Some(SendSlot {
                    target: room,
                    db: -9.,
                    pre: true,
                }),
            })
            .unwrap();
        c.apply_mixer_intent(first)?;
        assert!(c.apply_mixer_intent(first).is_err());
        let strips = c.mixer_strips();
        let owner = strips.iter().find(|s| s.track == id).unwrap();
        assert_eq!(owner.sends.len(), 1);
        assert!(owner.sends[0].pre);
        let second = owner
            .intent(Action::Send {
                index: 1,
                value: Some(SendSlot {
                    target: empty,
                    db: 2.,
                    pre: false,
                }),
            })
            .unwrap();
        c.apply_mixer_intent(second)?;
        let patch = v2::Patch::read(c.project().track(id).unwrap()).map_err(Error::msg)?;
        assert_eq!(patch.sends.len(), 2);
        assert_eq!(patch.sends[0].tap, v2::Tap::PreFader);
        assert_eq!(patch.sends[1].db, 2.);
        assert!(c.undo()?);
        assert!(c.apply_mixer_intent(second).is_err());
        Ok(())
    }

    #[test]
    fn duck_intent_commits_whole_detector_state_as_one_undo_step() -> Result<()> {
        let (_dir, mut c, id) = song()?;
        let source = c.project().tracks()[0].id();
        let room = c.add_return(ReturnKind::Empty)?;
        let strips = c.mixer_strips();
        let owner = strips.iter().find(|s| s.track == source).unwrap();
        let duck = Duck {
            source: Some(room),
            amount_db: 14.,
            attack_ms: 8.,
            release_ms: 320.,
            muted_trigger: true,
        };
        let intent = owner.intent(Action::Duck(duck)).unwrap();
        let before_undo = c.undo_stack().undo_len();
        c.apply_mixer_intent(intent)?;
        assert_eq!(c.undo_stack().undo_len(), before_undo + 1);
        let patch = v2::Patch::read(c.project().track(id).unwrap()).map_err(Error::msg)?;
        assert_eq!(patch.duck_from, Some(room));
        assert_eq!(patch.duck.amount_db, 14.);
        assert_eq!(patch.duck.attack_ms, 8.);
        assert_eq!(patch.duck.release_ms, 320.);
        assert_eq!(patch.duck.key_tap, v2::Tap::PreFader);
        assert!(c.undo()?);
        let patch = v2::Patch::read(c.project().track(id).unwrap()).map_err(Error::msg)?;
        assert_eq!(patch.duck_from, None);
        assert_eq!(patch.duck, v2::Duck::default());
        Ok(())
    }

    #[test]
    fn modern_returns_are_dry_buses_with_explicit_wet_inserts() -> Result<()> {
        let (_dir, mut c, _id) = song()?;
        for (kind, effect, devices) in [
            (ReturnKind::Reverb, Some(BuiltinKind::Reverb), 1),
            (ReturnKind::Delay, Some(BuiltinKind::Delay), 1),
            (ReturnKind::Empty, None, 0),
        ] {
            let id = c.add_return(kind)?;
            let track = c.project().track(id).unwrap();
            let patch = v2::Patch::read(track).map_err(Error::msg)?;
            assert_eq!(patch.role, v2::Role::Return);
            assert_eq!(track.devices().len(), devices);
            if let Some(effect) = effect {
                let device = track.devices()[0].as_ref();
                assert_eq!(device.kind(), &DeviceKind::Builtin(effect));
                assert_eq!(device.params().get("mix"), Some(100.));
            }
        }
        let group = c.add_return(ReturnKind::Group)?;
        let patch = v2::Patch::read(c.project().track(group).unwrap()).map_err(Error::msg)?;
        assert_eq!(patch.role, v2::Role::Group);
        assert!(c.project().track(group).unwrap().devices().is_empty());
        Ok(())
    }
}
