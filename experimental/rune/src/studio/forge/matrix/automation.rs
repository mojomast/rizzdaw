//! Stopped-playhead edits follow the canonical route controls in the tab ring.
use super::super::editor;
use super::*;
use rizz_engine::{
    automation::{Point, Shape, evaluate},
    forge_node::lanes::Lanes,
};

#[cfg(feature = "workspace-experimental")]
#[path = "automation/curve.rs"]
mod curve;
#[cfg(feature = "workspace-experimental")]
#[path = "automation/precision.rs"]
mod precision;
#[path = "automation/region.rs"]
mod region;

// A shift or scale can empty the playhead bar. In both cases at least one
// point remains after the playhead, so Next is a stable precision stop.
const AFTER_TIME_EDIT: &str = if cfg!(feature = "workspace-experimental") {
    "next"
} else {
    "write"
};

pub(super) fn height(rows: usize) -> f32 {
    if rows == 0 {
        0.
    } else {
        let lines = if cfg!(feature = "workspace-experimental") {
            4.
        } else {
            2.
        };
        MATRIX_SECTION_SPACING + 28. + 36. * lines * rows as f32
    }
}

#[derive(Clone, Copy)]
enum Change {
    Write(f64),
    #[cfg(feature = "workspace-experimental")]
    Segment([Point; 2], Shape),
    Delete,
    Clear,
}

#[derive(Clone, Copy)]
struct Address {
    row: Row,
    session: rizz_core::ProjectId,
    compare: u64,
    revision: u64,
    tick: i64,
}

impl Address {
    fn current(self, s: &Studio) -> bool {
        self.session == s.session_id
            && self.row.current(s)
            && !s.playing
            && !s.record.active()
            && !s.automation.active()
            && s.position.max(0) == self.tick
            && s.song.ctl.document_revision() == self.revision
            && s.forge
                .editor
                .as_ref()
                .is_some_and(|e| !e.dirty() && e.compare.compare_revision() == self.compare)
    }

    fn commit(
        self,
        s: &mut Studio,
        tx: &mut Tx,
        focus: &'static str,
        edit: impl FnOnce(&mut crate::Controller, Target) -> anyhow::Result<()>,
    ) {
        if tx.key_repeat() || !self.current(s) {
            return;
        }
        let Ok(Some(binding)) = editor::prepare_binding(s) else {
            return;
        };
        let target = Target {
            revision: self.revision,
            ..self.row.target
        };
        let slot = self.row.slot;
        s.run(move |ctl| edit(ctl, target));
        if s.notice.is_empty() {
            let changed = s.song.ctl.document_revision() != self.revision;
            if changed && !binding.finish(s) {
                s.notice = "Depth edited · reopen Forge to refresh the editor".into();
            } else if focus == "exact" {
                // Even an unchanged submission retires the input.
                dock::focus(s, tx, format!("forge-deep-matrix.{slot}.depth"));
            } else if changed {
                let key = format!("forge-depth-{slot}-{focus}");
                dock::focus(s, tx, &key);
                tx.scroll_into_view(key);
            }
        }
        tx.instant();
    }

    fn apply(self, s: &mut Studio, tx: &mut Tx, change: Change, action: &'static str) {
        let focus = match (action, change) {
            ("down", Change::Write(v)) if v > -1. => "down",
            ("up", Change::Write(v)) if v < 1. => "up",
            ("exact", _) => "exact",
            #[cfg(feature = "workspace-experimental")]
            (_, Change::Segment(..)) => "segment",
            _ => "write",
        };
        let slot = self.row.slot;
        let tick = self.tick;
        self.commit(s, tx, focus, move |ctl, target| {
            let track = ctl
                .project()
                .track(target.track)
                .ok_or_else(|| anyhow::anyhow!("Missing Forge track"))?;
            let bank = Lanes::read(track).map_err(anyhow::Error::msg)?;
            let key = format!("forge.matrix.{slot}.depth");
            let mut points = bank
                .lanes
                .into_iter()
                .find(|l| l.target == key)
                .map(|l| l.points)
                .unwrap_or_default();
            let at = points.binary_search_by_key(&tick, |p| p.tick);
            match (change, at) {
                #[cfg(feature = "workspace-experimental")]
                (Change::Segment(expected, shape), _) => {
                    let Some((index, pair)) = curve::segment(&points, tick) else {
                        return Ok(());
                    };
                    anyhow::ensure!(pair == expected, "Depth segment changed · review the curve");
                    points[index].shape = shape;
                }
                (Change::Write(value), Ok(i)) => points[i].value = value,
                (Change::Write(value), Err(i)) => points.insert(
                    i,
                    Point {
                        tick,
                        value,
                        shape: Shape::Linear,
                    },
                ),
                (Change::Delete, Ok(i)) => {
                    points.remove(i);
                }
                (Change::Delete, Err(_)) => return Ok(()),
                (Change::Clear, _) => points.clear(),
            }
            ctl.edit_matrix_depth(target, slot as u8, points)
        });
    }

