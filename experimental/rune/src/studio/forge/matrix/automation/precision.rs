//! Adapt the workspace strip to Forge's roving dock and existing exact-entry
//! buffer. The engine lane remains the only point list and transport owns time.
use super::*;
use crate::workspace_ui::automation_strip::{
    AutomationStripModel, PlayheadValue, PointValueKind, format_value, parse_value,
};
use std::sync::Arc;

const INVALID: &str = "Enter a depth from −1 to +1 or −100% to +100%";

fn exact_key(slot: u64) -> String {
    // Match the root Forge Escape handler's focus return.
    format!("forge-deep-matrix.{slot}.depth")
}

fn project(
    address: Address,
    points: &[Point],
    manual: Option<f64>,
    reason: Option<&str>,
) -> AutomationStripModel {
    let slot = address.row.slot;
    let tick = address.tick as u64;
    let i = points.partition_point(|p| p.tick < address.tick);
    let percent = |v: f64| (v * 100.) as f32;
    let playhead = match points.get(i) {
        Some(p) if p.tick == address.tick => PlayheadValue::OnPoint {
            tick,
            value: percent(p.value),
        },
        _ => match evaluate(points, address.tick) {
            Some(v) => PlayheadValue::Interpolated { value: percent(v) },
            None => manual.map_or(PlayheadValue::Empty, |v| PlayheadValue::Manual {
                value: percent(v),
            }),
        },
    };
    AutomationStripModel {
        key: format!("forge-depth-{slot}"),
        param_id: format!("forge.matrix.{slot}.depth"),
        label: format!("Matrix {slot} depth"),
        kind: PointValueKind::Percent,
        playhead,
        playhead_tick: tick,
        // Include both strict neighbours even when already on a point.
        points: points[i.saturating_sub(1)..(i + 2).min(points.len())]
            .iter()
            .map(|p| (p.tick as u64, percent(p.value)))
            .collect(),
        focused_tick: points
            .get(i)
            .filter(|p| p.tick == address.tick)
            .map(|_| tick),
        min: -100.,
        max: 100.,
        enabled: manual.is_some(),
        read_only: reason.is_some(),
        stale: !address.row.enabled,
        doc_revision: address.revision,
        revision: address.row.revision,
    }
}

fn parse(model: &AutomationStripModel, input: &str) -> Option<f64> {
    let input = input.trim();
    let (kind, digits, scale) = match input.strip_suffix('%') {
        Some(v) => (model.kind, v.trim(), 100.),
        None => (PointValueKind::Plain, input, 1.),
    };
    // Use the strip's physical unit grammar. Keep the engine's f64 precision
    // for the write and bounds check (a rounded f32 can hide overflow).
    parse_value(kind, input)?;
    let value = digits.parse::<f64>().ok()? / scale;
    (f64::from(model.min) / 100. ..=f64::from(model.max) / 100.)
        .contains(&value)
        .then_some(value)
}

fn session(s: &Studio, model: &Arc<AutomationStripModel>) -> bool {
    s.forge
        .editor
        .as_ref()
        .and_then(|e| e.depth_entry.as_ref())
        .is_some_and(|active| Arc::ptr_eq(active, model))
        && s.forge
            .controls
            .entry
            .as_ref()
            .is_some_and(|(key, _)| model.param_id.strip_prefix("forge.") == Some(*key))
}

fn retire(s: &mut Studio) {
    s.forge.controls.entry = None;
    if s.notice == INVALID {
        s.notice.clear();
    }
    if let Some(editor) = &mut s.forge.editor {
        editor.depth_entry = None;
    }
}

