//! U18 #148: timeline time-edit controller tests.
//!
//! These tests exercise the production `TimeOp` planner and controller commit
//! path (`plan_time_op` / `apply_time_op`) across clips, automation, cues and
//! sections, loop and opaque passthrough data.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result};
use rizz_core::edit::DeviceTarget;
use rizz_core::{BuiltinKind, ClipId, DeviceId, ProjectId, Samples, Ticks, TrackId};
use rizz_engine::automation::{Point as AutoPoint, Shape};
use rizz_engine::forge_node::lanes::Lanes as ForgeLanes;
use rizz_engine::mix::Point as MixPoint;
use rizz_engine::mix::v2::Patch as MixPatch;
use serde_json::{Value, json};

use super::{DocumentController, TimeOp};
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
    file["future"] = json!({"keep": true});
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
    let op = TimeOp::Insert {
        at: INSERT_AT,
        len: INSERT_LEN,
    };
    let revision = ctl.document_revision();
    let depth = ctl.undo_stack().undo_len();
    let plan = ctl.plan_time_op(op)?;
    assert_eq!(plan.op(), op);
    assert_eq!(plan.label(), "Insert bars");
    assert_eq!(plan.revision(), revision);
    assert!(!plan.is_noop());
    assert!(Arc::ptr_eq(ctl.project(), &before));
    assert_eq!(ctl.document_revision(), revision);
    assert_eq!(ctl.undo_stack().undo_len(), depth);

    ctl.apply_time_op(op)?;
    assert_eq!(ctl.undo_stack().undo_len(), depth + 1);
    assert_eq!(ctl.undo_stack().undo_label(), Some("Insert bars"));
    let after = ctl.project().clone();
    assert!(!Arc::ptr_eq(&before, &after));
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
    let op = TimeOp::Insert {
        at: INSERT_AT,
        len: INSERT_LEN,
    };
    ctl.audio.inject_fault(false);
    assert!(ctl.apply_time_op(op).is_err());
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
    let error = ctl
        .apply_time_op(TimeOp::Insert {
            at: INSERT_AT,
            len: INSERT_LEN,
        })
        .unwrap_err();
    assert!(error.to_string().contains("gesture"), "{error:#}");
    let error = ctl
        .plan_time_op(TimeOp::Delete { at: 0, len: 960 })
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
    let before = ctl.project().clone();
    let revision = ctl.document_revision();
    let plan = ctl.plan_time_op(TimeOp::Insert {
        at: INSERT_AT,
        len: INSERT_LEN,
    })?;
    assert!(!plan.is_noop());
    assert_eq!(plan.revision(), revision);
    assert!(Arc::ptr_eq(ctl.project(), &before));
    assert_eq!(ctl.document_revision(), revision);
    assert_eq!(ctl.undo_stack().undo_len(), 0);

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

