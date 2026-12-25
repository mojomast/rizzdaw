//! Effect lanes are part of the track snapshot, including the master carrier.
//! Resolve the slot and storage owner independently on every commit.
use super::DocumentController;
use anyhow::{Context, Error, Result, ensure};
use rizz_core::edit::DeviceTarget;
use rizz_core::params::{ParamDesc, find_param};
use rizz_core::{DeviceId, DeviceKind, Document, Passthrough, Rgb, Track, TrackId};
use rizz_engine::automation::{Lane, Lanes, MAX_LANES, PER_DEVICE, Parameter, Point, Shape};
use serde_json::{Map, Value};

fn unlocked(data: &Passthrough, legacy: Option<&Map<String, Value>>) -> Result<()> {
    let fields: Map<String, Value> = serde_json::from_str(data.as_json().unwrap_or("{}"))?;
    for map in std::iter::once(&fields).chain(legacy) {
        for key in ["locked", "org.rizzdaw.locked"] {
            ensure!(
                map.get(key).is_none_or(|v| v.as_bool() == Some(false)),
                "Automation is locked"
            );
        }
    }
    Ok(())
}

struct Resolved {
    owner: Option<TrackId>,
    desc: &'static ParamDesc,
    lane: Lane,
    full: bool,
}

impl DocumentController {
    fn resolve_automation(
        &self,
        target: DeviceTarget,
        device: DeviceId,
        key: &str,
    ) -> Result<Resolved> {
        let doc = self.project();
        let ext = self.extensions();
        ensure!(ext.newer_schema.is_none(), "Newer project is read-only");
        let (slots, mut owner) = match target {
            DeviceTarget::Track(id) => {
                let track = doc.track(id).context("Track no longer exists")?;
                (track.devices(), Some(id))
            }
            DeviceTarget::Master => {
                unlocked(doc.master().passthrough(), Some(&ext.master))?;
                (doc.master().devices(), None)
            }
        };
        let slot = slots
            .iter()
            .find(|d| d.id() == device)
            .context("Effect no longer in this chain")?;
        unlocked(slot.passthrough(), ext.devices.get(&device))?;
        let DeviceKind::Builtin(kind) = slot.kind() else {
            anyhow::bail!("External automation is read-only");
        };
        let (_, desc) =
            find_param(rizz_dsp::builtin_params(*kind), key).context("Unknown parameter")?;
        ensure!(
            !desc.is_discrete() && key != "bpm",
            "Select a continuous effect control"
        );
        ensure!(
            !ext.params.get(&device).is_some_and(|m| m.contains_key(key)),
            "Unknown parameter data is read-only"
        );
        let parameter = Parameter::Builtin {
            kind: *kind,
            key: key.into(),
        };
        let mut count = 0;
        let mut on_device = 0;
        let mut found = None;
        for track in doc.tracks() {
            let data = Lanes::read(track).map_err(Error::msg)?;
            if owner.is_none() && data.master {
                owner = Some(track.id());
            }
            count += data.lanes.len();
            for lane in data.lanes.into_iter().filter(|l| l.device == device) {
                on_device += 1;
                if lane.parameter == parameter {
                    ensure!(found.is_none(), "Duplicate lane · original preserved");
                    ensure!(
                        target == DeviceTarget::Master || owner == Some(track.id()),
                        "Unexpected lane owner · original preserved"
                    );
                    owner = Some(track.id());
                    found = Some(lane);
                }
            }
        }
        if let Some(id) = owner {
            let track = doc.track(id).context("Missing automation carrier")?;
            rizz_engine::freeze::ensure_editable(track).map_err(Error::msg)?;
            unlocked(track.passthrough(), ext.tracks.get(&id))?;
            if let Some(raw) = ext.tracks.get(&id) {
                let fields: Value =
                    serde_json::from_str(track.passthrough().as_json().unwrap_or("{}"))?;
                ensure!(
                    raw.keys().all(|k| fields.get(k).is_some()),
                    "Metadata outside undo snapshot · original preserved"
                );
            }
        }
        let lane = found.unwrap_or(Lane {
            device,
            parameter,
            points: vec![],
        });
        ensure!(
            lane.points
                .iter()
                .all(|p| (desc.min as f64..=desc.max as f64).contains(&p.value)),
            "Unsupported envelope range · original preserved"
        );
        Ok(Resolved {
            owner,
            desc,
            lane,
            full: count >= MAX_LANES || on_device >= PER_DEVICE,
        })
    }

    /// An empty point list is an eligible but as yet unautomated control.
    pub fn automation_lane(
        &self,
        target: DeviceTarget,
        device: DeviceId,
        key: &str,
    ) -> Result<Lane> {
        Ok(self.resolve_automation(target, device, key)?.lane)
    }