fn input(address: Address, model: &Arc<AutomationStripModel>, edit: &rune::TextEdit) -> El {
    let t = address.row.t;
    let key = format!("{}-entry", model.key);
    let mounted = key.clone();
    let editing = model.clone();
    let blur = model.clone();
    let cancel = model.clone();
    let submit = model.clone();
    let field = rune::text_input(edit, NUMBER)
        .key(key.clone())
        .single_line()
        .size(134., 30.)
        .padding(5.)
        .fill(t.background)
        .color(t.text)
        .radius(t.control_radius)
        .focus_ring(1., 1., t.accent)
        .label(format!("{} at tick {}", model.label, model.playhead_tick))
        .on_mount(move |_: &mut Studio, tx| {
            tx.focus(&mounted, false);
            tx.scroll_into_view(mounted.clone());
        })
        .on_edit_opt(move |s: &mut Studio| {
            if !session(s, &editing) {
                return None;
            }
            s.forge.controls.entry.as_mut().map(|(_, edit)| edit)
        })
        .on_focus_change(move |s: &mut Studio, focused, tx| {
            if !focused && session(s, &blur) {
                retire(s);
                tx.instant();
            }
        })
        .on_key_preview(move |s: &mut Studio, ev, tx| {
            if ev.key != Key::Escape || !session(s, &cancel) {
                return false;
            }
            retire(s);
            dock::focus(s, tx, exact_key(address.row.slot));
            true
        })
        .on_submit(move |s: &mut Studio, tx| {
            if tx.key_repeat() || !session(s, &submit) {
                return;
            }
            let Some((_, edit)) = &s.forge.controls.entry else {
                return;
            };
            let Some(value) = parse(&submit, &edit.text) else {
                s.notice = INVALID.into();
                tx.focus(&key, false);
                tx.instant();
                return;
            };
            // Release the normal unfinished-control guard only for this
            // session. Recheck the original tick and both revisions on apply.
            retire(s);
            address.apply(s, tx, Change::Write(value), "exact");
            tx.instant();
        });
    row().items_center().gap(8.).child(field).child(
        text("−1 to +1 or ±100% · Enter writes · Esc cancels")
            .font(CAPTION)
            .color(t.secondary),
    )
}

pub(super) fn strip(
    s: &Studio,
    address: Address,
    points: &[Point],
    manual: Option<f64>,
    reason: Option<&str>,
    dock: &Dock,
) -> El {
    let model = project(address, points, manual, reason);
    let t = address.row.t;
    let active = model.enabled && !model.read_only && !model.stale;
    if active
        && let Some(begin) = s.forge.editor.as_ref().and_then(|e| e.depth_entry.as_ref())
        && begin.param_id == model.param_id
        && begin.playhead_tick == model.playhead_tick
        && begin.doc_revision == model.doc_revision
        && begin.revision == model.revision
        && session(s, begin)
        && let Some((_, edit)) = &s.forge.controls.entry
    {
        return input(address, begin, edit);
    }
    let (state, value) = match model.playhead {
        PlayheadValue::Manual { value } => ("Manual", value),
        PlayheadValue::Interpolated { value } => ("Interpolated", value),
        PlayheadValue::OnPoint { value, .. } => ("Point", value),
        PlayheadValue::Empty => ("Empty", 0.),
    };
    let mut line = row().items_center().gap(4.).child(
        text(state)
            .w(98.)
            .font(CAPTION)
            .color(t.secondary)
            .label(format!(
                "{} · {state} · {}",
                model.label,
                format_value(model.kind, value)
            )),
    );
    let tick = model.playhead_tick;
    let prev = model.points.iter().rev().find(|p| p.0 < tick).map(|p| p.0);
    let next = model.points.iter().find(|p| p.0 > tick).map(|p| p.0);
    let nearest = model
        .points
        .iter()
        .min_by_key(|p| p.0.abs_diff(tick))
        .map(|p| p.0);
    let step = s.drag_step() as u64;
    let grid = (tick + step / 2) / step * step;
    let snap = format!("Snap {}", s.drag_step_name());
    for (id, name, width, dest) in [
        ("prev", "Prev", 48., prev),
        ("next", "Next", 48., next),
        ("nearest", "Nearest", 68., nearest),
        ("snap", snap.as_str(), 86., Some(grid)),
    ] {
        let key = format!("{}-{id}", model.key);
        let dest = dest.filter(|&d| active && d != tick && d <= 1_000_000_000);
        let face = fx::button(t, &key, name, width, false, dest.is_some(), |_| {});
        line = line.child(if let Some(dest) = dest {
            let can_repeat = match id {
                "prev" => points.first().is_some_and(|p| (p.tick as u64) < dest),
                "next" => points.last().is_some_and(|p| p.tick as u64 > dest),
                _ => false,
            };
            let focus = if can_repeat {
                key.clone()
            } else {
                exact_key(address.row.slot)
            };
            let help = format!("{} · {name} · seek to tick {dest}", model.label);
            dock.button(face.label(help.clone()).help(help), key, move |s, tx| {
                if !tx.key_repeat()
                    && address.current(s)
                    && (id != "snap" || s.drag_step() as u64 == step)
                {
                    s.seek(dest as i64);
                    if s.notice.is_empty() {
                        dock::focus(s, tx, &focus);
                        tx.scroll_into_view(focus.clone());
                    }
                }
            })
        } else {
            face
        });
    }
    let key = exact_key(address.row.slot);
    let face = fx::button(t, &key, "Exact", 60., false, active, |_| {})
        .label(format!("Enter exact {} at tick {tick}", model.label))
        .help(reason.unwrap_or("Type signed plain depth or a percentage with %"));
    let seed = evaluate(points, address.tick).or(manual);
    line.child(if active {
        dock.button(face, key, move |s, tx| {
            if tx.key_repeat() || !address.current(s) || s.forge.controls.entry.is_some() {
                return;
            }
            let Some(desc) = model.param_id.strip_prefix("forge.").and_then(V1::get) else {
                return;
            };
            let Some(editor) = &mut s.forge.editor else {
                return;
            };
            let mut edit = rune::TextEdit::default();
            edit.replace_text(&seed.unwrap_or_default().to_string());
            edit.anchor = 0;
            edit.focus = edit.text.len();
            editor.depth_entry = Some(Arc::new(model.clone()));
            s.forge.controls.entry = Some((desc.key, edit));
            tx.instant();
        })
    } else {
        face
    })
}

