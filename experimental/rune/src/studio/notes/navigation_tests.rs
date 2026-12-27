// WI-EDGE-56: explicit previous/next navigation in the note editor.
use super::*;

const PREV: &str = "notes-clip-prev";
const NEXT: &str = "notes-clip-next";

fn history(s: &Studio) -> (usize, usize) {
    let stack = s.song.ctl.undo_stack();
    (stack.undo_len(), stack.redo_len())
}

fn check_title_band(w: f32, h: f32, compact: bool) -> anyhow::Result<()> {
    let mut rt = studio_runtime_sized(w, h)?;
    rt.frame(0.);
    // Show the selection controls too, when the title has the least room.
    rt.click(&cell_key(&rt.state, 64, 240));
    rt.frame(0.016);
    let elements = rt.elements();
    let expected = expected_title(&rt.state, compact);
    let title = elements
        .iter()
        .find(|e| !e.exiting && e.text.as_deref() == Some(expected.as_str()))
        .unwrap_or_else(|| panic!("{w}x{h}: missing track title {expected:?}"))
        .rect;
    assert!(title[2] > 0., "{w}x{h}: title still has room");
    for id in [PREV, NEXT] {
        let button = elements
            .iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(id))
            .unwrap_or_else(|| panic!("{w}x{h}: missing {id}"));
        assert_eq!(button.role, "button");
        assert!(!button.focusable && !button.disabled, "{w}x{h}: {id}");
        let [x, y, bw, bh] = button.rect;
        assert!(bw > 0. && bh > 0. && x >= 0. && y >= 0. && x + bw <= w && y + bh <= h);
        let clear = |[a, b, width, height]: [f32; 4]| {
            x + bw <= a || a + width <= x || y + bh <= b || b + height <= y
        };
        assert!(clear(title), "{w}x{h}: {id} overlaps the title");
        for other in elements
            .iter()
            .filter(|e| !e.exiting && e.role == "button" && e.key.as_deref() != Some(id))
        {
            assert!(clear(other.rect), "{w}x{h}: {id} overlaps {:?}", other.key);
        }
    }
    Ok(())
}

#[test]
fn clip_navigation_moves_between_editable_clips_retaining_the_musical_cursor() -> anyhow::Result<()>
{
    let mut rt = step_runtime()?;
    rt.frame(0.);
    assert_eq!((rt.state.track, rt.state.clip), (0, 1));
    // Change both axes from the default view, then write two eighths.
    for id in [
        "notes-zoom-in",
        "notes-down",
        "notes-step-insert",
        "notes-step-insert",
    ] {
        rt.click(id);
        rt.frame(0.016);
    }
    let source = current(&rt.state).unwrap();
    assert_eq!(step_tick(&rt.state, source), 960);
    let window = viewport(&rt.state, source, &step_grid(&rt.state));
    assert_eq!((window.zoom, window.low), (2, 48));
    let depth = history(&rt.state);
    rt.click(NEXT);
    rt.frame(0.016);
    assert_eq!((rt.state.track, rt.state.clip), (0, 2));
    assert_eq!(history(&rt.state), depth);
    assert!(rt.state.notice.contains("Over the roofs"));
    assert!(rt.state.notice.contains("adjacent"), "{}", rt.state.notice);
    let dest = current(&rt.state).unwrap();
    let grid = step_grid(&rt.state);
    assert_eq!(step_tick(&rt.state, dest), 960);
    assert_eq!(
        viewport(&rt.state, dest, &grid),
        Viewport {
            clip: dest.id(),
            ..window
        }
    );

    // Over the roofs already has an attack at 960. Only a new note counts.
    let mut expected = grid.notes;
    expected.push(MidiNote {
        start: 960,
        duration: 480,
        key: 60,
        velocity: 96,
    });
    rt.click("notes-step-insert");
    rt.frame(0.016);
    assert_eq!(step_grid(&rt.state).notes, expected);
    assert_eq!(history(&rt.state), (depth.0 + 1, 0));

    rt.update(|s, tx| {
        s.notes.toolbar_cursor = Some(PREV.to_owned());
        tx.focus("notes-toolbar", true);
    });
    rt.frame(0.016);
    key(&mut rt, rune::Key::Enter);
    assert_eq!((rt.state.track, rt.state.clip), (0, 1));
    assert_eq!(history(&rt.state), (depth.0 + 1, 0));
    assert_eq!(step_tick(&rt.state, current(&rt.state).unwrap()), 1440);
    assert_eq!(rt.state.notes.window, Some(window));

    for (w, h, compact) in [(1100., 620., false), (860., 330., true), (640., 133., true)] {
        check_title_band(w, h, compact)?;
    }
    Ok(())
}

#[test]
fn exact_length_control_clears_velocity_and_remove_at_tier_edges() -> anyhow::Result<()> {
    for (w, visible) in [
        (849., false),
        (860., true),
        (1000., true),
        (1050., false),
        (1099., false),
        (1100., true),
        (1164., true),
        (1920., true),
    ] {
        let mut rt = studio_runtime_sized(w, 620.)?;
        rt.frame(0.);
        rt.click(&cell_key(&rt.state, 64, 240));
        rt.frame(0.016);
        rt.click(EDIT_MODE);
        rt.frame(0.016);
        let elements = rt.elements();
        let field = elements
            .iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some("notes-length"));
        assert_eq!(field.is_some(), visible, "{w}");
        assert_eq!(
            toolbar_model(&rt.state)
                .iter()
                .any(|(k, on)| k == "notes-length" && *on),
            visible
        );
        if let Some(field) = field {
            let [x, y, width, height] = field.rect;
            assert!(x >= 0. && x + width <= w && width > 0.);
            for other in elements
                .iter()
                .filter(|e| !e.exiting && e.role == "button" && e.key != field.key)
            {
                let [a, b, bw, bh] = other.rect;
                assert!(
                    x + width <= a || a + bw <= x || y + height <= b || b + bh <= y,
                    "{w}: {:?}",
                    other.key
                );
            }
        }
    }
    Ok(())
}