    /// Insert, move/reshape or delete a point. The original point must still
    /// match; a stale drag may not erase another edit. Coincident ticks replace.
    pub fn edit_automation(
        &mut self,
        target: DeviceTarget,
        device: DeviceId,
        key: &str,
        old: Option<Point>,
        new: Option<Point>,
    ) -> Result<()> {
        ensure!(
            !self.history.in_gesture(),
            "Finish the current gesture first"
        );
        let Resolved {
            owner,
            desc,
            mut lane,
            full,
        } = self.resolve_automation(target, device, key)?;
        let before = lane.points.clone();
        if let Some(p) = old {
            let i = lane
                .points
                .iter()
                .position(|x| *x == p)
                .context("Point changed · select again")?;
            lane.points.remove(i);
        }
        if let Some(p) = new {
            ensure!(
                !before.is_empty() || !full,
                "Automation limit · 64 lanes per project, 8 per device"
            );
            ensure!(
                (desc.min as f64..=desc.max as f64).contains(&p.value),
                "Invalid automation value"
            );
            lane.put(p).map_err(Error::msg)?;
        }
        if lane.points == before {
            return self.audio.ensure_ready();
        }
        self.store_lane(target, owner, lane, "Edit effect automation")
    }

    /// Commit a complete edited envelope once, including deletion. A stale
    /// selection cannot overwrite changes to this lane or its routing.
    pub fn replace_automation_points(
        &mut self,
        snapshot: &std::sync::Arc<Document>,
        target: DeviceTarget,
        device: DeviceId,
        key: &str,
        points: Vec<Point>,
    ) -> Result<()> {
        ensure!(
            std::sync::Arc::ptr_eq(snapshot, self.project()),
            "Project changed · select again"
        );
        ensure!(
            !self.history.in_gesture(),
            "Finish the current gesture first"
        );
        let Resolved {
            owner,
            desc,
            mut lane,
            full,
        } = self.resolve_automation(target, device, key)?;
        if points == lane.points {
            return self.audio.ensure_ready();
        }
        ensure!(
            !lane.points.is_empty() || !full,
            "Automation lane limit reached"
        );
        ensure!(
            points.len() <= rizz_engine::automation::MAX_POINTS
                && points.windows(2).all(|pair| pair[0].tick < pair[1].tick)
                && points.iter().all(|p| p.tick >= 0
                    && (f64::from(desc.min)..=f64::from(desc.max)).contains(&p.value)),
            "Invalid effect automation range"
        );
        lane.points = points;
        self.store_lane(target, owner, lane, "Edit effect automation range")
    }

    /// Copy only the points in `source` to an empty, disjoint half-open interval.
    /// Preserve offsets, values and shapes without synthesizing boundary points.
    /// Neighboring points still determine interpolation at the edges.
    #[allow(clippy::too_many_arguments)]
    pub fn copy_automation_segment(
        &mut self,
        snapshot: &std::sync::Arc<Document>,
        revision: u64,
        target: DeviceTarget,
        device: DeviceId,
        key: &str,
        source: std::ops::Range<i64>,
        destination: i64,
    ) -> Result<usize> {
        ensure!(
            std::sync::Arc::ptr_eq(snapshot, self.project())
                && revision == self.document_revision(),
            "Project changed · select again"
        );
        ensure!(
            !self.history.in_gesture(),
            "Finish the current gesture first"
        );
        ensure!(source.start >= 0 && destination >= 0, "Ticks start at zero");
        ensure!(source.start < source.end, "End tick must follow start");
        let len = source
            .end
            .checked_sub(source.start)
            .context("Invalid automation range")?;
        let dest_end = destination
            .checked_add(len)
            .context("Point exceeds timeline")?;
        ensure!(
            source.end <= destination || dest_end <= source.start,
            "Destination overlaps the source range"
        );
        let Resolved {
            owner,
            desc,
            mut lane,
            ..
        } = self.resolve_automation(target, device, key)?;
        let lower = |tick| lane.points.partition_point(|p| p.tick < tick);
        ensure!(
            lower(destination) == lower(dest_end),
            "Destination range occupied · choose an empty range"
        );
        let mut copied: Vec<Point> = lane
            .points
            .iter()
            .filter(|p| source.contains(&p.tick))
            .map(|p| {
                let offset = p.tick - source.start;
                let tick = destination
                    .checked_add(offset)
                    .context("Point exceeds timeline")?;
                ensure!(
                    (f64::from(desc.min)..=f64::from(desc.max)).contains(&p.value),
                    "Invalid automation value"
                );
                Ok(Point { tick, ..*p })
            })
            .collect::<Result<_>>()?;
        ensure!(!copied.is_empty(), "No points in this range");
        let count = copied.len();
        ensure!(
            lane.points.len() + count <= rizz_engine::automation::MAX_POINTS,
            "Lane point limit reached"
        );
        lane.points.append(&mut copied);
        lane.points.sort_unstable_by_key(|p| p.tick);
        ensure!(
            lane.points.windows(2).all(|w| w[0].tick < w[1].tick),
            "Destination tick occupied · choose a clear position"
        );
        self.store_lane(target, owner, lane, "Copy effect automation points")?;
        Ok(count)
    }

