//! U18 #148: timeline time-edit capability probe.
//!
//! No production `TimeOp` planner/controller entry point exists yet. These
//! tests characterise the current controller boundaries and use a test-local
//! planner only to prove that one immutable candidate committed through the
//! existing rebuild/history path can carry every anchor through one undo and
//! a cold reopen. They do not expose a controller or UI contract.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use rizz_core::edit::{DeviceTarget, EditCommand};
use rizz_core::{
    BuiltinKind, ClipId, DeviceId, Document, Passthrough, ProjectId, Samples, Ticks, Track, TrackId,
};
use rizz_engine::automation::{Lanes as EffectLanes, Point as AutoPoint, Shape};
use rizz_engine::forge_node::lanes::Lanes as ForgeLanes;
use rizz_engine::mix::Point as MixPoint;
use rizz_engine::mix::v2::Patch as MixPatch;
use rizz_engine::rack::macro_lanes::Lanes as MacroLanes;
use serde_json::{Map, Value, json};

use super::DocumentController;
use crate::controller::routing::MixAutomationLane;

const INSERT_AT: i64 = 3840;
const INSERT_LEN: i64 = 3840;

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Ids {
    track: TrackId,
    crossing: ClipId,
    after: ClipId,
    device: DeviceId,
    master_device: DeviceId,
}

struct Fixture {
    _folder: Folder,
    ctl: DocumentController,
    ids: Ids,
}