#[test]
fn delete_time_op_splits_clips_removes_points_and_cues_and_clamps_loop() -> Result<()> {
    let Fixture {
        _folder,
        mut ctl,
        ids,
    } = fixture()?;
    let before = ctl.project().clone();
    let crossing_passthrough = before
        .track(ids.track)
        .context("track")?
        .clip(ids.crossing)
        .context("crossing clip")?
        .passthrough()
        .clone();
    ctl.apply_time_op(TimeOp::Delete {
        at: 1920,
        len: 3840,
    })?;
    assert_eq!(ctl.undo_stack().undo_label(), Some("Delete bars"));
    assert_eq!(ctl.project().loop_range(), Some((Ticks(0), Ticks(3840))));
    assert!(ctl.project().loop_enabled());

    let track = ctl.project().track(ids.track).context("track")?;
    assert_eq!(track.clips().len(), 3);
    let left = track.clip(ids.crossing).context("left clip")?;
    assert_eq!((left.start(), left.length()), (Ticks(0), Ticks(1920)));
    assert_eq!(left.source_offset(), Samples(0));
    assert_eq!((left.fade_in(), left.fade_out()), (Ticks(120), Ticks(0)));
    assert_eq!(left.passthrough(), &crossing_passthrough);
    let right = track
        .clips()
        .iter()
        .find(|clip| clip.start() == Ticks(1920))
        .context("right clip")?;
    assert_ne!(right.id(), ids.crossing);
    assert_eq!(right.length(), Ticks(1920));
    assert_eq!(right.source_offset(), Samples(144_000));
    assert_eq!(right.gain_db().get(), -3.0);
    assert_eq!((right.fade_in(), right.fade_out()), (Ticks(0), Ticks(240)));
    assert_eq!(right.passthrough(), &crossing_passthrough);
    let after = track.clip(ids.after).context("after clip")?;
    assert_eq!(after.start(), Ticks(3840));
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
        vec![AutoPoint {
            tick: 0,
            value: 600.0,
            shape: Shape::Linear
        }]
    );
    let patch = MixPatch::read(track).map_err(anyhow::Error::msg)?;
    assert_eq!(
        patch
            .volume
            .iter()
            .map(|point| (point.tick, point.value))
            .collect::<Vec<_>>(),
        vec![(0_i64, -3.0_f32), (1920, -9.0)]
    );
    assert!(patch.pan.is_empty());
    let macro_lane = ctl.rack_macro_lane(ids.track, 1)?;
    assert_eq!(
        macro_lane
            .points
            .iter()
            .map(|point| (point.tick, point.value))
            .collect::<Vec<_>>(),
        vec![(0_i64, 0.25_f64), (1920, 0.75)]
    );
    let forge = ForgeLanes::read(track).map_err(anyhow::Error::msg)?;
    let forge_lane = forge
        .lanes
        .iter()
        .find(|lane| lane.target == "forge.osc1.level")
        .context("forge lane")?;
    assert_eq!(
        forge_lane
            .points
            .iter()
            .map(|point| (point.tick, point.value, point.shape))
            .collect::<Vec<_>>(),
        vec![(0_i64, 0.25_f64, Shape::Linear), (1920, 0.75, Shape::Step),]
    );
    assert_eq!(
        sections(&ctl)?,
        json!({
            "version": 1,
            "cues": [
                {"label": "Intro", "color": 0, "start_ticks": 0, "end_ticks": 3840},
                {"label": "Tail", "color": 2, "start_ticks": 1920},
                {"label": "After", "color": 3, "start_ticks": 3840, "end_ticks": 7680}
            ]
        })
    );

    assert!(ctl.undo()?);
    assert!(Arc::ptr_eq(ctl.project(), &before));
    assert!(ctl.redo()?);
    let copy = ctl.save_copy()?;
    let reopened = DocumentController::open(copy, true)?;
    assert_eq!(
        reopened.project().loop_range(),
        Some((Ticks(0), Ticks(3840)))
    );
    assert_eq!(sections(&reopened)?, sections(&ctl)?);
    assert_eq!(
        reopened
            .project()
            .track(ids.track)
            .context("track")?
            .clips()
            .len(),
        3
    );
    Ok(())
}