#[cfg(test)]
#[test]
fn exact_depth_preserves_shape_and_navigation_never_edits_the_lane() -> anyhow::Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = crate::Controller::create(&dir.path().join("Precision.rizz"))?;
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
    score.ctl.edit_matrix_depth(
        target,
        1,
        vec![
            Point {
                tick: 0,
                value: 0.25,
                shape: Shape::Step,
            },
            Point {
                tick: 960,
                value: 0.5,
                shape: Shape::Linear,
            },
        ],
    )?;
    score.reindex();
    let mut s = Studio::new(score);
    crate::forge::open_first_editor_matrix(&mut s);
    let mut rt = rune::Runtime::new(
        s,
        |s: &Studio, _: &mut rune::Cx<Studio>| crate::forge::view(s, 560., 720.),
        (560., 720.),
        rune::Env::new(true, 1.),
    );
    let key = |rt: &mut rune::Runtime<Studio>, key| {
        let ev = rune::KeyEvent::from(key);
        rt.key(ev.clone());
        rt.key_up(ev);
        rt.frame(0.016);
    };
    let enter = |rt: &mut rune::Runtime<Studio>, value: &str| {
        rt.click("forge-deep-matrix.1.depth");
        rt.frame(0.016);
        assert!(rt.find("forge-depth-1-entry").is_some());
        key(rt, Key::Text(value.into()));
    };
    rt.frame(0.016);
    let original = rt.state.song.doc().clone();
    let revision = rt.state.song.ctl.document_revision();
    enter(&mut rt, "-100.0000001%");
    key(&mut rt, Key::Enter);
    assert!(rt.state.forge.controls.entry.is_some());
    key(&mut rt, Key::Escape);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));

    enter(&mut rt, "-62.5%");
    key(&mut rt, Key::Enter);
    let accepted = rt.state.song.doc().clone();
    let lanes = Lanes::read(accepted.track(track).unwrap()).unwrap();
    assert_eq!(
        lanes.lanes[0].points[0],
        Point {
            tick: 0,
            value: -0.625,
            shape: Shape::Step
        }
    );
    assert_eq!(rt.state.song.ctl.document_revision(), revision + 1);
    assert!(rt.state.forge.editor.as_ref().unwrap().current(&rt.state));

    // A seek while the old field is mounted cannot retarget its submit.
    enter(&mut rt, "+0.125");
    rt.state.position = 350;
    key(&mut rt, Key::Enter);
    assert!(Arc::ptr_eq(&accepted, rt.state.song.doc()));
    // Use real null-audio telemetry, not a second editor playhead.
    for (id, tick) in [("snap", 240), ("nearest", 0), ("next", 960), ("prev", 0)] {
        rt.click(&format!("forge-depth-1-{id}"));
        let end = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while rt.state.song.ctl.telemetry().position_ticks != tick {
            assert!(
                std::time::Instant::now() < end,
                "{id} failed to seek to {tick}"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        rt.update(|s, tx| {
            s.position = tick;
            tx.instant();
        });
        rt.frame(0.016);
    }
    assert_eq!(rt.state.song.ctl.document_revision(), revision + 1);
    enter(&mut rt, "+0.125");
    key(&mut rt, Key::Enter);
    let lanes = Lanes::read(rt.state.song.doc().track(track).unwrap()).unwrap();
    assert_eq!(lanes.lanes[0].points[0].value, 0.125);
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&accepted, rt.state.song.doc()));
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    Ok(())
}