    fn bar_button(self, points: &[Point], copy: bool, reason: Option<&str>, dock: &Dock) -> El {
        let (id, name) = if copy {
            ("copy-bar", "Copy bar")
        } else {
            ("move-bar", "Move bar")
        };
        let slot = self.row.slot;
        let tick = self.tick;
        let key = format!("forge-depth-{slot}-{id}");
        let range = crate::Controller::matrix_depth_bar_range(points, tick, copy);
        let active = reason.is_none() && range.is_ok();
        let detail = match (reason, range) {
            (Some(why), _) | (None, Err(why)) => why.to_owned(),
            (None, Ok(range)) => format!(
                "{} depth points · one bar from tick {tick} to the next bar at tick {} · undoable",
                range.len(),
                tick + rizz_core::time::TICKS_PER_BAR
            ),
        };
        let label = format!("Matrix {slot} · {name} · {detail}");
        // 336 px for the point controls, then two 74 px buttons and two gaps.
        let face = fx::button(self.row.t, &key, name, 74., false, active, |_| {})
            .label(label.clone())
            .help(label);
        if !active {
            return face;
        }
        dock.button(face, key, move |s, tx| {
            self.commit(s, tx, AFTER_TIME_EDIT, |ctl, target| {
                ctl.shift_matrix_depth_bar(target, slot as u8, tick, copy)
            });
        })
    }
}

pub(super) fn bank(s: &Studio, draft: &Draft) -> Option<Lanes> {
    let editor = s.forge.editor.as_ref()?;
    if !editor.current(s) || editor.compare.comparing() || editor.draft.target() != draft.target() {
        return None;
    }
    let track = s.song.doc().track(draft.target().track)?;
    if !rizz_engine::forge_score::live_midi(track) {
        return None;
    }
    Lanes::read(track).ok()
}

pub(super) fn points(bank: Option<&Lanes>, slot: u64) -> &[Point] {
    let key = format!("forge.matrix.{slot}.depth");
    bank.and_then(|b| b.lanes.iter().find(|l| l.target == key))
        .map_or(&[], |l| l.points.as_slice())
}

// Two lines keep the object of each action visible even at the compact
// widths. Only the button itself participates in the dock ring.
fn point_button(t: Tokens, key: &str, name: &str, width: f32, selected: bool, active: bool) -> El {
    let Some((verb, object)) = name.split_once(' ') else {
        return fx::button(t, key, name, width, selected, active, |_| {});
    };
    let ink = if selected {
        t.background
    } else if active {
        t.text
    } else {
        t.secondary
    };
    let caption = |part: &str| text(part.to_owned()).font(CAPTION.lh(13.)).color(ink);
    let face = col()
        .key(key.to_owned())
        .role("button")
        .size(width, 30.)
        .center()
        .radius(t.control_radius)
        .fill(if selected { t.accent } else { t.raised })
        .child(caption(verb))
        .child(caption(object));
    if active {
        face.focusable(true)
            .focus_ring(2., 1., t.text)
            .hover_fill(if selected { t.text } else { t.stroke })
    } else {
        face.disabled(true)
    }
}