#[test]
fn duplicate_time_op_copies_in_range_and_preserves_original_snapshot_on_undo() -> Result<()> {
    let Fixture {
        _folder,
        mut ctl,
        ids,
    } = fixture()?;
    let before = ctl.project().clone();
    let op = TimeOp::Duplicate {
        start: 3840,
        end: 7680,
    };
    let plan = ctl.plan_time_op(op)?;
    assert_eq!(plan.label(), "Duplicate section");
    assert!(!plan.is_noop());
    ctl.apply_time_op(op)?;
    assert_eq!(ctl.undo_stack().undo_label(), Some("Duplicate section"));
    assert_eq!(ctl.project().loop_range(), Some((Ticks(0), Ticks(7680))));

    let track = ctl.project().track(ids.track).context("track")?;
    assert_eq!(track.clips().len(), 3);
    let original = track.clip(ids.crossing).context("original clip")?;
    assert_eq!(
        (
            original.start(),
            original.length(),
            original.source_offset()
        ),
        (Ticks(0), Ticks(7680), Samples(0))
    );
    assert_eq!(
        (original.fade_in(), original.fade_out()),
        (Ticks(120), Ticks(240))
    );
    let copy = track
        .clips()
        .iter()
        .find(|clip| clip.start() == Ticks(7680) && clip.id() != ids.after)
        .context("copied clip")?;
    assert_ne!(copy.id(), ids.crossing);
    assert_eq!(copy.length(), Ticks(3840));
    assert_eq!(copy.source_offset(), Samples(96_000));
    assert_eq!(copy.gain_db().get(), -3.0);
    assert_eq!(copy.name(), "Crossing");
    assert_eq!((copy.fade_in(), copy.fade_out()), (Ticks(0), Ticks(240)));
    assert_eq!(copy.passthrough(), original.passthrough());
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
                tick: 3840,
                value: 1000.0,
                shape: Shape::Step
            },
            AutoPoint {
                tick: 5760,
                value: 1250.0,
                shape: Shape::Curved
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
                tick: 3840,
                value: 1100.0,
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
            .map(|point| (point.tick, point.value))
            .collect::<Vec<_>>(),
        vec![
            (0_i64, -3.0_f32),
            (3840, -6.0),
            (5760, -9.0),
            (7680, -6.0),
            (9600, -9.0),
        ]
    );
    assert_eq!(
        patch
            .pan
            .iter()
            .map(|point| (point.tick, point.value))
            .collect::<Vec<_>>(),
        vec![(3840_i64, 0.25_f32), (7680, 0.25)]
    );
    let macro_lane = ctl.rack_macro_lane(ids.track, 1)?;
    assert_eq!(
        macro_lane
            .points
            .iter()
            .map(|point| (point.tick, point.value))
            .collect::<Vec<_>>(),
        vec![
            (0_i64, 0.25_f64),
            (3840, 0.5),
            (5760, 0.75),
            (7680, 0.5),
            (9600, 0.75),
        ]
    );
    let forge = ForgeLanes::read(track).map_err(anyhow::Error::msg)?;
    let forge_lane = forge
        .lanes
        .iter()
        .find(|lane| lane.target == "forge.osc1.level")
        .context("forge lane")?;
    assert_eq!(
        forge_lane
            .points
            .iter()
            .map(|point| (point.tick, point.value, point.shape))
            .collect::<Vec<_>>(),
        vec![
            (0_i64, 0.25_f64, Shape::Linear),
            (3840, 0.5, Shape::Linear),
            (5760, 0.75, Shape::Step),
            (7680, 0.5, Shape::Linear),
            (9600, 0.75, Shape::Step),
        ]
    );
    assert_eq!(
        sections(&ctl)?,
        json!({
            "version": 1,
            "cues": [
                {"label": "Intro", "color": 0, "start_ticks": 0, "end_ticks": 7680},
                {"label": "Marker", "color": 1, "start_ticks": 1920},
                {"label": "Tail", "color": 2, "start_ticks": 5760},
                {"label": "Intro", "color": 0, "start_ticks": 7680, "end_ticks": 11520},
                {"label": "Tail", "color": 2, "start_ticks": 9600},
                {"label": "After", "color": 3, "start_ticks": 11520, "end_ticks": 15360}
            ]
        })
    );

    assert!(ctl.undo()?);
    assert!(Arc::ptr_eq(ctl.project(), &before));
    assert!(ctl.redo()?);
    let reopened = DocumentController::open(ctl.save_copy()?, true)?;
    assert_eq!(
        reopened.project().loop_range(),
        Some((Ticks(0), Ticks(7680)))
    );
    assert_eq!(sections(&reopened)?, sections(&ctl)?);
    assert_eq!(
        reopened
            .project()
            .track(ids.track)
            .context("track")?
            .clips()
            .len(),
        3
    );
    Ok(())
}

#[test]
fn time_op_plan_is_read_only_and_noop_preserves_redo() -> Result<()> {
    let Fixture {
        _folder,
        mut ctl,
        ids,
    } = fixture()?;
    let op = TimeOp::Insert {
        at: 50_000_000,
        len: 3840,
    };
    let before = ctl.project().clone();
    let revision = ctl.document_revision();
    let depth = ctl.undo_stack().undo_len();
    let plan = ctl.plan_time_op(op)?;
    assert!(plan.is_noop());
    assert_eq!(plan.op(), op);
    assert_eq!(plan.revision(), revision);
    assert!(Arc::ptr_eq(ctl.project(), &before));
    assert_eq!(ctl.document_revision(), revision);
    assert_eq!(ctl.undo_stack().undo_len(), depth);

    ctl.move_clip(ids.crossing, 960)?;
    assert!(ctl.undo()?);
    let before = ctl.project().clone();
    let revision = ctl.document_revision();
    let depth = ctl.undo_stack().undo_len();
    assert!(ctl.undo_stack().can_redo());
    assert_eq!(ctl.undo_stack().redo_label(), Some("Move Clip"));
    ctl.apply_time_op(op)?;
    assert!(Arc::ptr_eq(ctl.project(), &before));
    assert_eq!(ctl.document_revision(), revision);
    assert_eq!(ctl.undo_stack().undo_len(), depth);
    assert!(ctl.undo_stack().can_redo());
    assert_eq!(ctl.undo_stack().redo_label(), Some("Move Clip"));
    Ok(())
}