#[cfg(test)]
#[test]
fn focused_exact_depth_text_ignores_paging_without_committing_or_replacing_draft()
-> anyhow::Result<()> {
    for docked in [false, true] {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = crate::Controller::create(&dir.path().join("PrecisionPaging.rizz"))?;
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
        score.ctl.edit_matrix_depth(
            target,
            1,
            vec![
                Point {
                    tick: 0,
                    value: 0.25,
                    shape: Shape::Step,
                },
                Point {
                    tick: 960,
                    value: 0.5,
                    shape: Shape::Linear,
                },
            ],
        )?;
        score.reindex();
        let mut s = Studio::new(score);
        crate::forge::open_first_editor_matrix(&mut s);
        if docked {
            s.switch(crate::Page::Arrange);
            s.layout.bottom_tab = crate::layout::BottomTab::Devices;
            s.layout.bottom_open = true;
        }
        let mut rt = rune::Runtime::new(
            s,
            |s: &Studio, _: &mut rune::Cx<Studio>| crate::forge::view(s, 560., 720.),
            (560., 720.),
            rune::Env::new(true, 1.),
        );
        rt.frame(0.016);
        rt.click("forge-deep-matrix.1.depth");
        rt.frame(0.016);
        assert_eq!(rt.presented_focus_key(), Some("forge-depth-1-entry"));
        let ev = rune::KeyEvent::from(Key::Text("-37.5%".into()));
        rt.key(ev.clone());
        rt.key_up(ev);
        rt.frame(0.016);
        assert_eq!(
            rt.state
                .forge
                .controls
                .entry
                .as_ref()
                .map(|(_, edit)| edit.text.as_str()),
            Some("-37.5%")
        );

        let before = rt.state.song.doc().clone();
        let document_revision = rt.state.song.ctl.document_revision();
        let undo = rt.state.song.ctl.undo_stack().undo_len();
        let redo = rt.state.song.ctl.undo_stack().redo_len();
        let editor = rt.state.forge.editor.as_ref().unwrap();
        let draft_patch = editor.draft.patch().clone();
        let draft_revision = editor.draft.edit_revision();
        let entry_model = editor.depth_entry.clone().unwrap();

        for page in [Key::PageDown, Key::PageUp] {
            let ev = rune::KeyEvent::from(page);
            rt.key(ev.clone());
            rt.key_up(ev);
            rt.frame(0.016);
            assert_eq!(rt.presented_focus_key(), Some("forge-depth-1-entry"));
            assert_eq!(
                rt.state
                    .forge
                    .controls
                    .entry
                    .as_ref()
                    .map(|(_, edit)| edit.text.as_str()),
                Some("-37.5%")
            );
            let editor = rt.state.forge.editor.as_ref().unwrap();
            assert!(
                Arc::ptr_eq(&entry_model, editor.depth_entry.as_ref().unwrap()),
                "paging must not retire or replace the exact-depth session"
            );
            assert_eq!(editor.draft.edit_revision(), draft_revision);
            assert_eq!(editor.draft.patch(), &draft_patch);
            assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
            assert_eq!(rt.state.song.ctl.document_revision(), document_revision);
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), undo);
            assert_eq!(rt.state.song.ctl.undo_stack().redo_len(), redo);
        }

        let ev = rune::KeyEvent::from(Key::Escape);
        rt.key(ev.clone());
        rt.key_up(ev);
        rt.frame(0.016);
        assert!(rt.state.forge.controls.entry.is_none());
        assert!(
            rt.state
                .forge
                .editor
                .as_ref()
                .unwrap()
                .depth_entry
                .is_none()
        );
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    }
    Ok(())
}