fn fixture() -> Result<Fixture> {
    let folder = Folder(std::env::temp_dir().join(format!("u18-time-edit-{}", ProjectId::new())));
    fs::create_dir(&folder.0)?;
    let mut file: Value = serde_json::from_str(include_str!(
        "../../../../examples/afterglow/Afterglow.rizz.json"
    ))?;
    let project = &mut file["project"];
    project["media"] = json!([project["media"][0]]);
    project["tracks"] = json!([project["tracks"][0]]);
    let media = project["media"][0]["id"].clone();
    let crossing = uuid::Uuid::new_v4().to_string();
    let after = uuid::Uuid::new_v4().to_string();
    project["tracks"][0]["clips"] = json!([
        {
            "id": crossing,
            "name": "Crossing",
            "color": "#49D6C9",
            "media": media.clone(),
            "source_offset_frames": 0,
            "start_ticks": 0,
            "length_ticks": 7680,
            "gain_db": -3.0,
            "fade_in_ticks": 120,
            "fade_out_ticks": 240,
            "fade_shape": "equal_power",
            "future": {"keep": true}
        },
        {
            "id": after,
            "name": "After",
            "color": "#49D6C9",
            "media": media,
            "source_offset_frames": 0,
            "start_ticks": 7680,
            "length_ticks": 3840,
            "gain_db": 0.0,
            "fade_in_ticks": 0,
            "fade_out_ticks": 0,
            "fade_shape": "linear"
        }
    ]);
    project["loop"] = json!({"start_ticks": 0, "end_ticks": 7680, "enabled": true});
    project["extensions"] = json!({
        "org.rizzdaw.sections": {
            "version": 1,
            "cues": [
                {"label": "Intro", "color": 0, "start_ticks": 0, "end_ticks": 7680},
                {"label": "Marker", "color": 1, "start_ticks": 1920},
                {"label": "Tail", "color": 2, "start_ticks": 5760},
                {"label": "After", "color": 3, "start_ticks": 7680, "end_ticks": 11520}
            ]
        },
        "org.example.future": {"x": 1}
    });
    project["future"] = json!({"keep": [7, 8]});
    file["future"] = json!({"keep": true});
    project["tracks"][0]["org.rizzdaw.music-rack"] = json!({
        "version": 1,
        "name": "Time audit",
        "bypass": true,
        "instrument": false,
        "labels": ["1", "2", "3", "4", "5", "6", "7", "8"],
        "macros": [0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5],
        "chains": [{
            "name": "Layer",
            "mute": false,
            "gain_db": 0.0,
            "pan": 0.0,
            "tone": "Silk",
            "keys": [0, 127],
            "velocities": [1, 127],
            "transpose": 0,
            "swing": 0.0,
            "beats": 1,
            "stages": []
        }]
    });
    project["tracks"][0]["org.rizzdaw.forge-lanes"] = json!({
        "version": 1,
        "lanes": [{
            "target": "forge.osc1.level",
            "points": [
                {"tick": 0, "value": 0.25, "shape": "linear"},
                {"tick": 3840, "value": 0.5, "shape": "linear"},
                {"tick": 5760, "value": 0.75, "shape": "step"}
            ]
        }]
    });
    project["tracks"][0]["future"] = json!({"track": true});
    fs::write(
        folder.0.join("break.wav"),
        include_bytes!("../../../../examples/afterglow/break.wav"),
    )?;
    let source = folder.0.join("song.rizz.json");
    fs::write(&source, serde_json::to_vec(&file)?)?;

    let mut ctl = DocumentController::open(&source, true)?;
    let track = ctl.project().tracks()[0].id();
    let clips = ctl.project().tracks()[0].clips();
    let crossing_id = clips
        .iter()
        .find(|clip| clip.name() == "Crossing")
        .context("crossing clip")?
        .id();
    let after_id = clips
        .iter()
        .find(|clip| clip.name() == "After")
        .context("after clip")?
        .id();

    let device = ctl.insert_builtin(DeviceTarget::Track(track), 0, BuiltinKind::Filter)?;
    for (tick, value, shape) in [
        (0, 500.0, Shape::Linear),
        (1920, 750.0, Shape::Linear),
        (3840, 1000.0, Shape::Step),
        (5760, 1250.0, Shape::Curved),
    ] {
        ctl.edit_automation(
            DeviceTarget::Track(track),
            device,
            "freq_hz",
            None,
            Some(AutoPoint { tick, value, shape }),
        )?;
    }
    let master_device = ctl.insert_builtin(DeviceTarget::Master, 0, BuiltinKind::Filter)?;
    for (tick, value) in [(0, 600.0), (3840, 1100.0)] {
        ctl.edit_automation(
            DeviceTarget::Master,
            master_device,
            "freq_hz",
            None,
            Some(AutoPoint {
                tick,
                value,
                shape: Shape::Linear,
            }),
        )?;
    }
    for (tick, value) in [(0, -3.0), (3840, -6.0), (5760, -9.0)] {
        ctl.edit_mix_automation(
            track,
            MixAutomationLane::Volume,
            None,
            Some(MixPoint { tick, value }),
        )?;
    }
    ctl.edit_mix_automation(
        track,
        MixAutomationLane::Pan,
        None,
        Some(MixPoint {
            tick: 3840,
            value: 0.25,
        }),
    )?;
    for (tick, value) in [(0, 0.25), (3840, 0.5), (5760, 0.75)] {
        ctl.edit_rack_macro_lane(
            track,
            1,
            None,
            Some(AutoPoint {
                tick,
                value,
                shape: Shape::Linear,
            }),
        )?;
    }
    let saved = ctl.save_copy()?;
    let ctl = DocumentController::open(saved, true)?;
    Ok(Fixture {
        _folder: folder,
        ctl,
        ids: Ids {
            track,
            crossing: crossing_id,
            after: after_id,
            device,
            master_device,
        },
    })
}

fn plus(a: i64, b: i64) -> Result<i64> {
    a.checked_add(b)
        .filter(|value| *value >= 0)
        .context("timeline position out of range")
}

fn passthrough_fields(track: &Track) -> Result<Option<Map<String, Value>>> {
    let Some(text) = track.passthrough().as_json() else {
        return Ok(None);
    };
    let fields: Map<String, Value> =
        serde_json::from_str(text).context("invalid track passthrough")?;
    Ok(Some(fields))
}