#[test]
fn time_op_rejects_invalid_ranges_gestures_and_newer_schema() -> Result<()> {
    let Fixture {
        _folder,
        mut ctl,
        ids: _,
    } = fixture()?;
    let before = ctl.project().clone();
    let depth = ctl.undo_stack().undo_len();
    for op in [
        TimeOp::Insert { at: -1, len: 3840 },
        TimeOp::Insert { at: 0, len: 0 },
        TimeOp::Delete { at: 0, len: -1 },
        TimeOp::Delete {
            at: i64::MAX,
            len: 1,
        },
        TimeOp::Duplicate {
            start: 3840,
            end: 3840,
        },
        TimeOp::Duplicate {
            start: 3840,
            end: 1920,
        },
        TimeOp::Duplicate { start: -1, end: 10 },
    ] {
        assert!(ctl.plan_time_op(op).is_err());
        assert!(ctl.apply_time_op(op).is_err());
    }
    assert!(Arc::ptr_eq(ctl.project(), &before));
    assert_eq!(ctl.undo_stack().undo_len(), depth);

    ctl.begin_gesture("busy");
    let error = ctl
        .apply_time_op(TimeOp::Insert {
            at: INSERT_AT,
            len: INSERT_LEN,
        })
        .unwrap_err();
    assert!(error.to_string().contains("gesture"), "{error:#}");
    ctl.end_gesture();
    assert!(Arc::ptr_eq(ctl.project(), &before));
    assert_eq!(ctl.undo_stack().undo_len(), depth);

    ctl.extensions.newer_schema = Some(2);
    let error = ctl
        .apply_time_op(TimeOp::Insert {
            at: INSERT_AT,
            len: INSERT_LEN,
        })
        .unwrap_err();
    assert_eq!(error.to_string(), "Newer project is read-only");
    ctl.extensions.newer_schema = None;
    assert!(Arc::ptr_eq(ctl.project(), &before));
    assert_eq!(ctl.undo_stack().undo_len(), depth);
    Ok(())
}

#[test]
fn delete_all_time_op_clears_loop_clips_and_retires_reopened_macro_bank() -> Result<()> {
    let Fixture {
        _folder,
        mut ctl,
        ids,
    } = fixture()?;
    ctl.apply_time_op(TimeOp::Delete { at: 0, len: 11520 })?;
    assert_eq!(ctl.project().loop_range(), None);
    assert!(!ctl.project().loop_enabled());
    assert!(
        ctl.project()
            .track(ids.track)
            .context("track")?
            .clips()
            .is_empty()
    );
    assert_eq!(sections(&ctl)?, json!({"version": 1, "cues": []}));
    assert!(
        ctl.automation_lane(DeviceTarget::Track(ids.track), ids.device, "freq_hz")?
            .points
            .is_empty()
    );
    assert!(
        ctl.automation_lane(DeviceTarget::Master, ids.master_device, "freq_hz")?
            .points
            .is_empty()
    );
    let track = ctl.project().track(ids.track).context("track")?;
    let patch = MixPatch::read(track).map_err(anyhow::Error::msg)?;
    assert!(patch.volume.is_empty());
    assert!(patch.pan.is_empty());
    assert!(patch.cutoff.is_empty());
    assert!(ctl.rack_macro_lane(ids.track, 1)?.points.is_empty());
    assert!(
        ForgeLanes::read(track)
            .map_err(anyhow::Error::msg)?
            .lanes
            .is_empty()
    );

    let reopened = DocumentController::open(ctl.save_copy()?, true)?;
    assert_eq!(reopened.project().loop_range(), None);
    assert_eq!(sections(&reopened)?, json!({"version": 1, "cues": []}));
    assert!(reopened.rack_macro_lane(ids.track, 1)?.points.is_empty());
    assert!(
        reopened
            .automation_lane(DeviceTarget::Track(ids.track), ids.device, "freq_hz")?
            .points
            .is_empty()
    );
    let reopened_track = reopened.project().track(ids.track).context("track")?;
    let fields: Value =
        serde_json::from_str(reopened_track.passthrough().as_json().unwrap_or("{}"))?;
    assert!(fields.get("org.rizzdaw.rack-macro-lanes").is_none());
    Ok(())
}