#[test]
fn step_back_retreats_and_stops_at_the_slipped_origin() -> anyhow::Result<()> {
    let mut rt = step_runtime()?;
    let id = current(&rt.state).unwrap().id();
    rt.state
        .song
        .ctl
        .trim_clip(id, rizz_core::edit::TrimEdge::End, -960)?;
    rt.state.song.ctl.slip_clip(id, 360)?;
    let doc = rt.state.song.doc().clone();
    let depth = history(&rt.state);
    rt.state.notes.step_cursor = Some((id, 1800));
    rt.state.notes.step_duration = Some(960);
    rt.state.notes.step_key = Some(59);
    rt.state.notes.new_velocity = Some(111);
    rt.frame(0.);
    rt.click("notes-step-back");
    rt.frame(0.016);
    assert_eq!(rt.state.notes.step_cursor, Some((id, 840)));
    rt.update(|s, tx| {
        s.notes.toolbar_cursor = Some("notes-step-back".into());
        tx.focus("notes-toolbar", true);
    });
    rt.frame(0.016);
    for _ in 0..2 {
        key(&mut rt, rune::Key::Enter);
        assert_eq!(rt.state.notes.step_cursor, Some((id, 360)));
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("notes-step-back") && e.disabled)
        );
        assert_eq!(history(&rt.state), depth);
        assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
    }
    rt.click("notes-step-insert");
    rt.frame(0.016);
    assert_eq!(
        step_grid(&rt.state).notes.last(),
        Some(&MidiNote {
            start: 360,
            duration: 960,
            key: 59,
            velocity: 111
        })
    );
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
    Ok(())
}

// Carry through Rune so the key handler invalidates the previous scene.
// Mutating rt.state directly leaves the previous clip's end cursor painted.
fn carry(rt: &mut rune::Runtime<Studio>) {
    let event = rune::KeyEvent {
        key: rune::Key::End,
        mods: rune::Mods {
            shift: true,
            ..Default::default()
        },
    };
    rt.key(event.clone());
    rt.key_up(event);
    rt.frame(0.016);
}

#[test]
fn chain_rest_jumps_sustains_in_all_voices_without_resnapping() -> anyhow::Result<()> {
    let rt = step_runtime()?;
    let mut grid = step_grid(&rt.state);
    let note = |key, start, duration| MidiNote {
        key,
        start,
        duration,
        velocity: 90,
    };
    grid.notes = vec![
        note(64, 1201, 239),
        note(60, 320, 730),
        note(55, 1900, 120),
        note(48, 0, 3840),
    ];
    let next =
        |end, length| navigation::free_step(&grid, 360..end, 360, 360, length, &[55, 60, 64], true);
    // The archived head sustains into 720. A full step at 1080 hits
    // the top voice; 1440 abuts its release. Half gate still overlaps.
    assert_eq!(next(1800, 360), Some(1440));
    assert_eq!(next(1620, 180), Some(1440));
    assert_eq!(next(1619, 180), None);
    assert_eq!(next(1201, 121), Some(1080));
    assert_eq!(
        navigation::free_step(&grid, 360..1800, 361, 360, 120, &[55, 60, 64], true),
        Some(1081)
    );
    assert_eq!(
        navigation::free_step(&grid, 360..1800, 360, 360, 120, &[119, 124, 128], true),
        None
    );
    let back =
        |at, length| navigation::free_step(&grid, 360..1800, at, 360, length, &[55, 60, 64], false);
    assert_eq!(back(1800, 360), Some(1440)); // Exclusive end is a legal origin.
    assert_eq!(back(1441, 120), Some(1081)); // Touches 1201 exactly.
    assert_eq!(back(1441, 121), None); // Earlier candidates all hit the middle voice.
    assert_eq!(back(1801, 120), None);
    Ok(())
}