    /// Renew the engine's short monitoring lease without editing the base
    /// parameter or compiling a plan for each sample.
    pub fn monitor_automation(&self, lane: &Lane, value: Option<f64>) {
        if let Parameter::Builtin { kind, key } = &lane.parameter
            && let Some((id, _)) = find_param(rizz_dsp::builtin_params(*kind), key)
        {
            self.audio.plan.preview_lane(lane.device, id as u32, value);
        }
    }

    /// Punch a completed monotonic pass into an existing envelope. Resolve
    /// locks and ownership again, then submit exactly one plan/history entry.
    pub fn record_automation(
        &mut self,
        snapshot: &std::sync::Arc<Document>,
        target: DeviceTarget,
        written: &Lane,
    ) -> Result<()> {
        ensure!(
            std::sync::Arc::ptr_eq(snapshot, self.project()),
            "Project changed during automation pass"
        );
        ensure!(
            !self.history.in_gesture(),
            "Finish the current gesture first"
        );
        let Parameter::Builtin { key, .. } = &written.parameter else {
            anyhow::bail!("External automation is read-only");
        };
        let Resolved {
            owner, desc, lane, ..
        } = self.resolve_automation(target, written.device, key)?;
        ensure!(
            lane.parameter == written.parameter && !lane.points.is_empty(),
            "Create an automation lane first"
        );
        let Some(first) = written.points.first() else {
            return Ok(());
        };
        let last = written.points.last().context("Empty pass")?;
        ensure!(
            first.tick >= 0
                && written.points.windows(2).all(|w| w[0].tick < w[1].tick)
                && written
                    .points
                    .iter()
                    .all(|p| (desc.min as f64..=desc.max as f64).contains(&p.value)),
            "Invalid automation pass"
        );
        let mut merged = lane.clone();
        merged
            .points
            .retain(|p| p.tick < first.tick || p.tick > last.tick);
        // Return to the original curve immediately outside the punch, even
        // when the interval replaces the first or last point in the lane.
        for tick in [Some(first.tick - 1), last.tick.checked_add(1)]
            .into_iter()
            .flatten()
            .filter(|&t| t >= 0)
        {
            // Smoothstep is parameterized by both endpoints. Inserting a
            // guard strictly inside it changes even the unpunched side.
            // Existing knots and complete replacement of a curve are safe.
            let i = lane.points.partition_point(|p| p.tick <= tick);
            let previous = i.checked_sub(1).map(|j| lane.points[j]);
            ensure!(
                i == lane.points.len()
                    || !previous.is_some_and(|p| p.tick < tick && p.shape == Shape::Curved),
                "Punch would split a curved segment · record across the complete curve"
            );
            let shape = previous.map_or(Shape::Step, |p| p.shape);
            let value = lane
                .at(tick)
                .context("Missing lane")?
                .clamp(desc.min.into(), desc.max.into());
            merged
                .put(Point { tick, value, shape })
                .map_err(Error::msg)?;
        }
        for &point in &written.points {
            merged.put(point).map_err(Error::msg)?;
        }
        if merged == lane {
            return self.audio.ensure_ready();
        }
        self.store_lane(target, owner, merged, "Record effect automation")
    }