fn shift_points_after_insert<T: Clone>(
    points: &[T],
    tick: impl Fn(&T) -> i64,
    set: impl Fn(&mut T, i64),
    at: i64,
    len: i64,
) -> Result<Option<Vec<T>>> {
    let mut changed = false;
    let mut out = Vec::with_capacity(points.len());
    for point in points {
        let mut next = point.clone();
        let position = tick(point);
        if position >= at {
            set(&mut next, plus(position, len)?);
            changed = true;
        }
        out.push(next);
    }
    Ok(changed.then_some(out))
}

fn insert_effect_lanes(track: &Track, at: i64, len: i64) -> Result<Option<Passthrough>> {
    let Some(fields) = passthrough_fields(track)? else {
        return Ok(None);
    };
    if !fields.contains_key("org.rizzdaw.effect-lanes") {
        return Ok(None);
    }
    let mut lanes = EffectLanes::read(track).map_err(anyhow::Error::msg)?;
    let mut changed = false;
    let mut kept = Vec::new();
    for mut lane in lanes.lanes.drain(..) {
        match shift_points_after_insert(&lane.points, |p| p.tick, |p, t| p.tick = t, at, len)? {
            Some(points) if points.is_empty() => changed = true,
            Some(points) => {
                lane.points = points;
                kept.push(lane);
                changed = true;
            }
            None => kept.push(lane),
        }
    }
    if !changed {
        return Ok(None);
    }
    lanes.lanes = kept;
    Ok(Some(lanes.apply(track).map_err(anyhow::Error::msg)?))
}

fn insert_mix(track: &Track, at: i64, len: i64) -> Result<Option<Passthrough>> {
    let Some(fields) = passthrough_fields(track)? else {
        return Ok(None);
    };
    if !fields.contains_key("org.rizzdaw.mix") {
        return Ok(None);
    }
    let mut patch = MixPatch::read(track).map_err(anyhow::Error::msg)?;
    let mut changed = false;
    for lane in [&mut patch.volume, &mut patch.pan, &mut patch.cutoff] {
        if let Some(points) =
            shift_points_after_insert(lane.as_slice(), |p| p.tick, |p, t| p.tick = t, at, len)?
        {
            *lane = points;
            changed = true;
        }
    }
    if !changed {
        return Ok(None);
    }
    let next = patch.apply(track).map_err(anyhow::Error::msg)?;
    Ok(Some(next.passthrough().clone()))
}

fn insert_macro_lanes(track: &Track, at: i64, len: i64) -> Result<Option<Passthrough>> {
    let Some(fields) = passthrough_fields(track)? else {
        return Ok(None);
    };
    if !fields.contains_key("org.rizzdaw.rack-macro-lanes") {
        return Ok(None);
    }
    let mut lanes = MacroLanes::read(track).map_err(anyhow::Error::msg)?;
    let mut changed = false;
    let mut kept = Vec::new();
    for mut lane in lanes.lanes.drain(..) {
        match shift_points_after_insert(&lane.points, |p| p.tick, |p, t| p.tick = t, at, len)? {
            Some(points) if points.is_empty() => changed = true,
            Some(points) => {
                lane.points = points;
                kept.push(lane);
                changed = true;
            }
            None => kept.push(lane),
        }
    }
    if !changed {
        return Ok(None);
    }
    lanes.lanes = kept;
    Ok(Some(lanes.apply(track).map_err(anyhow::Error::msg)?))
}

fn insert_forge_lanes(track: &Track, at: i64, len: i64) -> Result<Option<Passthrough>> {
    let Some(fields) = passthrough_fields(track)? else {
        return Ok(None);
    };
    if !fields.contains_key("org.rizzdaw.forge-lanes") {
        return Ok(None);
    }
    let mut lanes = ForgeLanes::read(track).map_err(anyhow::Error::msg)?;
    let mut changed = false;
    let mut kept = Vec::new();
    for mut lane in lanes.lanes.drain(..) {
        match shift_points_after_insert(&lane.points, |p| p.tick, |p, t| p.tick = t, at, len)? {
            Some(points) if points.is_empty() => changed = true,
            Some(points) => {
                lane.points = points;
                kept.push(lane);
                changed = true;
            }
            None => kept.push(lane),
        }
    }
    if !changed {
        return Ok(None);
    }
    lanes.lanes = kept;
    Ok(Some(lanes.apply(track).map_err(anyhow::Error::msg)?))
}