#[test]
fn chain_rest_respects_slip_gate_and_carried_revision() -> anyhow::Result<()> {
    let mut rt = step_runtime()?;
    let clips = rt.state.song.doc().tracks()[0].clips();
    let (from, to) = (clips[1].id(), clips[2].id());
    rt.state
        .song
        .ctl
        .trim_clip(to, rizz_core::edit::TrimEdge::End, -480)?;
    rt.state.song.ctl.slip_clip(to, 360)?;
    rt.state.notes.step_cursor = Some((from, 15360));
    rt.state.notes.step_key = Some(59);
    rt.state.notes.stamp = Stamp::Major;
    rt.state.notes.gate = Gate::ThreeQuarter;
    rt.frame(0.);
    rt.update(|_, tx| tx.focus("notes-grid", true));
    rt.frame(0.016);
    carry(&mut rt);
    let before = rt.state.song.doc().clone();
    let depth = history(&rt.state);
    let position = rt.state.position;
    let revision = rt.state.song.ctl.document_revision();
    assert_eq!(rt.state.notes.carried, Some((to, 360, revision)));
    let press = |rt: &mut Runtime<Studio>| key(rt, rune::Key::Text("c".into()));
    press(&mut rt);
    // 840 is under the 66 sustain from 720. Start at 1320, leaving the
    // transport, clip selection and full-step rhythm intact.
    assert_eq!(
        rt.state.notes.step_cursor,
        Some((to, 1320)),
        "{}",
        rt.state.notice
    );
    assert_eq!(rt.state.notes.carried, Some((to, 1320, revision)));
    let back = |rt: &mut Runtime<Studio>| key(rt, rune::Key::Text("b".into()));
    back(&mut rt);
    assert_eq!(rt.state.notes.carried, Some((to, 360, revision)));
    back(&mut rt);
    assert!(rt.state.notice.contains("No earlier"));
    assert_eq!(rt.state.notes.step_cursor, Some((to, 360)));
    press(&mut rt);
    assert_eq!(rt.state.notes.carried, Some((to, 1320, revision)));
    assert_eq!(rt.state.position, position);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(history(&rt.state), depth);
    rt.state.song.ctl.set_loop(Some((0, 960)), true)?;
    assert!(rt.state.song.ctl.undo()?);
    rt.frame(0.016);
    back(&mut rt);
    assert!(rt.state.notice.contains("Project changed"));
    assert_eq!(rt.state.notes.step_cursor, Some((to, 1320)));
    press(&mut rt);
    assert!(
        rt.state.notice.contains("Project changed"),
        "{}",
        rt.state.notice
    );
    assert_eq!(rt.state.notes.step_cursor, Some((to, 1320)));
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[test]
fn step_rest_stops_at_a_slipped_cut_without_writing_or_losing_back() -> anyhow::Result<()> {
    let mut rt = step_runtime()?;
    let clip = current(&rt.state).unwrap().id();
    rt.state
        .song
        .ctl
        .trim_clip(clip, rizz_core::edit::TrimEdge::End, -480)?;
    rt.state.song.ctl.slip_clip(clip, 360)?;
    rt.state.notes.step_cursor = Some((clip, 15120));
    rt.state.notes.step_key = Some(79);
    rt.state.notes.new_velocity = Some(91);
    rt.state.notes.step_duration = Some(320);
    rt.state.notes.gate = Gate::Half;
    rt.frame(0.);
    let before = rt.state.song.doc().clone();
    let depth = history(&rt.state);
    rt.update(|_, tx| tx.focus("notes-grid", true));
    rt.frame(0.016);
    key(&mut rt, rune::Key::Text("n".into()));
    assert_eq!(step_tick(&rt.state, current(&rt.state).unwrap()), 15240);
    assert!(rt.state.notice.contains("Rest 120 ticks"));
    key(&mut rt, rune::Key::Text("n".into()));
    assert!(rt.state.notice.contains("At clip end"));
    rt.click("notes-step-back");
    rt.settle_all();
    assert_eq!(rt.state.notes.step_cursor, Some((clip, 15120)));
    assert_eq!(
        (rt.state.notes.step_key, rt.state.notes.new_velocity),
        (Some(79), Some(91))
    );
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(history(&rt.state), depth);
    Ok(())
}

#[test]
fn step_gate_dotted_and_triplet_carry_keep_snap_and_exact_advance() -> anyhow::Result<()> {
    let mut rt = step_runtime()?;
    let clips = rt.state.song.doc().tracks()[0].clips();
    let (from, to) = (clips[1].id(), clips[2].id());
    rt.state
        .song
        .ctl
        .trim_clip(to, rizz_core::edit::TrimEdge::End, -480)?;
    rt.state.song.ctl.slip_clip(to, 360)?;
    rt.state.notes.step_cursor = Some((from, 15360));
    rt.state.notes.step_key = Some(83);
    rt.state.notes.gate = Gate::ThreeQuarter;
    rt.frame(0.);
    let before = rt.state.song.doc().clone();
    rt.click("notes-step-dur-down");
    rt.settle_all();
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.key.as_deref() == Some("roll-advance-readout")
                && e.text.as_deref() == Some("1/16D · 270t"))
    );
    rt.update(|_, tx| tx.focus("notes-grid", true));
    rt.frame(0.016);
    carry(&mut rt);
    assert_eq!(rt.state.notes.step_cursor, Some((to, 360)));
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    let count = step_grid(&rt.state).notes.len();
    rt.click("notes-step-insert");
    rt.settle_all();
    rt.update(|s, tx| {
        s.notes.toolbar_cursor = Some("notes-step-dur-down".into());
        tx.focus("notes-toolbar", true);
    });
    rt.frame(0.016);
    key(&mut rt, rune::Key::Enter);
    assert_eq!(rt.state.notes.step_duration, Some(320));
    rt.click("notes-step-insert");
    rt.settle_all();
    let grid = step_grid(&rt.state);
    assert_eq!(grid.step, 240);
    assert_eq!(
        grid.notes[count..]
            .iter()
            .map(|n| (n.start, n.duration, n.key))
            .collect::<Vec<_>>(),
        [(360, 270, 83), (720, 240, 83)]
    );
    assert_eq!(rt.state.notes.step_cursor, Some((to, 1040)));
    rt.click("notes-step-back");
    rt.settle_all();
    assert_eq!(rt.state.notes.step_cursor, Some((to, 720)));
    assert!(rt.state.song.ctl.undo()?);
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[test]
fn duration_pickup_prefers_full_then_three_quarters_then_half() {
    let pair = |ticks| duration_pickup(ticks).map(|(advance, gate)| (advance, gate.fraction()));
    for ticks in [1440, 960, 720, 480, 360, 320, 240, 180, 160, 120] {
        assert_eq!(pair(ticks), Some((ticks, (1, 1))));
    }
    for (ticks, advance) in [(1080, 1440), (540, 720), (270, 360), (135, 180), (90, 120)] {
        assert_eq!(pair(ticks), Some((advance, (3, 4))));
    }
    for (ticks, advance) in [(80, 160), (60, 120)] {
        assert_eq!(pair(ticks), Some((advance, (1, 2))));
    }
    for ticks in [0, 59, 119, 121, 194, 1441, i64::MAX] {
        assert_eq!(pair(ticks), None);
    }
}