pub(super) fn view(
    s: &Studio,
    draft: &Draft,
    t: Tokens,
    bank: Option<&Lanes>,
    enabled: bool,
    dock: &Dock,
    view: &MatrixSectionView,
) -> El {
    let target = draft.target();
    let tick = s.position.max(0);
    let revision = s.song.ctl.document_revision();
    let dirty = draft.dirty();
    let reason = if bank.is_none() {
        Some("Depth automation needs the current, editable Forge MIDI patch")
    } else if s.automation.active() {
        Some("Finish the automation pass before editing depth points")
    } else if s.playing || s.record.active() {
        Some("Stop playback to edit depth points")
    } else if dirty {
        Some("Apply the patch before editing depth points")
    } else if !enabled {
        Some("Depth automation unavailable")
    } else {
        None
    };
    let title = reason.map(str::to_owned).unwrap_or_else(|| {
        format!("Depth automation · tick {tick} · ±1% · Bar starts at playhead")
    });
    let mut body = col()
        .size(
            view.frame.width,
            height(view.rows.len()) - MATRIX_SECTION_SPACING,
        )
        .gap(6.)
        .child(
            text(title)
                .font(CAPTION)
                .color(t.accent)
                .key("forge-depth-status"),
        );
    for route in &view.rows {
        let slot = route.slot;
        let address = Address {
            row: Row {
                target,
                revision: draft.edit_revision(),
                slot,
                t,
                enabled,
            },
            session: s.session_id,
            compare: s
                .forge
                .editor
                .as_ref()
                .map_or(0, |e| e.compare.compare_revision()),
            revision,
            tick,
        };
        let key = format!("matrix.{slot}.depth");
        let manual = draft.plain(&key);
        let points = points(bank, slot);
        let at = points.binary_search_by_key(&tick, |p| p.tick).is_ok();
        let lane = evaluate(points, tick);
        let value = lane.or(manual);
        let detail = depth_summary(route.depth.physical_value, lane, dirty);
        let description = format!(
            "Matrix {slot} · tick {tick} · {detail}. {} lane points.",
            points.len()
        );
        let label = value.map_or_else(
            || format!("{slot:02}  —"),
            |v| format!("{slot:02}  {:+.1}%", v * 100.),
        );
        let mut line = row().items_center().gap(4.).child(
            text(label)
                .key(format!("forge-depth-{slot}-value"))
                .w(98.)
                .font(NUMBER)
                .color(if at { t.accent } else { t.secondary })
                .label(description.clone())
                .help(description),
        );
        let current = value.unwrap_or_default();
        for (id, name, width, action, allowed, help) in [
            (
                "down",
                "−",
                28.,
                Change::Write((current - 0.01).max(-1.)),
                current > -1.,
                "Write a lane point one percentage point lower",
            ),
            (
                "up",
                "+",
                28.,
                Change::Write((current + 0.01).min(1.)),
                current < 1.,
                "Write a lane point one percentage point higher",
            ),
            (
                "write",
                "Write manual",
                56.,
                Change::Write(manual.unwrap_or_default()),
                true,
                if at {
                    "Write manual value over this point, keeping its shape"
                } else {
                    "Write manual value into a new lane point here"
                },
            ),
            (
                "delete",
                "Delete point",
                58.,
                Change::Delete,
                at,
                if points.len() == 1 && at {
                    "Delete point here. Removing the last point restores manual depth"
                } else {
                    "Delete point here only. Keep all other points"
                },
            ),
            (
                "clear",
                "Clear lane",
                48.,
                Change::Clear,
                !points.is_empty(),
                "Clear lane. Remove all points for this slot and restore manual depth. Undoable",
            ),
        ] {
            let key = format!("forge-depth-{slot}-{id}");
            let active = reason.is_none() && allowed && manual.is_some();
            let mut guidance = format!("Matrix {slot} · {help} · tick {tick}. {detail}.");
            let unavailable = match id {
                "delete" if !at => Some("No point at this tick."),
                "clear" if points.is_empty() => Some("No lane to clear."),
                "up" | "down" if !allowed => Some("Signed depth limit reached."),
                _ => None,
            };
            if let Some(why) = reason.or(unavailable) {
                guidance.push(' ');
                guidance.push_str(why);
            }
            let button = point_button(t, &key, name, width, id == "write" && at, active)
                .label(guidance.clone())
                .help(guidance);
            line = line.child(if active {
                dock.button(button, key, move |s, tx| address.apply(s, tx, action, id))
            } else {
                button
            });
        }
        let bar_reason = reason.or_else(|| {
            (!address.current(s) || manual.is_none())
                .then_some("Finish the current Forge edit first")
        });
        for copy in [true, false] {
            line = line.child(address.bar_button(points, copy, bar_reason, dock));
        }
        body = body.child(line);
        #[cfg(feature = "workspace-experimental")]
        {
            body = body.child(precision::strip(s, address, points, manual, reason, dock));
            // Never present a saved lane as belonging to a different draft
            // route. Playback can still inspect the applied curve read-only.
            let applied = bank.is_some() && !dirty && address.row.writable(s);
            body = body.child(curve::strip(address, points, applied, bar_reason, dock));
        }
        body = body.child(region::strip(address, points, bar_reason, dock));
    }
    body
}