fn insert_track(track: &Track, at: i64, len: i64) -> Result<Option<Track>> {
    let mut next = track.clone();
    let mut changed = false;
    if let Some(payload) = insert_effect_lanes(&next, at, len)? {
        next = next.with_passthrough(payload);
        changed = true;
    }
    if let Some(payload) = insert_mix(&next, at, len)? {
        next = next.with_passthrough(payload);
        changed = true;
    }
    if let Some(payload) = insert_macro_lanes(&next, at, len)? {
        next = next.with_passthrough(payload);
        changed = true;
    }
    if let Some(payload) = insert_forge_lanes(&next, at, len)? {
        next = next.with_passthrough(payload);
        changed = true;
    }
    Ok(changed.then_some(next))
}

fn insert_clips(doc: &Arc<Document>, at: i64, len: i64) -> Result<Arc<Document>> {
    let mut next = doc.clone();
    let splits: Vec<(ClipId, ClipId)> = next
        .tracks()
        .iter()
        .flat_map(|track| track.clips().iter())
        .filter(|clip| clip.start().get() < at && at < clip.end().get())
        .map(|clip| (clip.id(), ClipId::new()))
        .collect();
    for (clip, new_id) in splits {
        next = rizz_core::edit::apply(
            &next,
            &EditCommand::SplitClip {
                clip,
                at: Ticks(at),
                new_id,
            },
        )?;
    }
    let moves: Vec<ClipId> = next
        .tracks()
        .iter()
        .flat_map(|track| track.clips().iter())
        .filter(|clip| clip.start().get() >= at)
        .map(|clip| clip.id())
        .collect();
    for clip in moves {
        next = rizz_core::edit::apply(
            &next,
            &EditCommand::MoveClip {
                clip,
                dx: Ticks(len),
                to_track: None,
            },
        )?;
    }
    Ok(next)
}

fn insert_loop(doc: &Arc<Document>, at: i64, len: i64) -> Result<Arc<Document>> {
    let Some((start, end)) = doc.loop_range() else {
        return Ok(doc.clone());
    };
    let (start, end) = (start.get(), end.get());
    let next = if end <= at {
        (start, end)
    } else if start >= at {
        (plus(start, len)?, plus(end, len)?)
    } else {
        (start, plus(end, len)?)
    };
    if next == (start, end) {
        return Ok(doc.clone());
    }
    Ok(rizz_core::edit::apply(
        doc,
        &EditCommand::SetLoop {
            range: Some((Ticks(next.0), Ticks(next.1))),
            enabled: doc.loop_enabled(),
        },
    )?)
}

fn insert_project_extensions(doc: &Arc<Document>, at: i64, len: i64) -> Result<Arc<Document>> {
    let Some(text) = doc.passthrough().as_json() else {
        return Ok(doc.clone());
    };
    let mut envelope: Value = serde_json::from_str(text).context("invalid project passthrough")?;
    let Some(cues) = envelope
        .get_mut("extensions")
        .and_then(|value| value.get_mut("org.rizzdaw.sections"))
        .and_then(|value| value.get_mut("cues"))
        .and_then(Value::as_array_mut)
    else {
        return Ok(doc.clone());
    };
    let mut changed = false;
    for cue in cues.iter_mut() {
        let start = cue
            .get("start_ticks")
            .and_then(Value::as_i64)
            .context("malformed sections cue start")?;
        let end = cue.get("end_ticks").and_then(Value::as_i64);
        if let Some(end) = end {
            if end > at {
                if start >= at {
                    cue["start_ticks"] = Value::from(plus(start, len)?);
                    cue["end_ticks"] = Value::from(plus(end, len)?);
                } else {
                    cue["end_ticks"] = Value::from(plus(end, len)?);
                }
                changed = true;
            }
        } else if start >= at {
            cue["start_ticks"] = Value::from(plus(start, len)?);
            changed = true;
        }
    }
    if !changed {
        return Ok(doc.clone());
    }
    let passthrough = Passthrough::from_json(envelope.to_string());
    Ok(Arc::new(doc.as_ref().clone().with_passthrough(passthrough)))
}