#[test]
fn duration_pickup_keeps_carried_chord_clear_at_a_slipped_head() -> anyhow::Result<()> {
    let mut rt = step_runtime()?;
    let clips = rt.state.song.doc().tracks()[0].clips();
    let (from, to) = (clips[1].id(), clips[2].id());
    let dest = clips[2].clone();
    let index = Controller::midi_grid(&dest)?.notes.len();
    rt.state.song.ctl.insert_note(&dest, 4800, 80, 540, 90)?;
    rt.state
        .song
        .ctl
        .trim_clip(to, rizz_core::edit::TrimEdge::End, -480)?;
    rt.state.song.ctl.slip_clip(to, 360)?;
    rt.state.notes.step_cursor = Some((from, 15360));
    rt.state.notes.step_key = Some(59);
    rt.state.notes.stamp = Stamp::Major;
    rt.state.notes.step_duration = Some(480);
    rt.state.notes.gate = Gate::Half;
    rt.frame(0.);
    rt.update(|_, tx| tx.focus("notes-grid", true));
    rt.frame(0.016);
    carry(&mut rt);
    let revision = rt.state.song.ctl.document_revision();
    let before = rt.state.song.doc().clone();
    let depth = history(&rt.state);
    assert_eq!(rt.state.notes.carried, Some((to, 360, revision)));
    // A 540 tick hold would overlap the 66 attack at 720.
    rt.update(|s, _| select(s, index));
    rt.frame(0.016);
    key(&mut rt, rune::Key::Text("q".into()));
    assert!(rt.state.notice.contains("occupied"), "{}", rt.state.notice);
    assert_eq!(rt.state.notes.step_duration, Some(480));
    assert_eq!(rt.state.notes.gate.fraction(), (1, 2));
    // Only 240 ticks of the first note play after slip. Its written 360
    // ticks release exactly at 720, and have a full dotted advance.
    rt.update(|s, _| select(s, 0));
    rt.frame(0.016);
    key(&mut rt, rune::Key::Text("q".into()));
    assert_eq!(rt.state.notes.step_duration, Some(360));
    assert_eq!(rt.state.notes.gate.fraction(), (1, 1));
    assert_eq!(rt.state.notes.carried, Some((to, 360, revision)));
    assert_eq!(history(&rt.state), depth);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    step_insert(&mut rt.state);
    assert_eq!(rt.state.notes.step_cursor, Some((to, 720)));
    let grid = step_grid(&rt.state);
    assert_eq!(grid.step, 240);
    assert_eq!(
        grid.notes[index + 1..]
            .iter()
            .map(|n| (n.start, n.duration, n.key))
            .collect::<Vec<_>>(),
        [(360, 360, 59), (360, 360, 63), (360, 360, 66)]
    );
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[test]
fn step_gate_carries_to_a_touching_upper_voice_and_keeps_full_spacing() -> anyhow::Result<()> {
    let mut rt = step_runtime()?;
    let clips = rt.state.song.doc().tracks()[0].clips();
    let (from, to) = (clips[1].id(), clips[2].id());
    rt.state
        .song
        .ctl
        .trim_clip(to, rizz_core::edit::TrimEdge::End, -480)?;
    rt.state.song.ctl.slip_clip(to, 360)?;
    rt.state.notes.step_cursor = Some((from, 15360));
    rt.state.notes.step_key = Some(59);
    rt.state.notes.new_velocity = Some(83);
    rt.state.notes.stamp = Stamp::Major;
    // Before carry only the root fits at the very top of this octave.
    rt.state.notes.pitch_rows = Some(12);
    rt.state.notes.window = Some(Viewport {
        clip: from,
        bar: 0,
        inset: 0,
        low: 48,
        zoom: 4,
    });
    rt.frame(0.);
    let before = rt.state.song.doc().clone();
    let depth = history(&rt.state);
    // Top voice 66 meets an attack at 720. With a full eighth it would
    // overlap; three quarters of that advance releases exactly at 720.
    rt.update(|_, tx| tx.focus("notes-grid", true));
    rt.frame(0.016);
    carry(&mut rt);
    assert!(rt.state.notice.contains("occupied"));
    rt.click("notes-step-gate");
    rt.frame(0.016);
    rt.update(|_, tx| tx.focus("notes-grid", true));
    rt.frame(0.016);
    carry(&mut rt);
    assert_eq!(rt.state.notes.step_cursor, Some((to, 360)));
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    let count = step_grid(&rt.state).notes.len();
    let (x, _) = rt.find(&cell_key(&rt.state, 59, 240)).unwrap();
    let (next, _) = rt.find(&cell_key(&rt.state, 59, 480)).unwrap();
    let elements = rt.elements();
    for key in [
        "notes-step-ghost",
        "notes-step-ghost-63",
        "notes-step-ghost-66",
    ] {
        let ghost = elements
            .iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .unwrap();
        // 360 ticks cover one and a half cells, inset a point per edge.
        assert!((ghost.rect[2] + 2. - 1.5 * (next - x)).abs() < 1.1, "{key}");
    }
    // Changing back to a full gate after the carry would extend across
    // the attack at 720. Preview, button and actual write must all refuse.
    // settle_all lands transitions on the NEXT frame. Querying before
    // committing it would still read the preceding gate's ghost nodes.
    rt.click("notes-step-gate");
    rt.frame(0.016);
    assert!(rt.state.notes.gate == Gate::Half);
    assert!(rt.find("notes-step-ghost-66").is_some());
    rt.click("notes-step-gate");
    rt.settle_all();
    rt.frame(0.016);
    assert!(rt.state.notes.gate == Gate::Full);
    for voice in [
        "notes-step-ghost",
        "notes-step-ghost-63",
        "notes-step-ghost-66",
    ] {
        assert!(rt.find(voice).is_none(), "stale full-gate preview: {voice}");
    }
    assert!(
        rt.elements()
            .iter()
            .any(|e| !e.exiting && e.key.as_deref() == Some("notes-step-insert") && e.disabled)
    );
    step_insert(&mut rt.state);
    assert!(rt.state.notice.contains("occupied"));
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(history(&rt.state), depth);
    rt.click("notes-step-gate");
    rt.settle_all();
    rt.frame(0.016);
    assert!(rt.state.notes.gate == Gate::ThreeQuarter);
    assert!(rt.find("notes-step-ghost-66").is_some());
    rt.click("notes-step-insert");
    rt.frame(0.016);
    assert_eq!(
        &step_grid(&rt.state).notes[count..],
        &[59, 63, 66].map(|key| MidiNote {
            key,
            start: 360,
            duration: 360,
            velocity: 83
        })
    );
    assert_eq!(rt.state.notes.step_cursor, Some((to, 840)));
    rt.click("notes-step-back");
    rt.frame(0.016);
    assert_eq!(rt.state.notes.step_cursor, Some((to, 360)));
    assert_eq!(history(&rt.state), (depth.0 + 1, 0));
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[test]
fn step_gate_final_release_and_onset_pickup_preserve_performance() -> anyhow::Result<()> {
    assert_eq!(Gate::ThreeQuarter.ticks(481), None);
    assert_eq!(Gate::Half.ticks(481), None);
    let mut rt = step_runtime()?;
    let id = current(&rt.state).unwrap().id();
    rt.state.notes.step_cursor = Some((id, 15120));
    rt.state.notes.new_velocity = Some(71);
    rt.state.notes.step_key = Some(61);
    rt.state.notes.gate = Gate::Half;
    rt.frame(0.);
    rt.click("notes-step-insert");
    rt.frame(0.016);
    assert_eq!(note_shape(&rt.state, 61, 15120), Some((240, 240)));
    assert_eq!(step_tick(&rt.state, current(&rt.state).unwrap()), 15360);
    rt.click("notes-step-back");
    rt.frame(0.016);
    assert_eq!(rt.state.notes.step_cursor, Some((id, 15120)));
    let before = rt.state.song.doc().clone();
    rt.click(&cell_key(&rt.state, 64, 240));
    rt.frame(0.016);
    rt.update(|_, tx| tx.focus("notes-grid", true));
    rt.frame(0.016);
    key(&mut rt, rune::Key::Text("o".into()));
    assert_eq!(rt.state.notes.step_cursor, Some((id, 240)));
    assert_eq!(rt.state.notes.step_key, Some(61));
    assert_eq!(rt.state.notes.new_velocity, Some(71));
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[test]
fn step_octave_exact_limits_keep_focus_and_do_not_edit_the_pickup() -> anyhow::Result<()> {
    let mut rt = step_runtime()?;
    rt.state.notes.step_key = Some(99);
    rt.state.notes.stamp = Stamp::Major;
    rt.state.notes.inversion = 2;
    rt.state.notes.pitch_rows = Some(12);
    let original = rt.state.song.doc().clone();
    let depth = history(&rt.state);
    rt.frame(0.);
    rt.click("notes-octave-up");
    rt.frame(0.016);
    assert_eq!(step_tones(&rt.state), [118, 123, 127]);
    assert_eq!(rt.state.notes.step_key, Some(99));
    assert!(octave_target(&rt.state, 1).is_none());
    assert!(rt.find("notes-step-ghost-127").is_some());
    rt.update(|_, tx| tx.focus("notes-toolbar", true));
    rt.frame(0.016);
    key(&mut rt, rune::Key::Enter);
    assert_eq!(
        rt.state.notes.toolbar_cursor.as_deref(),
        Some("notes-octave-up")
    );
    assert!(rt.file_dialog().is_none());
    rt.update(|s, tx| {
        s.notes.step_key = Some(5);
        s.notes.step_octave = 0;
        s.notes.toolbar_cursor = Some("notes-octave-down".into());
        tx.focus("notes-toolbar", true);
    });
    rt.frame(0.016);
    key(&mut rt, rune::Key::Enter);
    // Inversion puts the actual bass at MIDI zero although the nominal
    // root is below zero. A further down-shift must reject all voices.
    assert_eq!(step_tones(&rt.state), [0, 5, 9]);
    assert!(octave_target(&rt.state, -1).is_none());
    assert!(rt.find("notes-step-ghost").is_some());
    rt.click("notes-inversion");
    rt.frame(0.016);
    assert!(rt.find("notes-step-ghost").is_none());
    step_insert(&mut rt.state);
    assert_eq!(history(&rt.state), depth);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    Ok(())
}

#[test]
fn dominant_stamp_third_inversion_previews_and_commits_four_voices_atomically() -> anyhow::Result<()>
{
    let mut rt = step_runtime()?;
    rt.state.notes.step_key = Some(108);
    rt.state.notes.stamp = Stamp::Dominant;
    rt.frame(0.);
    let before = rt.state.song.doc().clone();
    let depth = history(&rt.state);
    let count = step_grid(&rt.state).notes.len();
    rt.click("notes-inversion");
    rt.frame(0.016);
    assert_eq!(step_tones(&rt.state), [112, 115, 118, 120]);
    rt.update(|_, tx| tx.focus("notes-toolbar", true));
    rt.frame(0.016);
    key(&mut rt, rune::Key::Enter);
    assert_eq!(step_tones(&rt.state), [115, 118, 120, 124]);
    key(&mut rt, rune::Key::Enter);
    assert_eq!(step_tones(&rt.state), [118, 120, 124, 127]);
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.key.as_deref() == Some("notes-inversion")
                && e.label.as_deref()
                    == Some(
                        "Third voicing: A#8 C9 E9 G9. Cycle root, first, second and third inversion"
                    ))
    );
    for ghost in [
        "notes-step-ghost",
        "notes-step-ghost-120",
        "notes-step-ghost-124",
        "notes-step-ghost-127",
    ] {
        assert!(rt.find(ghost).is_some(), "{ghost}");
    }
    rt.update(|s, _| shift_semitone(s, true));
    rt.frame(0.016);
    assert_eq!(step_tones(&rt.state), [119, 121, 125, 128]);
    assert!(rt.find("notes-step-ghost").is_none());
    step_insert(&mut rt.state);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(history(&rt.state), depth);
    rt.update(|s, _| shift_semitone(s, false));
    rt.frame(0.016);
    rt.click("notes-step-insert");
    rt.frame(0.016);
    assert_eq!(
        &step_grid(&rt.state).notes[count..],
        &[118, 120, 124, 127].map(|key| MidiNote {
            key,
            start: 0,
            duration: 480,
            velocity: 96,
        })
    );
    assert_eq!(history(&rt.state), (depth.0 + 1, 0));
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[test]
fn stamp_cycle_wraps_at_voice_count_and_clamps_when_the_shape_shrinks() -> anyhow::Result<()> {
    let mut rt = step_runtime()?;
    let s = &mut rt.state;
    set_stamp(s, Stamp::Dominant);
    for _ in 0..4 {
        cycle_inversion(s);
    }
    assert_eq!(step_tones(s), [60, 64, 67, 70]);
    for _ in 0..3 {
        cycle_inversion(s);
    }
    set_stamp(s, Stamp::Major);
    assert_eq!(s.notes.inversion, 2);
    assert_eq!(step_tones(s), [67, 72, 76]);
    cycle_stamp(s);
    assert_eq!(step_tones(s), [67, 72, 75]);
    cycle_inversion(s);
    assert_eq!(step_tones(s), [60, 63, 67]);
    cycle_stamp(s);
    cycle_inversion(s);
    cycle_stamp(s);
    assert_eq!(s.notes.inversion, 0);
    assert_eq!(step_tones(s), [60]);
    Ok(())
}

#[test]
fn chord_stamp_inversion_carries_the_sounding_octave_and_rejects_overflow() -> anyhow::Result<()> {
    let mut rt = step_runtime()?;
    let clips = rt.state.song.doc().tracks()[0].clips();
    let (from, to) = (clips[1].id(), clips[2].id());
    rt.state
        .song
        .ctl
        .trim_clip(to, rizz_core::edit::TrimEdge::End, -480)?;
    rt.state.song.ctl.slip_clip(to, 360)?;
    rt.state.notes.step_cursor = Some((from, 15360));
    rt.state.notes.pitch_rows = Some(12);
    rt.state.notes.step_key = Some(48);
    rt.state.notes.stamp = Stamp::Major;
    rt.state.notes.gate = Gate::Half;
    rt.state.notes.new_velocity = Some(92);
    rt.frame(0.);
    let before = rt.state.song.doc().clone();
    let depth = history(&rt.state);
    rt.click("notes-inversion");
    rt.frame(0.016);
    assert_eq!(step_tones(&rt.state), [52, 55, 60]);
    rt.update(|s, tx| {
        s.notes.toolbar_cursor = Some("notes-inversion".into());
        tx.focus("notes-toolbar", true);
    });
    rt.frame(0.016);
    key(&mut rt, rune::Key::Enter);
    // The raised third (64), not the chosen root, is held over the slip.
    assert_eq!(step_tones(&rt.state), [55, 60, 64]);
    rt.update(|_, tx| tx.focus("notes-grid", true));
    rt.frame(0.016);
    carry(&mut rt);
    assert!(rt.state.notice.contains("occupied"));
    assert_eq!(rt.state.clip, 1);
    rt.update(|s, _| s.notes.step_key = Some(112));
    rt.frame(0.016);
    assert_eq!(step_tones(&rt.state), [119, 124, 128]);
    carry(&mut rt);
    assert_eq!(rt.state.clip, 1);
    rt.update(|s, _| s.notes.step_key = Some(111));
    rt.frame(0.016);
    carry(&mut rt);
    assert_eq!(rt.state.notes.step_cursor, Some((to, 360)));
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(history(&rt.state), depth);
    rt.update(|s, _| {
        s.notes.step_key = Some(60);
        shift_octave(s, -1);
    });
    rt.settle_all();
    assert_eq!(step_tones(&rt.state), [55, 60, 64]);
    step_insert(&mut rt.state);
    assert!(rt.state.notice.contains("occupied"));
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    rt.update(|s, _| {
        s.notes.step_key = Some(111);
        shift_octave(s, 1);
    });
    rt.settle_all();
    for ghost in [
        "notes-step-ghost",
        "notes-step-ghost-123",
        "notes-step-ghost-127",
    ] {
        assert!(rt.find(ghost).is_some(), "{ghost}");
    }
    let count = step_grid(&rt.state).notes.len();
    rt.click("notes-step-insert");
    rt.frame(0.016);
    assert_eq!(
        &step_grid(&rt.state).notes[count..],
        &[118, 123, 127].map(|key| MidiNote {
            key,
            start: 360,
            duration: 240,
            velocity: 92
        })
    );
    assert_eq!(rt.state.notes.step_cursor, Some((to, 840)));
    assert_eq!(history(&rt.state), (depth.0 + 1, 0));
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[test]
fn chord_stamp_checks_upper_tones_on_carry_and_inserts_exactly_once() -> anyhow::Result<()> {
    let mut rt = step_runtime()?;
    let clips = rt.state.song.doc().tracks()[0].clips();
    let (from, to) = (clips[1].id(), clips[2].id());
    rt.state
        .song
        .ctl
        .trim_clip(to, rizz_core::edit::TrimEdge::End, -480)?;
    rt.state.song.ctl.slip_clip(to, 360)?;
    rt.state.notes.step_cursor = Some((from, 15360));
    rt.state.notes.step_duration = Some(240);
    rt.state.notes.new_velocity = Some(83);
    rt.frame(0.);
    rt.click("notes-chord");
    rt.frame(0.016);
    assert_eq!(step_tones(&rt.state), [60, 64, 67]);
    let before = rt.state.song.doc().clone();
    let depth = history(&rt.state);
    // C is clear but the major third is already sounding across this slip.
    rt.update(|_, tx| tx.focus("notes-grid", true));
    rt.frame(0.016);
    carry(&mut rt);
    assert!(rt.state.notice.contains("occupied"));
    assert_eq!(rt.state.clip, 1);
    rt.click("notes-chord");
    rt.frame(0.016);
    rt.update(|_, tx| tx.focus("notes-grid", true));
    rt.frame(0.016);
    assert!(rt.find("notes-step-ghost").is_none());
    carry(&mut rt);
    assert_eq!(rt.state.clip, 2);
    assert_eq!(rt.state.notes.step_cursor, Some((to, 360)));
    assert!(
        rt.find(&cell_key(&rt.state, 60, 240)).is_some(),
        "destination grid was not painted"
    );
    assert_eq!(step_tones(&rt.state), [60, 63, 67]);
    for key in [
        "notes-step-ghost",
        "notes-step-ghost-63",
        "notes-step-ghost-67",
    ] {
        assert!(rt.find(key).is_some(), "{key}");
    }
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    let count = step_grid(&rt.state).notes.len();
    rt.click("notes-step-insert");
    rt.frame(0.016);
    assert_eq!(
        &step_grid(&rt.state).notes[count..],
        &[60, 63, 67].map(|key| MidiNote {
            start: 360,
            duration: 240,
            key,
            velocity: 83
        })
    );
    assert_eq!(rt.state.notes.step_cursor, Some((to, 600)));
    assert_eq!(history(&rt.state), (depth.0 + 1, 0));
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    rt.state.notes.step_key = Some(118);
    rt.update(|s, tx| {
        s.notes.toolbar_cursor = Some("notes-chord".into());
        tx.focus("notes-toolbar", true);
    });
    rt.frame(0.016);
    key(&mut rt, rune::Key::Enter);
    assert_eq!(step_tones(&rt.state), [118, 122, 125, 128]);
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.key.as_deref() == Some("notes-step-insert") && e.disabled)
    );
    step_insert(&mut rt.state);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.notes.step_cursor, Some((to, 600)));
    Ok(())
}