#[cfg(test)]
#[test]
fn compact_signed_lane_and_manual_controls_have_distinct_meanings() -> anyhow::Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = crate::Controller::create(&folder.path().join("Signed.rizz"))?;
    let mut score = crate::Score::load(&path, true)?;
    let track = score.ctl.add_forge_track("Gold Finch")?;
    let target = Target {
        track,
        slot: score
            .doc()
            .track(track)
            .unwrap()
            .native_instrument()
            .unwrap()
            .id,
        revision: score.ctl.document_revision(),
    };
    let endpoints = [
        Point {
            tick: 0,
            value: -1.,
            shape: Shape::Linear,
        },
        Point {
            tick: 960,
            value: 0.5,
            shape: Shape::Step,
        },
    ];
    score.ctl.edit_matrix_depth(target, 1, endpoints.to_vec())?;
    score.reindex();
    let mut s = Studio::new(score);
    crate::forge::open_first_editor_matrix(&mut s);
    s.position = 480;
    let manual = s
        .forge
        .editor
        .as_ref()
        .unwrap()
        .draft
        .plain("matrix.1.depth")
        .unwrap();
    let mut rt = rune::Runtime::new(
        s,
        |s: &Studio, _: &mut rune::Cx<Studio>| crate::forge::view(s, 516., 1100.),
        (516., 1100.),
        rune::Env::new(true, 1.),
    );
    let label = |rt: &rune::Runtime<Studio>, key: &str| {
        rt.elements()
            .iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .and_then(|e| e.label.clone())
            .unwrap_or_else(|| panic!("missing label: {key}"))
    };
    let lane = |s: &Studio| {
        Lanes::read(s.song.doc().track(track).unwrap())
            .unwrap()
            .lanes
    };
    rt.frame(0.016);
    let summary = format!(
        "Manual {:+.1}% · Effective -25.0% (lane override)",
        manual * 100.
    );
    assert!(rt.elements().iter().any(|e| {
        e.key.as_deref() == Some("forge-matrix-1-stored")
            && e.text
                .as_deref()
                .is_some_and(|line| line.starts_with(&summary))
    }));
    assert!(label(&rt, "forge-depth-1-value").contains(&summary));
    let audition = label(&rt, "forge-matrix-title");
    assert!(audition.contains("first 8 seconds") && audition.contains("omits local M2"));
    let row_summary = label(&rt, "forge-matrix-row-1");
    assert!(
        row_summary.contains("The lane replaces manual depth during playback."),
        "{row_summary}"
    );
    assert!(
        row_summary.contains("Stored route depth remains the non-lane fallback."),
        "{row_summary}"
    );
    assert!(
        !row_summary.contains("Stored route depth applies until edited."),
        "{row_summary}"
    );
    let slider = "forge-matrix-1-depth";
    assert!(label(&rt, slider).contains("zero manual depth only"));
    let write = "forge-depth-1-write";
    let delete = "forge-depth-1-delete";
    let clear = "forge-depth-1-clear";
    for (key, action, width) in [
        (write, "Write manual value", 56.),
        (delete, "Delete point", 58.),
        (clear, "Clear lane", 48.),
    ] {
        assert!(label(&rt, key).contains(action));
        let [x, _, w, h] = rt.presented(key).unwrap().0;
        assert_eq!((w, h), (width, 30.));
        assert!(x + w <= 516.);
    }
    rt.click(write);
    rt.frame(0.016);
    assert_eq!(lane(&rt.state)[0].points[1].value, manual);
    assert!(label(&rt, write).contains("Write manual value"));
    rt.click(delete);
    rt.frame(0.016);
    assert_eq!(lane(&rt.state)[0].points, endpoints);
    let revision = rt.state.song.ctl.document_revision();
    rt.update(|s, tx| dock::focus(s, tx, slider));
    rt.frame(0.016);
    let event = rune::KeyEvent::from(Key::Delete);
    rt.key(event.clone());
    rt.key_up(event);
    rt.frame(0.016);
    assert_eq!(
        rt.state
            .forge
            .editor
            .as_ref()
            .unwrap()
            .draft
            .plain("matrix.1.depth"),
        Some(0.)
    );
    assert_eq!(rt.state.song.ctl.document_revision(), revision);
    assert_eq!(lane(&rt.state)[0].points, endpoints);
    Ok(())
}