    fn store_lane(
        &mut self,
        target: DeviceTarget,
        owner: Option<TrackId>,
        lane: Lane,
        label: &'static str,
    ) -> Result<()> {
        let mut tracks = self.project().tracks().to_vec();
        let track = if let Some(id) = owner {
            tracks
                .iter_mut()
                .find(|t| t.id() == id)
                .context("Missing automation carrier")?
        } else {
            tracks.push(
                Track::new(TrackId::new(), "Master automation", Rgb::new(54, 178, 183)).into(),
            );
            tracks.last_mut().context("Missing master track")?
        };
        let mut data = Lanes::read(track).map_err(Error::msg)?;
        data.master |= target == DeviceTarget::Master;
        if let Some(i) = data
            .lanes
            .iter()
            .position(|l| l.device == lane.device && l.parameter == lane.parameter)
        {
            if lane.points.is_empty() {
                data.lanes.remove(i);
            } else {
                data.lanes[i] = lane;
            }
        } else {
            data.lanes.push(lane);
        }
        let payload = data.apply(track).map_err(Error::msg)?;
        *track = track.as_ref().clone().with_passthrough(payload).into();
        let next = self.project().as_ref().clone().with_tracks(tracks);
        self.audio.rebuild(&next)?;
        self.history.push(label, next.into());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rizz_core::BuiltinKind;
    use std::{fs, path::PathBuf, sync::Arc};

    struct Folder(PathBuf);
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn session() -> Result<(Folder, DocumentController)> {
        let dir = Folder(std::env::temp_dir().join(format!("automation-{}", TrackId::new())));
        fs::create_dir(&dir.0)?;
        let path = DocumentController::create(&dir.0.join("lane.rizz"))?;
        Ok((dir, DocumentController::open(path, true)?))
    }

    const A: Point = Point {
        tick: 0,
        value: 500.,
        shape: Shape::Linear,
    };
    const B: Point = Point {
        tick: 960,
        value: 1500.,
        shape: Shape::Step,
    };

    #[test]
    fn either_guard_inside_a_curve_rejects_the_whole_punch() -> Result<()> {
        let (_dir, mut c) = session()?;
        let target = DeviceTarget::Track(c.project().tracks()[0].id());
        let id = c.insert_builtin(target, 0, BuiltinKind::Filter)?;
        let key = "freq_hz";
        c.edit_automation(
            target,
            id,
            key,
            None,
            Some(Point {
                shape: Shape::Curved,
                ..A
            }),
        )?;
        c.edit_automation(target, id, key, None, Some(B))?;
        let doc = c.project().clone();
        let mut pass = c.automation_lane(target, id, key)?;
        assert_eq!(pass.at(240), Some(656.25));
        for (start, end) in [(0, 480), (480, 960), (240, 720)] {
            pass.points = vec![Point { tick: start, ..A }, Point { tick: end, ..B }];
            let error = c.record_automation(&doc, target, &pass).unwrap_err();
            assert!(error.to_string().contains("curved segment"));
            assert!(Arc::ptr_eq(&doc, c.project()));
            assert_eq!(c.automation_lane(target, id, key)?.at(240), Some(656.25));
        }
        // Guard exactly on the last knot must leave the curve untouched.
        pass.points = vec![Point { tick: 961, ..A }];
        c.record_automation(&doc, target, &pass)?;
        assert_eq!(c.automation_lane(target, id, key)?.at(240), Some(656.25));
        Ok(())
    }

    #[test]
    fn pass_punches_only_covered_ticks_and_undo_restores_snapshot() -> Result<()> {
        let (_dir, mut c) = session()?;
        let t = DeviceTarget::Master;
        let id = c.insert_builtin(t, 0, BuiltinKind::Filter)?;
        let key = "freq_hz";
        c.edit_automation(t, id, key, None, Some(A))?;
        c.edit_automation(t, id, key, None, Some(B))?;
        let doc = c.project().clone();
        let mut pass = c.automation_lane(t, id, key)?;
        pass.points = vec![
            Point {
                tick: 241,
                value: 2000.,
                ..A
            },
            Point {
                tick: 719,
                value: 3000.,
                ..A
            },
        ];
        c.record_automation(&doc, t, &pass)?;
        let lane = c.automation_lane(t, id, key)?;
        assert_eq!(lane.at(240), Some(750.));
        assert_eq!(lane.at(480), Some(2500.));
        assert_eq!(lane.at(720), Some(1250.));
        assert_eq!(lane.points.last(), Some(&B));
        assert!(c.record_automation(&doc, t, &pass).is_err());
        assert!(c.undo()?);
        assert!(Arc::ptr_eq(&doc, c.project()));
        pass.points.reverse();
        assert!(c.record_automation(&doc, t, &pass).is_err());
        pass.points = vec![Point {
            value: f64::NAN,
            ..A
        }];
        assert!(c.record_automation(&doc, t, &pass).is_err());
        assert!(Arc::ptr_eq(&doc, c.project()));
        assert!(c.redo()?);
        assert_eq!(c.automation_lane(t, id, key)?, lane);
        Ok(())
    }

    #[test]
    fn track_and_master_edits_are_atomic_and_survive_save() -> Result<()> {
        let (_dir, mut c) = session()?;
        let t = DeviceTarget::Track(c.project().tracks()[0].id());
        let m = DeviceTarget::Master;
        let id = c.insert_builtin(t, 0, BuiltinKind::Filter)?;
        let master = c.insert_builtin(m, 0, BuiltinKind::Filter)?;
        let key = "freq_hz";
        c.edit_automation(t, id, key, None, Some(B))?;
        c.edit_automation(t, id, key, None, Some(A))?;
        assert_eq!(c.automation_lane(t, id, key)?.at(480), Some(1000.));
        let before = c.project().clone();
        c.edit_automation(m, master, key, None, Some(A))?;
        assert_eq!(c.project().tracks().len(), 2);
        assert!(
            Lanes::read(&c.project().tracks()[1])
                .map_err(Error::msg)?
                .master
        );
        assert!(c.undo()?);
        assert!(Arc::ptr_eq(&before, c.project()));
        c.edit_automation(t, id, key, None, Some(A))?;
        assert!(c.redo()?);
        let moved = Point {
            tick: B.tick,
            shape: Shape::Curved,
            ..A
        };
        c.edit_automation(t, id, key, Some(A), Some(moved))?;
        assert_eq!(c.automation_lane(t, id, key)?.points, [moved]);
        assert!(c.edit_automation(t, id, key, Some(A), None).is_err());
        c.edit_automation(t, id, key, Some(moved), None)?;
        assert!(c.automation_lane(t, id, key)?.points.is_empty());
        assert!(c.undo()?);
        let reopened = DocumentController::open(c.save_copy()?, true)?;
        assert_eq!(reopened.automation_lane(t, id, key)?.points, [moved]);
        assert_eq!(reopened.automation_lane(m, master, key)?.points, [A]);
        Ok(())
    }

    #[test]
    fn invalid_controls_locks_and_unknown_versions_do_not_change_history() -> Result<()> {
        let (_dir, mut c) = session()?;
        let t = DeviceTarget::Track(c.project().tracks()[0].id());
        let id = c.insert_builtin(t, 0, BuiltinKind::Filter)?;
        let before = c.project().clone();
        for (key, point) in [
            ("mode", A),
            (
                "freq_hz",
                Point {
                    value: f64::NAN,
                    ..A
                },
            ),
            ("freq_hz", Point { value: 19., ..A }),
            ("freq_hz", Point { tick: -1, ..A }),
        ] {
            assert!(c.edit_automation(t, id, key, None, Some(point)).is_err());
        }
        assert!(
            c.edit_automation(DeviceTarget::Master, id, "freq_hz", None, Some(A))
                .is_err()
        );
        assert!(Arc::ptr_eq(&before, c.project()));
        for raw in [
            r#"{"locked":true}"#,
            r#"{"org.rizzdaw.locked":true}"#,
            r#"{"org.rizzdaw.effect-lanes":{"version":99,"lanes":[],"master":false}}"#,
        ] {
            let track = before.tracks()[0]
                .as_ref()
                .clone()
                .with_passthrough(Passthrough::from_json(raw));
            let doc = Arc::new(before.as_ref().clone().with_tracks(vec![track.into()]));
            c.history.push("fixture", doc.clone());
            assert!(c.edit_automation(t, id, "freq_hz", None, Some(A)).is_err());
            assert!(Arc::ptr_eq(&doc, c.project()));
        }
        Ok(())
    }

    #[test]
    fn copy_segment_preserves_curve_shape_timing_manual_base_unrelated_lanes_and_reopen()
    -> Result<()> {
        let (_dir, mut c) = session()?;
        let t0_id = c.project().tracks()[0].id();
        let t0 = DeviceTarget::Track(t0_id);
        let t1_id = c.add_track("Unrelated track")?;
        let t1 = DeviceTarget::Track(t1_id);
        let master = DeviceTarget::Master;

        let gain = c.insert_builtin(t0, 0, BuiltinKind::GainPan)?;
        let filter = c.insert_builtin(t0, 1, BuiltinKind::Filter)?;
        let t1_filter = c.insert_builtin(t1, 0, BuiltinKind::Filter)?;
        let master_filter = c.insert_builtin(master, 0, BuiltinKind::Filter)?;

        c.set_builtin_param(t0, gain, "gain_db", -9.0)?;
        c.set_builtin_param(t0, gain, "pan", -0.25)?;
        c.set_builtin_param(t0, filter, "freq_hz", 1200.0)?;

        let source_points = [
            Point {
                tick: 120,
                value: 400.0,
                shape: Shape::Curved,
            },
            Point {
                tick: 480,
                value: 1600.0,
                shape: Shape::Linear,
            },
            Point {
                tick: 960,
                value: 800.0,
                shape: Shape::Step,
            },
        ];
        for pt in source_points {
            c.edit_automation(t0, filter, "freq_hz", None, Some(pt))?;
        }

        // Unrelated lanes on same track, another track, and master.
        let pan_points = [
            Point {
                tick: 0,
                value: -0.5,
                shape: Shape::Linear,
            },
            Point {
                tick: 960,
                value: 0.5,
                shape: Shape::Step,
            },
        ];
        for pt in pan_points {
            c.edit_automation(t0, gain, "pan", None, Some(pt))?;
        }
        c.edit_automation(t1, t1_filter, "freq_hz", None, Some(A))?;
        c.edit_automation(master, master_filter, "freq_hz", None, Some(B))?;

        let before = c.project().clone();
        let before_rev = c.document_revision();
        let depth = c.undo_stack().undo_len();

        // Copy half-open [0, 960) to disjoint [1920, 2880); tick 960 is excluded.
        let copied =
            c.copy_automation_segment(&before, before_rev, t0, filter, "freq_hz", 0..960, 1920)?;
        assert_eq!(copied, 2);
        assert_eq!(c.undo_stack().undo_len(), depth + 1);
        assert_ne!(c.document_revision(), before_rev);

        let expected = vec![
            source_points[0],
            source_points[1],
            source_points[2],
            Point {
                tick: 2040,
                value: 400.0,
                shape: Shape::Curved,
            },
            Point {
                tick: 2400,
                value: 1600.0,
                shape: Shape::Linear,
            },
        ];
        assert_eq!(c.automation_lane(t0, filter, "freq_hz")?.points, expected);

        // Manual base values and unrelated lanes remain untouched.
        let track0 = c.project().track(t0_id).context("missing track 0")?;
        let gain_slot = track0.devices().iter().find(|d| d.id() == gain).unwrap();
        let filter_slot = track0.devices().iter().find(|d| d.id() == filter).unwrap();
        assert_eq!(gain_slot.params().get("gain_db"), Some(-9.0));
        assert_eq!(gain_slot.params().get("pan"), Some(-0.25));
        assert_eq!(filter_slot.params().get("freq_hz"), Some(1200.0));
        assert_eq!(c.automation_lane(t0, gain, "pan")?.points, pan_points);
        assert_eq!(c.automation_lane(t1, t1_filter, "freq_hz")?.points, [A]);
        assert_eq!(
            c.automation_lane(master, master_filter, "freq_hz")?.points,
            [B]
        );

        // Single undo restores the exact prior document Arc; redo restores the copied segment.
        assert!(c.undo()?);
        assert!(Arc::ptr_eq(&before, c.project()));
        assert_eq!(
            c.automation_lane(t0, filter, "freq_hz")?.points,
            source_points
        );
        assert!(c.redo()?);
        assert_eq!(c.automation_lane(t0, filter, "freq_hz")?.points, expected);

        // Cold reopen via save_copy preserves copied curve, manual base, and unrelated lanes.
        let saved = c.save_copy()?;
        let reopened = DocumentController::open(saved, true)?;
        assert_eq!(
            reopened.automation_lane(t0, filter, "freq_hz")?.points,
            expected
        );
        let reopened_t0 = reopened.project().track(t0_id).context("missing track 0")?;
        assert_eq!(
            reopened_t0
                .devices()
                .iter()
                .find(|d| d.id() == filter)
                .unwrap()
                .params()
                .get("freq_hz"),
            Some(1200.0)
        );
        assert_eq!(
            reopened_t0
                .devices()
                .iter()
                .find(|d| d.id() == gain)
                .unwrap()
                .params()
                .get("gain_db"),
            Some(-9.0)
        );
        assert_eq!(
            reopened.automation_lane(t0, gain, "pan")?.points,
            pan_points
        );
        assert_eq!(
            reopened.automation_lane(t1, t1_filter, "freq_hz")?.points,
            [A]
        );
        assert_eq!(
            reopened
                .automation_lane(master, master_filter, "freq_hz")?
                .points,
            [B]
        );
        Ok(())
    }

    #[test]
    fn copy_segment_rejects_stale_owners_revisions_overlaps_and_duplicate_ticks_preserving_redo()
    -> Result<()> {
        let (_dir, mut c) = session()?;
        let t0_id = c.project().tracks()[0].id();
        let t0 = DeviceTarget::Track(t0_id);
        let filter = c.insert_builtin(t0, 0, BuiltinKind::Filter)?;
        for pt in [
            Point {
                tick: 120,
                value: 400.0,
                shape: Shape::Curved,
            },
            Point {
                tick: 480,
                value: 1600.0,
                shape: Shape::Linear,
            },
            Point {
                tick: 960,
                value: 800.0,
                shape: Shape::Step,
            },
            Point {
                tick: 2040,
                value: 1000.0,
                shape: Shape::Linear,
            },
        ] {
            c.edit_automation(t0, filter, "freq_hz", None, Some(pt))?;
        }
        // Populate redo stack so refusals must preserve both undo and redo history.
        let older_snapshot = c.project().clone();
        c.set_pan(t0_id, 0.25)?;
        assert!(c.undo()?);
        let before = c.project().clone();
        assert!(Arc::ptr_eq(&older_snapshot, &before));
        let rev = c.document_revision();
        let undo_len = c.undo_stack().undo_len();
        let redo_len = c.undo_stack().redo_len();
        assert!(undo_len > 0 && redo_len > 0);

        let assert_unchanged = |c: &DocumentController| {
            assert!(Arc::ptr_eq(&before, c.project()));
            assert_eq!(c.document_revision(), rev);
            assert_eq!(c.undo_stack().undo_len(), undo_len);
            assert_eq!(c.undo_stack().redo_len(), redo_len);
        };

        // Overlapping destination intervals.
        for (range, dest) in [(0..960, 0), (0..960, 480), (960..1920, 480)] {
            let err = c
                .copy_automation_segment(&before, rev, t0, filter, "freq_hz", range, dest)
                .unwrap_err();
            assert!(err.to_string().contains("overlaps"), "{err}");
            assert_unchanged(&c);
        }

        // Occupied start, leading gap, interleaved point, and last included tick.
        for dest in [2040, 2000, 1800, 1081] {
            let err = c
                .copy_automation_segment(&before, rev, t0, filter, "freq_hz", 0..960, dest)
                .unwrap_err();
            assert!(err.to_string().contains("occupied"), "{err}");
            assert_unchanged(&c);
        }

        // Duplicate destination tick (120 + 1920 == 2040, already occupied).
        let err = c
            .copy_automation_segment(&before, rev, t0, filter, "freq_hz", 0..960, 1920)
            .unwrap_err();
        assert!(err.to_string().contains("occupied"), "{err}");
        assert_unchanged(&c);

        // Empty selection and invalid bounds.
        for (range, dest) in [
            (500..900, 3000),
            (960..960, 3000),
            (-1..960, 3000),
            (0..960, -1),
        ] {
            assert!(
                c.copy_automation_segment(&before, rev, t0, filter, "freq_hz", range, dest)
                    .is_err()
            );
            assert_unchanged(&c);
        }

        // Stale revision even when Arc pointer matches.
        assert!(
            c.copy_automation_segment(
                &before,
                rev.saturating_sub(1),
                t0,
                filter,
                "freq_hz",
                0..960,
                3000
            )
            .is_err()
        );
        assert_unchanged(&c);

        // Stale owner: wrong target and nonexistent device.
        assert!(
            c.copy_automation_segment(
                &before,
                rev,
                DeviceTarget::Master,
                filter,
                "freq_hz",
                0..960,
                3000,
            )
            .is_err()
        );
        assert_unchanged(&c);
        assert!(
            c.copy_automation_segment(&before, rev, t0, DeviceId::new(), "freq_hz", 0..960, 3000,)
                .is_err()
        );
        assert_unchanged(&c);

        // Redo entry survived all atomic refusals intact.
        assert!(c.redo()?);
        assert_eq!(c.project().track(t0_id).unwrap().pan(), 0.25);
        Ok(())
    }

    #[test]
    fn copy_points_preserves_excluded_end_and_uses_destination_interpolation() -> Result<()> {
        let (_dir, mut c) = session()?;
        let target = DeviceTarget::Track(c.project().tracks()[0].id());
        let filter = c.insert_builtin(target, 0, BuiltinKind::Filter)?;
        let points =
            [(120, 400.), (480, 1600.), (960, 800.), (2040, 2000.)].map(|(tick, value)| Point {
                tick,
                value,
                shape: Shape::Linear,
            });
        for point in points {
            c.edit_automation(target, filter, "freq_hz", None, Some(point))?;
        }
        let before = c.project().clone();
        let revision = c.document_revision();
        let count =
            c.copy_automation_segment(&before, revision, target, filter, "freq_hz", 0..960, 1080)?;
        assert_eq!(count, 2);
        let lane = c.automation_lane(target, filter, "freq_hz")?;
        assert_eq!(
            lane.points,
            vec![
                points[0],
                points[1],
                points[2],
                Point {
                    tick: 1200,
                    ..points[0]
                },
                Point {
                    tick: 1560,
                    ..points[1]
                },
                points[3]
            ]
        );
        // The two linear tails meet different endpoints. No boundary guards are added.
        assert_eq!(lane.at(720), Some(1200.));
        assert_eq!(lane.at(1800), Some(1800.));
        assert_eq!(lane.at(2040), Some(2000.));
        Ok(())
    }

    #[test]
    fn copy_segment_rendered_curve_matches_source_and_cold_reopen_numerically() -> Result<()> {
        use rizz_core::{ConstantTempoMap, Ticks, TimeMap};
        use rizz_engine::{
            DspProcessorFactory, EngineConfig, MediaCacheProvider, NoPlugins, OfflineRenderer,
            compile,
        };

        let (dir, mut c) = session()?;
        let rate = 48_000_u32;
        let wav_path = dir.0.join("dc_half.wav");
        {
            let spec = hound::WavSpec {
                channels: 2,
                sample_rate: rate,
                bits_per_sample: 32,
                sample_format: hound::SampleFormat::Float,
            };
            let mut writer = hound::WavWriter::create(&wav_path, spec)?;
            for _ in 0..(rate * 3) {
                writer.write_sample(0.5_f32)?;
                writer.write_sample(0.5_f32)?;
            }
            writer.finalize()?;
        }

        let t0_id = c.project().tracks()[0].id();
        let t0 = DeviceTarget::Track(t0_id);
        c.import_audio(&wav_path, t0_id, 0)?;

        // Automated GainPan (gain_db) with non-default manual base (-12 dB),
        // plus an unrelated Filter lane to verify isolation during render.
        let gain = c.insert_builtin(t0, 0, BuiltinKind::GainPan)?;
        let filter = c.insert_builtin(t0, 1, BuiltinKind::Filter)?;
        c.set_builtin_param(t0, gain, "gain_db", -12.0)?;
        c.set_builtin_param(t0, filter, "freq_hz", 18_000.0)?;
        c.edit_automation(
            t0,
            filter,
            "freq_hz",
            None,
            Some(Point {
                tick: 0,
                value: 18_000.0,
                shape: Shape::Step,
            }),
        )?;

        let source_curve = [
            Point {
                tick: 0,
                value: -18.0,
                shape: Shape::Curved,
            },
            Point {
                tick: 480,
                value: -6.0,
                shape: Shape::Linear,
            },
            Point {
                tick: 960,
                value: 0.0,
                shape: Shape::Step,
            },
            Point {
                tick: 1440,
                value: -18.0,
                shape: Shape::Step,
            },
        ];
        for pt in source_curve {
            c.edit_automation(t0, gain, "gain_db", None, Some(pt))?;
        }

        let total_frames = 96_000_usize; // 2.0 s = 3840 ticks at 120 BPM
        let render = |ctl: &DocumentController| -> Result<(Vec<f32>, blake3::Hash)> {
            let plan = compile(
                ctl.project(),
                &MediaCacheProvider::new(ctl.audio.cache.clone()),
                &DspProcessorFactory::new(),
                &NoPlugins,
                EngineConfig::new(rate, 256),
            )
            .map_err(|r| anyhow::anyhow!("compile failed: {:?}", r.errors))?;
            let mut offline = OfflineRenderer::new(Arc::new(plan), 256)?;
            let (left, right) = offline.render(total_frames);
            assert_eq!(left.len(), total_frames);
            assert_eq!(right.len(), total_frames);
            let mut hasher = blake3::Hasher::new();
            for (&l, &r) in left.iter().zip(&right) {
                hasher.update(&l.to_le_bytes());
                hasher.update(&r.to_le_bytes());
            }
            Ok((left, hasher.finalize()))
        };

        let (before_pcm, before_hash) = render(&c)?;
        let snapshot = c.project().clone();
        let rev = c.document_revision();
        // Copy [0, 1440) (Curved, Linear, Step) to disjoint [1920, 3360).
        let copied =
            c.copy_automation_segment(&snapshot, rev, t0, gain, "gain_db", 0..1440, 1920)?;
        assert_eq!(copied, 3);

        let (after_pcm, after_hash) = render(&c)?;
        assert_ne!(before_hash, after_hash);

        let saved = c.save_copy()?;
        let reopened = DocumentController::open(saved, true)?;
        let (reopened_pcm, reopened_hash) = render(&reopened)?;

        // Bit-for-bit parity between pre-save post-copy and cold-reopened render.
        assert_eq!(after_hash, reopened_hash);
        let max_reopen_diff = after_pcm
            .iter()
            .zip(&reopened_pcm)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f32, f32::max);
        assert_eq!(max_reopen_diff, 0.0);

        let map = ConstantTempoMap::new(c.project().tempo(), rate)?;
        let sample_at = |tick: i64| map.ticks_to_samples(Ticks(tick)).get() as usize;

        // Source region [0, 1440) is unchanged by the disjoint copy.
        let src_end = sample_at(1440);
        let max_src_diff = before_pcm[..src_end]
            .iter()
            .zip(&after_pcm[..src_end])
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f32, f32::max);
        assert_eq!(max_src_diff, 0.0);