#[test]
fn step_carry_requires_a_clear_seam_and_keeps_insert_explicit() -> anyhow::Result<()> {
    use rizz_core::edit::TrimEdge;
    let mut rt = step_runtime()?;
    let clips = rt.state.song.doc().tracks()[0].clips();
    let (from, to) = (clips[1].id(), clips[2].id());
    // Trim room for a slip. The note at 240..600 now sounds from the
    // first tick of the next placement, despite its earlier stored attack.
    rt.state.song.ctl.trim_clip(to, TrimEdge::End, -480)?;
    rt.state.song.ctl.slip_clip(to, 360)?;
    rt.state.notes.step_cursor = Some((from, 15_360));
    rt.state.notes.step_key = Some(64);
    rt.state.notes.step_duration = Some(240);
    rt.state.notes.new_velocity = Some(83);
    rt.frame(0.);
    rt.update(|s, tx| {
        s.notes.toolbar_cursor = Some("notes-step-insert".into());
        tx.focus("notes-toolbar", true);
    });
    rt.frame(0.016);
    let original = rt.state.song.doc().clone();
    let depth = history(&rt.state);
    carry(&mut rt);
    assert!(rt.state.notice.contains("occupied"), "{}", rt.state.notice);
    assert_eq!(rt.state.clip, 1);
    assert_eq!(rt.state.notes.step_cursor, Some((from, 15_360)));
    rt.state.notes.step_key = Some(61);
    carry(&mut rt);
    assert_eq!(rt.state.clip, 2);
    assert_eq!(rt.state.notes.step_cursor, Some((to, 360)));
    carry(&mut rt);
    assert_eq!(rt.state.clip, 2, "repeating the key must not skip a clip");
    assert_eq!(history(&rt.state), depth);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    key(&mut rt, rune::Key::Enter);
    assert_eq!(
        step_grid(&rt.state).notes.last(),
        Some(&MidiNote {
            start: 360,
            duration: 240,
            key: 61,
            velocity: 83,
        })
    );
    assert_eq!(rt.state.notes.step_cursor, Some((to, 600)));
    assert_eq!(history(&rt.state), (depth.0 + 1, 0));
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    // Leave a single tick of silence between the two clips.
    rt.state.song.ctl.trim_clip(from, TrimEdge::End, -1)?;
    rt.state.select_clip(0, 1);
    rt.state.notes.step_cursor = Some((from, 15_359));
    let gap = rt.state.song.doc().clone();
    navigation::carry(&mut rt.state);
    assert!(rt.state.notice.contains("No adjacent"));
    assert_eq!(rt.state.clip, 1);
    assert!(Arc::ptr_eq(&gap, rt.state.song.doc()));
    Ok(())
}