#[cfg(test)]
#[test]
fn compact_bar_controls_copy_by_keyboard_and_move_by_click() -> anyhow::Result<()> {
    use std::sync::Arc;
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = crate::Controller::create(&folder.path().join("MatrixBars.rizz"))?;
    let mut score = crate::Score::load(&path, true)?;
    let id = score.ctl.add_forge_track("Gold Finch")?;
    score.reindex();
    let mut s = Studio::new(score);
    crate::forge::open_first_editor_matrix(&mut s);
    let mut rt = rune::Runtime::new(
        s,
        |s: &Studio, _: &mut rune::Cx<Studio>| crate::forge::view(s, 516., 1100.),
        (516., 1100.),
        rune::Env::new(true, 1.),
    );
    let ticks = |s: &Studio| {
        let lanes = Lanes::read(s.song.doc().track(id).unwrap()).unwrap();
        lanes.lanes[0]
            .points
            .iter()
            .map(|p| p.tick)
            .collect::<Vec<_>>()
    };
    rt.frame(0.016);
    rt.click("forge-depth-1-write");
    rt.frame(0.016);
    let before = rt.state.song.doc().clone();
    let revision = rt.state.song.ctl.document_revision();
    let copy = "forge-depth-1-copy-bar";
    let move_bar = "forge-depth-1-move-bar";
    let (cx, cy) = rt.find(copy).unwrap();
    let (mx, my) = rt.find(move_bar).unwrap();
    assert!(mx >= cx + 74. && mx + 37. <= 516. && cy == my);
    rt.update(|s, tx| dock::focus(s, tx, copy));
    rt.frame(0.016);
    let enter = rune::KeyEvent::from(Key::Enter);
    rt.key(enter.clone());
    rt.key_up(enter);
    rt.frame(0.016);
    assert_eq!(ticks(&rt.state), [0, 3840]);
    let copied = rt.state.song.doc().clone();
    rt.click(move_bar); // occupied destination
    rt.frame(0.016);
    assert!(Arc::ptr_eq(&copied, rt.state.song.doc()));
    rt.update(|s, tx| {
        s.position = 3840;
        tx.instant();
    });
    rt.frame(0.016);
    rt.click(move_bar);
    rt.frame(0.016);
    assert_eq!(ticks(&rt.state), [0, 7680]);
    assert_eq!(rt.state.song.ctl.document_revision(), revision + 2);
    assert!(rt.state.forge.editor.as_ref().unwrap().current(&rt.state));
    assert!(rt.state.song.ctl.undo()? && Arc::ptr_eq(&copied, rt.state.song.doc()));
    assert!(rt.state.song.ctl.undo()? && Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[cfg(test)]
#[test]
fn matrix_depth_writes_two_ticks_and_clears_without_losing_editor() -> anyhow::Result<()> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = crate::Controller::create(&folder.path().join("Depth.rizz"))?;
    let mut score = crate::Score::load(&path, true)?;
    let id = score.ctl.add_forge_track("Gold Finch")?;
    score.reindex();
    let mut s = Studio::new(score);
    crate::forge::open_first_editor_matrix(&mut s);
    let mut rt = rune::Runtime::new(
        s,
        |s: &Studio, _: &mut rune::Cx<Studio>| crate::forge::view(s, 960., 840.),
        (960., 840.),
        rune::Env::new(true, 1.),
    );
    let lanes = |s: &Studio| Lanes::read(s.song.doc().track(id).unwrap()).unwrap().lanes;
    rt.frame(0.016);
    rt.click("forge-depth-1-write");
    rt.frame(0.016);
    let first = lanes(&rt.state)[0].points[0];
    assert_eq!(first.tick, 0);
    for field in ["source", "via", "dest", "route"] {
        rt.click(&format!("forge-matrix-1-{field}"));
        rt.frame(0.016);
        assert!(rt.state.notice.contains("Clear Matrix 1 depth automation"));
        assert!(!rt.state.forge.editor.as_ref().unwrap().dirty());
    }
    rt.update(|s, tx| {
        s.position = 960;
        tx.instant();
    });
    rt.frame(0.016);
    rt.click("forge-depth-1-down");
    rt.frame(0.016);
    let bank = lanes(&rt.state);
    assert_eq!(bank[0].points.len(), 2);
    assert_eq!(bank[0].points[1].tick, 960);
    assert!((bank[0].points[1].value - first.value + 0.01).abs() < 1e-7);
    rt.click("forge-depth-1-delete");
    rt.frame(0.016);
    assert_eq!(lanes(&rt.state)[0].points, vec![first]);
    rt.click("forge-depth-1-clear");
    rt.frame(0.016);
    assert!(lanes(&rt.state).is_empty());
    assert!(rt.state.forge.editor.as_ref().unwrap().current(&rt.state));
    Ok(())
}
