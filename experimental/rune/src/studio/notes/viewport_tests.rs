//! QA-ROLL-56: exercise the mounted roll and its input handlers at small sizes.
use super::tests::{cell_key, expected_title, key, studio_runtime_sized};
use super::{Studio, pitch, toolbar_model, visible_rows};
use rune::{Mods, Runtime, WheelEvent};
use std::collections::BTreeSet;
use std::sync::Arc;

#[test]
fn clipped_holds_exclude_attack_release_and_offscreen_cells() {
    use super::sustain_columns;
    assert!(sustain_columns(-240, 240, 240, 16).is_empty());
    assert!(sustain_columns(3840, 480, 240, 16).is_empty());
    assert_eq!(sustain_columns(-1, 2, 240, 16), 0..1);
    assert_eq!(sustain_columns(-3800, 8000, 240, 16), 0..16);
    assert_eq!(sustain_columns(240, 480, 240, 16), 2..3);
    assert_eq!(sustain_columns(239, 242, 240, 16), 1..3);
    assert_eq!(sustain_columns(3520, 800, 240, 16), 15..16);
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn anchored_zoom_retains_triplet_cell_and_clamps_short_clip_edges() {
    let mut vp = super::Viewport {
        clip: rizz_core::ClipId::new(),
        bar: 0,
        inset: 0,
        zoom: 2,
        low: 60,
    };
    // Three-bar pattern rendered at nominal 4 bars, eight-beat result.
    // The last quarter of a triplet grid must not anchor into a fourth bar.
    vp.anchor_zoom(4, 3, 320, 0.75);
    vp = vp.clamped(3, 24);
    assert_eq!(vp.start(), 2880);
    vp.zoom = 4;
    vp.anchor_zoom(2, 3, 320, 0.75);
    assert_eq!(vp.clamped(3, 24).start(), 0);
    vp.zoom = 1;
    vp.anchor_zoom(4, 3, 320, 1.);
    assert_eq!(vp.clamped(3, 24).start(), 7680);
}

fn one_bar_view() -> anyhow::Result<Runtime<Studio>> {
    let mut rt = studio_runtime_sized(740., 220.)?;
    rt.frame(0.);
    // The opening clip has four bars; zoom to one so that both edges and
    // two interior positions are distinguishable without editing the clip.
    for _ in 0..2 {
        rt.click("notes-zoom-in");
        rt.frame(0.016);
    }
    let vp = rt.state.notes.window.unwrap();
    assert_eq!((vp.bar, vp.zoom, vp.low), (0, 1, 60));
    Ok(rt)
}

fn wheel(rt: &mut Runtime<Studio>, event: WheelEvent, bar: i64, low: u8) {
    let (x, y) = rt.find("notes-grid").expect("grid");
    rt.wheel_event(event.at(x, y));
    rt.frame(0.016);
    let vp = rt.state.notes.window.unwrap();
    assert_eq!((vp.bar, vp.zoom, vp.low), (bar, 1, low), "{event:?}");
}

#[test]
fn hwheel_and_shift_wheel_step_one_bar_and_clamp_at_both_edges() -> anyhow::Result<()> {
    let mut rt = one_bar_view()?;
    let before = rt.state.song.doc().clone();
    let shift = Mods {
        shift: true,
        ..Default::default()
    };
    // Raw ticks are vertical only. Windows HWHEEL right sends negative
    // content dx and zero ticks; Shift+down retains -1 even after re-routing.
    for forward in [
        WheelEvent::new(-100., 0.).ticks(Some(0.)),
        WheelEvent::new(-100., 0.)
            .mods(shift)
            .ticks(Some(-1.))
            .unrouted_dy(Some(-100.)),
        WheelEvent::new(0., -100.).mods(shift).ticks(Some(-1.)),
    ] {
        let forward = forward.notch(true);
        let back = WheelEvent::new(-forward.dx, -forward.dy)
            .mods(forward.mods)
            .ticks(forward.ticks.map(|t| -t))
            .unrouted_dy(forward.unrouted_dy.map(|d| -d))
            .notch(true);
        for bar in [1, 2, 3, 3] {
            wheel(&mut rt, forward, bar, 60);
        }
        for bar in [2, 1, 0, 0] {
            wheel(&mut rt, back, bar, 60);
        }
    }
    // Plain wheel still moves by pitch, independent of the point magnitude.
    wheel(
        &mut rt,
        WheelEvent::new(0., 100.).ticks(Some(1.)).notch(true),
        0,
        61,
    );
    wheel(
        &mut rt,
        WheelEvent::new(0., -100.).ticks(Some(-1.)).notch(true),
        0,
        60,
    );
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[test]
fn precise_wheel_accumulates_by_bar_width_independently_of_notches() -> anyhow::Result<()> {
    let mut rt = one_bar_view()?;
    // 740pt roll, 68pt key column and 16pt right margin: 656pt/bar.
    let half = WheelEvent::new(-328., 0.).precise(true);
    wheel(&mut rt, half, 0, 60);
    // Rune classifies a whole line within 500ms of a precise event as
    // another sample of the same swipe. Start a distinct wheel run.
    rt.frame(0.6);
    wheel(
        &mut rt,
        WheelEvent::new(100., 0.).ticks(Some(0.)).notch(true),
        0,
        60,
    );
    wheel(&mut rt, half, 1, 60);
    let shift = Mods {
        shift: true,
        ..Default::default()
    };
    let back = WheelEvent::new(0., 328.).mods(shift).precise(true);
    wheel(&mut rt, back, 1, 60);
    wheel(&mut rt, back, 0, 60);
    Ok(())
}

#[test]
fn compact_viewport_reaches_all_128_pitches() -> anyhow::Result<()> {
    for (h, rows, ceiling, presses) in [(620., 36, 92, 3), (300., 24, 104, 4), (133., 12, 116, 5)] {
        let mut rt = studio_runtime_sized(740., h)?;
        rt.frame(0.);
        assert_eq!(rt.state.notes.tiers.get().rows, rows);
        for _ in 0..presses {
            rt.click("notes-up");
            rt.frame(0.016);
        }
        assert_eq!(rt.state.notes.window.unwrap().low, ceiling);
        assert!(rt.find(&cell_key(&rt.state, 127, 0)).is_some());
        assert!(toolbar_model(&rt.state).contains(&("notes-up".to_owned(), false)));
        let (x, y) = rt.find("notes-grid").unwrap();
        for (ticks, expected) in [(-1., ceiling - 1), (1., ceiling), (1., ceiling)] {
            rt.wheel_event(
                WheelEvent::new(0., ticks * 100.)
                    .ticks(Some(ticks))
                    .notch(true)
                    .at(x, y),
            );
            rt.frame(0.016);
            assert_eq!(rt.state.notes.window.unwrap().low, expected);
        }
    }
    Ok(())
}

#[test]
fn pitch_zoom_keeps_the_anchor_and_time_window_and_reaches_127() -> anyhow::Result<()> {
    let mut rt = studio_runtime_sized(1300., 620.)?;
    rt.frame(0.);
    let before = rt.state.song.doc().clone();
    rt.click(&cell_key(&rt.state, 64, 240));
    rt.frame(0.016);
    for rows in [24, 12] {
        rt.click("notes-pitch-in");
        rt.frame(0.016);
        assert_eq!(visible_rows(&rt.state), rows);
        assert!(rt.find(&cell_key(&rt.state, 64, 240)).is_some());
    }
    assert!(toolbar_model(&rt.state).contains(&("notes-pitch-in".into(), false)));
    let (x, y) = rt.find(&cell_key(&rt.state, 64, 240)).unwrap();
    let alt = Mods {
        alt: true,
        ..Default::default()
    };
    rt.wheel_event(WheelEvent::new(0., -120.).at(x, y).mods(alt));
    rt.frame(0.016);
    assert_eq!(visible_rows(&rt.state), 24);
    let vp = rt.state.notes.window.unwrap();
    assert_eq!((vp.bar, vp.zoom), (0, 4));
    let (_, after_y) = rt.find(&cell_key(&rt.state, 64, 240)).unwrap();
    let height = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("notes-grid"))
        .unwrap()
        .rect[3];
    assert!((after_y - y).abs() <= height / 48. + 1.);
    for _ in 0..5 {
        rt.click("notes-up");
        rt.frame(0.016);
    }
    for rows in [36, 48] {
        rt.click("notes-pitch-out");
        rt.frame(0.016);
        assert_eq!(visible_rows(&rt.state), rows);
        assert!(rt.find(&cell_key(&rt.state, 127, 0)).is_some());
    }
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[test]
fn pitch_labels_use_octaves_until_rows_fit_a_full_line() -> anyhow::Result<()> {
    for (w, h, expected) in [
        (640., 133., 1),
        (740., 230., 2),
        (1300., 800., 3),
        (1300., 920., 36),
    ] {
        let mut rt = studio_runtime_sized(w, h)?;
        rt.frame(0.);
        // Count only piano keys, then check their text and vertical spacing.
        let mut labels: Vec<_> = rt
            .elements()
            .into_iter()
            .filter(|e| {
                !e.exiting
                    && e.key
                        .as_deref()
                        .is_some_and(|k| k.starts_with("roll-row-label-"))
            })
            .collect();
        assert_eq!(labels.len(), expected, "{w}x{h}");
        for label in &labels {
            let midi = label
                .key
                .as_deref()
                .unwrap()
                .strip_prefix("roll-row-label-")
                .unwrap()
                .parse::<u8>()?;
            assert!((60..96).contains(&midi));
            assert_eq!(label.text.as_ref(), Some(&pitch(midi)));
        }
        if expected < 36 {
            assert!(
                labels
                    .iter()
                    .all(|e| matches!(e.text.as_deref(), Some("C4" | "C5" | "C6")))
            );
        }
        labels.sort_by(|a, b| a.rect[1].total_cmp(&b.rect[1]));
        for pair in labels.windows(2) {
            assert!(pair[0].rect[1] + pair[0].rect[3] <= pair[1].rect[1] + 0.01);
        }
    }
    Ok(())
}

#[test]
fn roll_disclosures_keep_the_grid_stable_until_edits_expand() -> anyhow::Result<()> {
    use super::{BAR_OPTIONS, EDIT_MODE, GRID_OPTIONS, STEP_MODE, batch, current};

    let mut rt = studio_runtime_sized(1440., 620.)?;
    rt.frame(0.);
    let before = rt.state.song.doc().clone();
    let rect = |rt: &Runtime<Studio>, id: &str| {
        rt.elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(id))
            .unwrap_or_else(|| panic!("missing {id}"))
            .rect
    };
    let buttons = |rt: &Runtime<Studio>| {
        let elements = rt.elements();
        let live = elements.iter().filter(|e| !e.exiting);
        assert_eq!(live.clone().filter(|e| e.focusable).count(), 2);
        let mut mounted: Vec<_> = live
            .filter(|e| e.role == "button")
            .map(|e| e.key.clone().unwrap())
            .collect();
        let mut model: Vec<_> = toolbar_model(&rt.state).into_iter().map(|i| i.0).collect();
        mounted.sort();
        model.sort();
        assert_eq!(mounted, model);
        mounted
    };
    let initial = buttons(&rt);
    assert!(initial.len() <= 30);
    for id in [BAR_OPTIONS, GRID_OPTIONS, STEP_MODE] {
        assert!(initial.iter().any(|key| key == id));
    }
    for id in [
        EDIT_MODE,
        "notes-step-insert",
        "notes-grid-240",
        "notes-new-bars-4",
    ] {
        assert!(!initial.iter().any(|key| key == id));
    }
    let grid = rect(&rt, "notes-grid");
    let lane = rect(&rt, "notes-velocity-lane");
    rt.click(&cell_key(&rt.state, 64, 240));
    rt.frame(0.016);
    let selected = buttons(&rt);
    assert!(!selected.iter().any(|k| k == "notes-edit-1"));
    assert_eq!(rect(&rt, "notes-grid"), grid);
    let toggle = rect(&rt, EDIT_MODE);
    rt.click(EDIT_MODE);
    rt.frame(0.016);
    let expanded = buttons(&rt);
    assert!(expanded.len() >= selected.len() + 14);
    assert!(expanded.iter().any(|k| k == "notes-edit-1"));
    assert_eq!(rect(&rt, EDIT_MODE), toggle);
    assert!((grid[3] - rect(&rt, "notes-grid")[3] - 36.).abs() < 1.);
    let row = rect(&rt, "notes-edit-1");
    let brush = rect(&rt, "notes-velocity-lane");
    assert!(brush[1] + brush[3] <= row[1] && row[1] + row[3] <= toggle[1]);
    rt.click(EDIT_MODE);
    rt.frame(0.016);
    assert_eq!(buttons(&rt), selected);
    assert_eq!(rect(&rt, "notes-grid"), grid);
    assert_eq!(rect(&rt, "notes-velocity-lane"), lane);
    assert_eq!(batch::indices(&rt.state, current(&rt.state).unwrap()), [0]);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[test]
fn roll_disclosures_step_preview_is_optional_and_retains_keyboard_pickup() -> anyhow::Result<()> {
    use super::{EDIT_MODE, STEP_MODE, current, selected_note_index};
    use rune::Key;

    let mut rt = studio_runtime_sized(1024., 425.)?;
    rt.window_focus(true);
    rt.frame(0.);
    rt.frame(0.016);
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let grid = rt.presented("notes-grid").unwrap().0;
    rt.update(|_, tx| tx.focus("notes-grid", true));
    rt.frame(0.016);
    key(&mut rt, Key::Home);
    key(&mut rt, Key::Text("p".into()));
    assert_eq!(rt.state.notes.step_key, Some(64));
    assert_eq!(rt.state.notes.new_velocity, Some(87));
    let check = |rt: &Runtime<Studio>, open| {
        for id in ["notes-step-insert", "notes-step-cursor", "notes-step-ghost"] {
            let live = rt
                .elements()
                .iter()
                .any(|e| !e.exiting && e.key.as_deref() == Some(id));
            assert_eq!(live, open, "{id}");
        }
        assert_eq!(rt.presented("notes-grid").unwrap().0, grid);
        assert_eq!(
            selected_note_index(&rt.state, current(&rt.state).unwrap()),
            Some(0)
        );
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    };
    check(&rt, false);
    rt.click(STEP_MODE);
    rt.frame(0.016);
    rt.settle_all();
    rt.frame(0.016);
    check(&rt, true);
    assert_eq!(rt.presented_focus_key(), Some("notes-toolbar"));
    key(&mut rt, Key::Enter);
    check(&rt, false);
    key(&mut rt, Key::Right);
    assert_eq!(rt.state.notes.toolbar_cursor.as_deref(), Some(EDIT_MODE));
    key(&mut rt, Key::Left);
    key(&mut rt, Key::Enter);
    check(&rt, true);
    key(&mut rt, Key::Down);
    assert_eq!(rt.presented_focus_key(), Some("notes-grid"));
    Ok(())
}

#[test]
fn roll_disclosures_short_dock_paints_velocity_without_expanding_tools() -> anyhow::Result<()> {
    use super::{Controller, current, selected_note_index};

    let mut rt = studio_runtime_sized(640., 230.)?;
    rt.window_focus(true);
    rt.frame(0.);
    rt.update(|_, tx| tx.focus("notes-grid", true));
    rt.frame(0.016);
    key(&mut rt, rune::Key::Home);
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let mut expected = Controller::midi_grid(current(&rt.state).unwrap())?.notes;
    assert_eq!((expected[0].start, expected[0].velocity), (240, 87));
    let [left, top, width, height] = rt.presented("notes-velocity-lane").unwrap().0;
    let x = left + width * 1.5 / 64.;
    rt.pointer_down(x, top + height * 0.25);
    rt.frame(0.016);
    rt.pointer_move(x, top + height * 0.75);
    rt.frame(0.016);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    rt.pointer_up(x, top + height * 0.75);
    rt.frame(0.016);
    expected[0].velocity = 32;
    let clip = current(&rt.state).unwrap();
    assert_eq!(Controller::midi_grid(clip)?.notes, expected);
    assert_eq!(selected_note_index(&rt.state, clip), Some(0));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    assert!(!rt.state.notes.edits_open);
    Ok(())
}

#[test]
fn toolbar_model_matches_rendered_tree_at_every_tier() -> anyhow::Result<()> {
    for (w, h) in [
        (1280., 620.),
        (1279., 620.),
        (1920., 1080.),
        (1100., 620.),
        (1000., 620.),
        (740., 520.),
        (1100., 330.),
        (850., 330.),
        (740., 330.),
        (1100., 220.),
        (640., 133.),
    ] {
        let mut rt = studio_runtime_sized(w, h)?;
        rt.frame(0.);
        // Exercise Snap and the selection-only controls in the model too.
        rt.click(&cell_key(&rt.state, 64, 240));
        rt.frame(0.016);
        let model: BTreeSet<_> = toolbar_model(&rt.state)
            .into_iter()
            .map(|(k, _)| k)
            .collect();
        let tree: BTreeSet<_> = rt
            .elements()
            .into_iter()
            .filter(|e| !e.exiting && e.role == "button")
            .filter_map(|e| e.key)
            .collect();
        assert_eq!(model, tree, "{w}x{h}");
        assert!(tree.contains("notes-snap-100"));
        assert_eq!(tree.contains("notes-import"), w >= 850.);
        assert_eq!(tree.contains("notes-export"), w >= 850.);
        assert_eq!(tree.contains("notes-scale"), w >= 1280.);
        assert_eq!(tree.contains("notes-scale-root"), w >= 1280.);

        // A formerly active Import must not strand the cursor after shrinking.
        rt.update(|s, tx| {
            s.notes.toolbar_cursor = Some("notes-import".to_owned());
            tx.focus("notes-toolbar", true);
        });
        rt.frame(0.016);
        key(&mut rt, rune::Key::Right);
        assert_eq!(
            rt.state.notes.toolbar_cursor.as_deref(),
            Some(if w < 850. {
                super::BAR_OPTIONS
            } else {
                "notes-export"
            })
        );
        key(&mut rt, rune::Key::Home);
        assert_eq!(
            rt.state.notes.toolbar_cursor.as_deref(),
            Some(if w < 850. {
                "notes-new"
            } else {
                "notes-import"
            })
        );
    }
    Ok(())
}

#[test]
fn slim_layout_geometry_has_no_collisions() -> anyhow::Result<()> {
    for (w, h, has_lane) in [
        (740., 520., true),
        (860., 330., true),
        (740., 330., true),
        (640., 230., true),
        (640., 133., false),
    ] {
        let mut rt = studio_runtime_sized(w, h)?;
        rt.frame(0.);
        rt.click(&cell_key(&rt.state, 64, 240));
        rt.frame(0.016);
        let elements = rt.elements();
        let rect = |key: &str| {
            elements
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                .map(|e| e.rect)
        };
        let headline = elements
            .iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some("notes-compact-count"))
            .unwrap_or_else(|| panic!("{w}x{h}: missing compact track title"));
        let expected = expected_title(&rt.state, true);
        assert_eq!(headline.text.as_deref(), Some(expected.as_str()), "{w}x{h}");
        let [x, _, width, height] = headline.rect;
        let next_clip = rect("notes-clip-next").unwrap();
        assert!(width > 0. && height > 0., "{w}x{h}: empty title");
        assert!(
            next_clip[0] + next_clip[2] <= x,
            "{w}x{h}: clip navigation overlaps title"
        );
        assert!(
            x + width <= rect("notes-snap-50").unwrap()[0],
            "{w}x{h}: title overlaps Snap"
        );
        let snap = rect("notes-snap-100").unwrap();
        let next = if w < 850. {
            "notes-new"
        } else {
            "notes-import"
        };
        assert!(snap[0] + snap[2] <= rect(next).unwrap()[0]);

        let grid = rect("notes-grid").unwrap();
        let nav = rect("notes-up").unwrap();
        let ruler = elements
            .iter()
            .find(|e| !e.exiting && e.text.as_deref() == Some("1.1"));
        if h >= 230. {
            let label = ruler.expect("beat ruler").rect;
            assert!(nav[1] + nav[3] <= label[1] && label[1] + label[3] <= grid[1]);
        } else {
            assert!(ruler.is_none());
            assert!(nav[1] + nav[3] <= grid[1]);
        }
        let lane = rect("notes-velocity-lane");
        assert_eq!(lane.is_some(), has_lane, "{w}x{h}");
        let strip_top = rect("notes-new-velocity-1").map_or(h, |r| r[1]);
        assert!(grid[1] + grid[3] <= lane.map_or(strip_top, |r| r[1]));
        if let Some(lane) = lane {
            assert!(lane[1] + lane[3] < strip_top);
        }
    }
    Ok(())
}