fn plan_insert(doc: &Arc<Document>, at: i64, len: i64) -> Result<Arc<Document>> {
    ensure!(at >= 0 && len > 0, "invalid insert range");
    let inserted = insert_clips(doc, at, len)?;
    let mut tracks = inserted.tracks().to_vec();
    for track in &mut tracks {
        if let Some(replaced) = insert_track(&**track, at, len)? {
            *track = Arc::new(replaced);
        }
    }
    let next = Arc::new(inserted.as_ref().clone().with_tracks(tracks));
    let next = insert_loop(&next, at, len)?;
    insert_project_extensions(&next, at, len)
}

fn commit_candidate(ctl: &mut DocumentController, label: &str, next: Arc<Document>) -> Result<()> {
    ensure!(
        !ctl.history.in_gesture(),
        "Finish the current gesture first"
    );
    ctl.audio.rebuild(&next)?;
    ctl.history.push(label, next);
    Ok(())
}

fn sections(ctl: &DocumentController) -> Result<Value> {
    let Some(text) = ctl.project().passthrough().as_json() else {
        return Ok(Value::Null);
    };
    let envelope: Value = serde_json::from_str(text)?;
    Ok(envelope
        .get("extensions")
        .and_then(|value| value.get("org.rizzdaw.sections"))
        .cloned()
        .unwrap_or(Value::Null))
}

fn passthrough_envelope(ctl: &DocumentController) -> Result<Value> {
    let text = ctl.project().passthrough().as_json().unwrap_or("{}");
    Ok(serde_json::from_str(text)?)
}