        // Disjoint destination [1920, 3360) reproduces the exact source curve
        // (sample-accurate after initial filter/DC settle at tick >= 120).
        let settle = sample_at(120);
        let dst_start = sample_at(1920);
        let segment_len = sample_at(1440) - settle;
        let max_curve_diff = after_pcm[settle..settle + segment_len]
            .iter()
            .zip(&after_pcm[dst_start + settle..dst_start + settle + segment_len])
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f32, f32::max);
        assert!(
            max_curve_diff < 1e-4,
            "copied curve PCM diverged from source by {max_curve_diff}"
        );
        println!(
            "render_evidence before_blake3={} after_blake3={} reopened_blake3={} max_reopen_diff={} max_src_diff={} max_curve_diff={:.6e}",
            before_hash.to_hex(),
            after_hash.to_hex(),
            reopened_hash.to_hex(),
            max_reopen_diff,
            max_src_diff,
            max_curve_diff,
        );

        // Check concrete probe points on Curved (240 / 2160), Linear (720 / 2640),
        // and Step (1200 / 3120) against expected dB-to-linear ratios.
        let lane = reopened.automation_lane(t0, gain, "gain_db")?;
        for (src_tick, dst_tick, expected_db) in [
            (240, 2160, -12.0), // Curved smoothstep midpoint of -18..-6 is -12 dB
            (720, 2640, -3.0),  // Linear midpoint of -6..0 is -3 dB
            (1200, 3120, 0.0),  // Step hold at 0 dB
        ] {
            assert!((lane.at(src_tick).unwrap() - expected_db).abs() < 1e-9);
            assert!((lane.at(dst_tick).unwrap() - expected_db).abs() < 1e-9);
            let s_src = after_pcm[sample_at(src_tick)];
            let s_dst = reopened_pcm[sample_at(dst_tick)];
            let s_before_dst = before_pcm[sample_at(dst_tick)];
            assert!((s_src - s_dst).abs() < 1e-4);
            assert!(
                s_dst > s_before_dst * 1.5,
                "tick {dst_tick}: expected copied curve ({s_dst}) well above pre-copy hold ({s_before_dst})"
            );
        }

        // Manual base value on GainPan and unrelated Filter lane survived cold reopen.
        let t0_reopened = reopened.project().track(t0_id).context("missing track 0")?;
        assert_eq!(
            t0_reopened
                .devices()
                .iter()
                .find(|d| d.id() == gain)
                .unwrap()
                .params()
                .get("gain_db"),
            Some(-12.0)
        );
        assert_eq!(
            reopened.automation_lane(t0, filter, "freq_hz")?.points,
            [Point {
                tick: 0,
                value: 18_000.0,
                shape: Shape::Step,
            }]
        );
        eprintln!(
            "P7_RENDER_EVIDENCE before_blake3={} after_blake3={} reopened_blake3={} max_reopen_diff={} max_src_diff={} max_curve_diff={:.6e}",
            before_hash.to_hex(),
            after_hash.to_hex(),
            reopened_hash.to_hex(),
            max_reopen_diff,
            max_src_diff,
            max_curve_diff,
        );
        Ok(())
    }
}