#[test]
fn clip_navigation_skips_audio_and_shows_the_gap() -> anyhow::Result<()> {
    let mut rt = step_runtime()?;
    rt.frame(0.);
    // Paste Sparks into the two-bar gap between Around the corner and Teahouse.
    rt.update(|s, _| {
        let audio = s.song.doc().tracks()[1].clips()[0].id();
        let contents = s.song.ctl.copy_clip(audio).expect("copy Sparks");
        let answer = s.song.doc().tracks()[5].id();
        s.song
            .ctl
            .paste_clip(&contents, answer, 11520)
            .expect("paste into gap");
        s.select_clip(5, 0);
    });
    rt.frame(0.016);
    let depth = history(&rt.state);
    for (id, name) in [(NEXT, "Teahouse"), (PREV, "Around the corner")] {
        rt.click(id);
        rt.frame(0.016);
        assert_eq!(rt.state.track, 5);
        assert_eq!(current(&rt.state).unwrap().name(), name);
        assert_eq!(history(&rt.state), depth);
        let notice = &rt.state.notice;
        assert!(
            notice.contains("2 bars") && notice.contains("audio"),
            "{notice}"
        );
    }
    Ok(())
}

#[test]
fn clip_navigation_stops_visibly_at_track_edges_and_clamps_the_cursor() -> anyhow::Result<()> {
    let mut rt = step_runtime()?;
    rt.frame(0.);
    let depth = history(&rt.state);
    for (from, to, id) in [(5, 6, NEXT), (1, 0, PREV)] {
        rt.update(|s, tx| {
            s.select_clip(0, from);
            s.notes.step_cursor = Some((current(s).unwrap().id(), 14400));
            s.notes.toolbar_cursor = Some(id.to_owned());
            tx.focus("notes-toolbar", true);
        });
        rt.frame(0.016);
        key(&mut rt, rune::Key::Enter);
        assert_eq!((rt.state.track, rt.state.clip), (0, to));
        assert_eq!(history(&rt.state), depth);
        let elements = rt.elements();
        let disabled = |key: &str| {
            elements
                .iter()
                .any(|e| !e.exiting && e.key.as_deref() == Some(key) && e.disabled)
        };
        assert!(disabled(id), "{id} must disable at the edge");
        if id == NEXT {
            // Lights out lasts three bars: carry right up to its visible stop.
            assert_eq!(step_tick(&rt.state, current(&rt.state).unwrap()), 11520);
            assert!(disabled("notes-step-insert"));
            assert!(
                elements
                    .iter()
                    .any(|e| !e.exiting && e.key.as_deref() == Some("notes-step-cursor"))
            );
        }

        // Repeated activation must not fall back to the first enabled item.
        let items = toolbar_model(&rt.state);
        let index = toolbar_cursor_index(&rt.state, &items).unwrap();
        assert_eq!(items[index], (id.to_owned(), false));
        assert_eq!(focused_key(&rt).as_deref(), Some("notes-toolbar"));
        key(&mut rt, rune::Key::Enter);
        rt.click(id);
        rt.frame(0.016);
        assert_eq!((rt.state.track, rt.state.clip), (0, to));
        assert_eq!(history(&rt.state), depth);
    }
    Ok(())
}