fn assert_inserted_anchors(ctl: &DocumentController, ids: &Ids) -> Result<()> {
    assert_eq!(ctl.project().loop_range(), Some((Ticks(0), Ticks(11520))));
    assert!(ctl.project().loop_enabled());

    let track = ctl.project().track(ids.track).context("track")?;
    assert_eq!(track.clips().len(), 3);
    let left = track.clip(ids.crossing).context("left clip")?;
    assert_eq!(left.start(), Ticks(0));
    assert_eq!(left.length(), Ticks(3840));
    assert_eq!(left.source_offset(), Samples(0));
    assert_eq!(left.gain_db().get(), -3.0);
    assert_eq!((left.fade_in(), left.fade_out()), (Ticks(120), Ticks(0)));
    let right = track
        .clips()
        .iter()
        .find(|clip| clip.start() == Ticks(7680) && clip.id() != ids.after)
        .context("right split clip")?;
    assert_ne!(right.id(), ids.crossing);
    assert_eq!(right.length(), Ticks(3840));
    assert_eq!(right.source_offset(), Samples(96_000));
    assert_eq!(right.gain_db().get(), -3.0);
    assert_eq!((right.fade_in(), right.fade_out()), (Ticks(0), Ticks(240)));
    assert_eq!(right.name(), "Crossing");
    let after = track.clip(ids.after).context("after clip")?;
    assert_eq!(after.start(), Ticks(11520));
    assert_eq!(after.length(), Ticks(3840));
    assert_eq!(after.source_offset(), Samples(0));

    let points = ctl
        .automation_lane(DeviceTarget::Track(ids.track), ids.device, "freq_hz")?
        .points;
    assert_eq!(
        points,
        vec![
            AutoPoint {
                tick: 0,
                value: 500.0,
                shape: Shape::Linear
            },
            AutoPoint {
                tick: 1920,
                value: 750.0,
                shape: Shape::Linear
            },
            AutoPoint {
                tick: 7680,
                value: 1000.0,
                shape: Shape::Step
            },
            AutoPoint {
                tick: 9600,
                value: 1250.0,
                shape: Shape::Curved
            },
        ]
    );
    let master = ctl
        .automation_lane(DeviceTarget::Master, ids.master_device, "freq_hz")?
        .points;
    assert_eq!(
        master,
        vec![
            AutoPoint {
                tick: 0,
                value: 600.0,
                shape: Shape::Linear
            },
            AutoPoint {
                tick: 7680,
                value: 1100.0,
                shape: Shape::Linear
            },
        ]
    );
    let patch = MixPatch::read(track).map_err(anyhow::Error::msg)?;
    assert_eq!(
        patch
            .volume
            .iter()
            .map(|point| point.tick)
            .collect::<Vec<_>>(),
        vec![0_i64, 7680, 9600]
    );
    assert_eq!(
        patch
            .volume
            .iter()
            .map(|point| point.value)
            .collect::<Vec<_>>(),
        vec![-3.0_f32, -6.0, -9.0]
    );
    assert_eq!(patch.pan.len(), 1);
    assert_eq!(
        (patch.pan[0].tick, patch.pan[0].value),
        (7680_i64, 0.25_f32)
    );
    let macro_lane = ctl.rack_macro_lane(ids.track, 1)?;
    assert_eq!(
        macro_lane
            .points
            .iter()
            .map(|point| point.tick)
            .collect::<Vec<_>>(),
        vec![0_i64, 7680, 9600]
    );
    assert_eq!(
        macro_lane
            .points
            .iter()
            .map(|point| point.value)
            .collect::<Vec<_>>(),
        vec![0.25_f64, 0.5, 0.75]
    );
    let forge = ForgeLanes::read(track).map_err(anyhow::Error::msg)?;
    let forge_points = forge
        .lanes
        .iter()
        .find(|lane| lane.target == "forge.osc1.level")
        .context("forge lane")?
        .points
        .iter()
        .map(|point| (point.tick, point.value, point.shape))
        .collect::<Vec<_>>();
    assert_eq!(
        forge_points,
        vec![
            (0_i64, 0.25_f64, Shape::Linear),
            (7680, 0.5, Shape::Linear),
            (9600, 0.75, Shape::Step),
        ]
    );
    assert_eq!(
        sections(ctl)?,
        json!({
            "version": 1,
            "cues": [
                {"label": "Intro", "color": 0, "start_ticks": 0, "end_ticks": 11520},
                {"label": "Marker", "color": 1, "start_ticks": 1920},
                {"label": "Tail", "color": 2, "start_ticks": 9600},
                {"label": "After", "color": 3, "start_ticks": 11520, "end_ticks": 15360}
            ]
        })
    );
    Ok(())
}

#[test]
fn planned_insert_is_one_undo_across_clips_automation_cues_sections_loop_and_reopen() -> Result<()>
{
    let Fixture {
        _folder,
        mut ctl,
        ids,
    } = fixture()?;
    let before = ctl.project().clone();
    let before_clip = before
        .track(ids.track)
        .context("track")?
        .clip(ids.crossing)
        .context("crossing clip")?
        .passthrough()
        .clone();
    let candidate = plan_insert(&before, INSERT_AT, INSERT_LEN)?;
    assert!(!Arc::ptr_eq(&before, &candidate));

    let depth = ctl.undo_stack().undo_len();
    commit_candidate(&mut ctl, "Insert bars", candidate)?;
    assert_eq!(ctl.undo_stack().undo_len(), depth + 1);
    assert_eq!(ctl.undo_stack().undo_label(), Some("Insert bars"));
    let after = ctl.project().clone();
    assert_inserted_anchors(&ctl, &ids)?;
    let track = ctl.project().track(ids.track).context("track")?;
    let left = track.clip(ids.crossing).context("left clip")?;
    assert_eq!(left.passthrough(), &before_clip);
    let right = track
        .clips()
        .iter()
        .find(|clip| clip.start() == Ticks(7680) && clip.id() != ids.after)
        .context("right split clip")?;
    assert_eq!(right.passthrough(), &before_clip);

    assert!(ctl.undo()?);
    assert!(Arc::ptr_eq(ctl.project(), &before));
    assert!(ctl.redo()?);
    assert!(Arc::ptr_eq(ctl.project(), &after));

    let copy = ctl.save_copy()?;
    let reopened = DocumentController::open(copy, true)?;
    assert_inserted_anchors(&reopened, &ids)?;
    let reopened_track = reopened
        .project()
        .track(ids.track)
        .context("reopened track")?;
    let reopened_left = reopened_track
        .clip(ids.crossing)
        .context("reopened left clip")?;
    assert_eq!(reopened_left.passthrough(), &before_clip);
    let reopened_right = reopened_track
        .clips()
        .iter()
        .find(|clip| clip.start() == Ticks(7680) && clip.id() != ids.after)
        .context("reopened right clip")?;
    assert_eq!(reopened_right.passthrough(), &before_clip);
    let envelope = passthrough_envelope(&reopened)?;
    assert_eq!(envelope["root"]["future"], json!({"keep": true}));
    assert_eq!(envelope["project"]["future"], json!({"keep": [7, 8]}));
    assert_eq!(
        envelope["extensions"]["org.example.future"],
        json!({"x": 1})
    );
    let track_fields: Value =
        serde_json::from_str(reopened_track.passthrough().as_json().unwrap_or("{}"))?;
    assert_eq!(track_fields["future"], json!({"track": true}));
    Ok(())
}

#[test]
fn planned_insert_rebuild_failure_leaves_history_and_redo_untouched() -> Result<()> {
    let Fixture {
        _folder,
        mut ctl,
        ids,
    } = fixture()?;
    ctl.move_clip(ids.crossing, 960)?;
    assert!(ctl.undo()?);
    let before = ctl.project().clone();
    assert!(ctl.undo_stack().can_redo());
    let depth = ctl.undo_stack().undo_len();
    let candidate = plan_insert(&before, INSERT_AT, INSERT_LEN)?;
    ctl.audio.inject_fault(false);
    assert!(commit_candidate(&mut ctl, "Insert bars", candidate).is_err());
    assert!(Arc::ptr_eq(ctl.project(), &before));
    assert_eq!(ctl.undo_stack().undo_len(), depth);
    assert!(ctl.undo_stack().can_redo());
    assert_eq!(ctl.undo_stack().redo_label(), Some("Move Clip"));
    Ok(())
}

#[test]
fn existing_controller_rejects_cross_anchor_gestures_and_keeps_partial_clip_move() -> Result<()> {
    let Fixture {
        _folder,
        mut ctl,
        ids,
    } = fixture()?;
    let before = ctl.project().clone();
    let effect_before = ctl
        .automation_lane(DeviceTarget::Track(ids.track), ids.device, "freq_hz")?
        .points;
    let mix_before =
        MixPatch::read(before.track(ids.track).context("track")?).map_err(anyhow::Error::msg)?;
    let macro_before = ctl.rack_macro_lane(ids.track, 1)?.points;
    let sections_before = sections(&ctl)?;
    let depth = ctl.undo_stack().undo_len();

    ctl.begin_gesture("Insert bars");
    ctl.move_clip(ids.crossing, 3840)?;
    assert!(!Arc::ptr_eq(ctl.project(), &before));
    assert_eq!(ctl.project().loop_range(), Some((Ticks(0), Ticks(7680))));

    let error = ctl
        .edit_automation(
            DeviceTarget::Track(ids.track),
            ids.device,
            "freq_hz",
            Some(AutoPoint {
                tick: 0,
                value: 500.0,
                shape: Shape::Linear,
            }),
            Some(AutoPoint {
                tick: 0,
                value: 600.0,
                shape: Shape::Linear,
            }),
        )
        .unwrap_err();
    assert!(error.to_string().contains("gesture"), "{error:#}");
    let error = ctl
        .edit_mix_automation(
            ids.track,
            MixAutomationLane::Volume,
            Some(MixPoint {
                tick: 0,
                value: -3.0,
            }),
            Some(MixPoint {
                tick: 0,
                value: -4.0,
            }),
        )
        .unwrap_err();
    assert!(error.to_string().contains("gesture"), "{error:#}");
    let error = ctl
        .edit_rack_macro_lane(
            ids.track,
            1,
            Some(AutoPoint {
                tick: 0,
                value: 0.25,
                shape: Shape::Linear,
            }),
            Some(AutoPoint {
                tick: 0,
                value: 0.5,
                shape: Shape::Linear,
            }),
        )
        .unwrap_err();
    assert!(error.to_string().contains("gesture"), "{error:#}");
    assert_eq!(sections(&ctl)?, sections_before);
    assert_eq!(
        ctl.automation_lane(DeviceTarget::Track(ids.track), ids.device, "freq_hz")?
            .points,
        effect_before
    );

    ctl.end_gesture();
    assert_eq!(ctl.undo_stack().undo_len(), depth + 1);
    assert_eq!(ctl.undo_stack().undo_label(), Some("Insert bars"));
    assert_eq!(
        ctl.automation_lane(DeviceTarget::Track(ids.track), ids.device, "freq_hz")?
            .points,
        effect_before
    );
    assert_eq!(
        MixPatch::read(ctl.project().track(ids.track).context("track")?)
            .map_err(anyhow::Error::msg)?,
        mix_before
    );
    assert_eq!(ctl.rack_macro_lane(ids.track, 1)?.points, macro_before);
    assert_eq!(
        ctl.project()
            .track(ids.track)
            .context("track")?
            .clip(ids.crossing)
            .context("clip")?
            .start(),
        Ticks(3840)
    );
    assert_eq!(sections(&ctl)?, sections_before);
    assert!(ctl.undo()?);
    assert!(Arc::ptr_eq(ctl.project(), &before));
    Ok(())
}

#[test]
fn existing_edits_leave_cues_sections_and_unknown_extensions_anchored_and_persisted() -> Result<()>
{
    let Fixture {
        _folder,
        mut ctl,
        ids,
    } = fixture()?;
    let sheet_before = sections(&ctl)?;
    let envelope_before = passthrough_envelope(&ctl)?;
    ctl.move_clip(ids.crossing, 960)?;
    ctl.set_loop(Some((0, 3840)), true)?;
    ctl.edit_automation(
        DeviceTarget::Track(ids.track),
        ids.device,
        "freq_hz",
        Some(AutoPoint {
            tick: 0,
            value: 500.0,
            shape: Shape::Linear,
        }),
        Some(AutoPoint {
            tick: 0,
            value: 600.0,
            shape: Shape::Linear,
        }),
    )?;
    assert_eq!(sections(&ctl)?, sheet_before);
    assert_eq!(ctl.project().loop_range(), Some((Ticks(0), Ticks(3840))));
    assert_eq!(ctl.undo_stack().undo_len(), 3);

    let copy = ctl.save_copy()?;
    let reopened = DocumentController::open(copy, true)?;
    assert_eq!(sections(&reopened)?, sheet_before);
    let envelope = passthrough_envelope(&reopened)?;
    assert_eq!(
        envelope["extensions"]["org.example.future"],
        envelope_before["extensions"]["org.example.future"]
    );
    assert_eq!(
        envelope["root"]["future"],
        envelope_before["root"]["future"]
    );
    assert_eq!(
        envelope["project"]["future"],
        envelope_before["project"]["future"]
    );
    assert_eq!(
        reopened.project().loop_range(),
        Some((Ticks(0), Ticks(3840)))
    );
    assert_eq!(
        reopened
            .project()
            .track(ids.track)
            .context("track")?
            .clip(ids.crossing)
            .context("clip")?
            .start(),
        Ticks(960)
    );
    assert_eq!(
        reopened
            .automation_lane(DeviceTarget::Track(ids.track), ids.device, "freq_hz")?
            .points[0],
        AutoPoint {
            tick: 0,
            value: 600.0,
            shape: Shape::Linear
        }
    );
    assert_eq!(reopened.undo_stack().undo_len(), 0);
    Ok(())
}
