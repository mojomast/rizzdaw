use super::*;

fn project_runtime(bars: i64) -> anyhow::Result<(rizzdaw_cli::Staging, Runtime<Studio>, ClipId)> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = dir.path().join("Chords.rizz");
    Controller::create(&path)?;
    let song = crate::Score::load(&path, true)?;
    let mut studio = Studio::new(song);
    let track = studio.song.doc().tracks()[0].id();
    let clip_id = studio.song.ctl.append_midi_bars(track, bars)?;
    studio.song.reindex();
    let index = studio.song.doc().tracks()[0]
        .clips()
        .iter()
        .position(|clip| clip.id() == clip_id)
        .expect("appended MIDI clip");
    studio.select_clip(0, index);
    let clip = studio.song.doc().tracks()[0].clips()[index].clone();
    studio.song.ctl.set_midi_key(&clip, 6, Scale::Minor)?;
    studio.notes.step_open = true;
    let mut rt = Runtime::new(
        studio,
        |s, _: &mut Cx<Studio>| {
            let p = Palette::new(s.style, 1920., 1080., 1.);
            view(s, &p, 1920., 1080.)
        },
        (1920., 1080.),
        Env::new(true, 1.),
    );
    Ok((dir, rt, clip_id))
}

fn expected_progression(start: i64) -> Vec<MidiNote> {
    let offsets = [0_i64, 480, 960, 1440];
    let chords = [[69_u8, 73, 78], [76, 80, 85], [78, 81, 86], [74, 78, 83]];
    offsets
        .into_iter()
        .zip(chords)
        .flat_map(|(offset, keys)| {
            keys.map(|key| MidiNote {
                start: start + offset,
                duration: 480,
                key,
                velocity: 90,
            })
        })
        .collect()
}

fn lane_element(rt: &Runtime<Studio>) -> Option<rune::ElementInfo> {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some("notes-chord-lane"))
}

#[test]
fn diatonic_progression_places_four_chords_atomically_with_undo_redo() -> anyhow::Result<()> {
    let (_dir, mut rt, clip_id) = project_runtime(1)?;
    rt.state.notes.step_cursor = Some((clip_id, 2400));
    rt.state.notes.step_duration = Some(480);
    rt.state.notes.gate = Gate::Full;
    rt.state.notes.inversion = 1;
    rt.state.notes.new_velocity = Some(90);
    rt.frame(0.);
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let revision = rt.state.song.ctl.document_revision();
    assert!(
        toolbar_model(&rt.state).contains(&("notes-progression".to_owned(), false)),
        "button is disabled at the clip end"
    );
    rt.update(|_, tx| tx.focus("notes-grid", true));
    rt.frame(0.016);
    key(&mut rt, rune::Key::Text("g".into()));
    assert!(
        rt.state.notice.contains("does not fit"),
        "{}",
        rt.state.notice
    );
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    assert_eq!(rt.state.song.ctl.document_revision(), revision);
    assert_eq!(rt.state.notes.step_cursor, Some((clip_id, 2400)));
    assert!(
        Controller::midi_grid(current(&rt.state).unwrap())?
            .notes
            .is_empty()
    );
    assert!(lane_element(&rt).is_none());

    rt.update(|s, _| s.notes.step_cursor = Some((clip_id, 1920)));
    rt.frame(0.016);
    assert!(toolbar_model(&rt.state).contains(&("notes-progression".to_owned(), true)));
    rt.click("notes-progression");
    rt.frame(0.016);
    assert!(
        rt.state.notice.contains("Placed 4 diatonic chords"),
        "{}",
        rt.state.notice
    );
    let after = rt.state.song.doc().clone();
    assert!(!Arc::ptr_eq(&before, &after));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    let expected = expected_progression(1920);
    assert_eq!(
        Controller::midi_grid(current(&rt.state).unwrap())?.notes,
        expected
    );
    assert_eq!(rt.state.notes.step_cursor, Some((clip_id, 1920 + 4 * 480)));
    let expected_lane = "1:3 F#m/A @1920 · 1:3 C#m/E @2400 · 1:4 D/F# @2880 · 1:4 Bm/D @3360";
    let lane = lane_element(&rt).expect("chord lane shown");
    assert_eq!(lane.text.as_deref(), Some(expected_lane));
    let grid = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some("notes-grid"))
        .expect("grid");
    assert!(
        lane.rect[1] + lane.rect[3] <= grid.rect[1] + 0.5,
        "lane sits above the grid: {:?} vs {:?}",
        lane.rect,
        grid.rect
    );

    assert!(rt.state.song.ctl.undo()?);
    rt.invalidate();
    rt.frame(0.016);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert!(
        Controller::midi_grid(current(&rt.state).unwrap())?
            .notes
            .is_empty()
    );
    assert!(lane_element(&rt).is_none());
    assert!(rt.state.song.ctl.redo()?);
    rt.invalidate();
    rt.frame(0.016);
    assert_eq!(rt.state.song.doc(), &after);
    assert_eq!(
        Controller::midi_grid(current(&rt.state).unwrap())?.notes,
        expected
    );
    assert_eq!(
        lane_element(&rt).and_then(|lane| lane.text),
        Some(expected_lane.to_owned())
    );
    Ok(())
}

#[test]
fn progression_preserves_off_grid_cursor_phase_and_shows_exact_lane_ticks() -> anyhow::Result<()> {
    let (_dir, mut rt, clip_id) = project_runtime(1)?;
    rt.state.notes.step_cursor = Some((clip_id, 1201));
    rt.state.notes.step_duration = Some(480);
    rt.state.notes.gate = Gate::Full;
    rt.state.notes.inversion = 1;
    rt.state.notes.new_velocity = Some(90);
    rt.frame(0.);
    assert!(toolbar_model(&rt.state).contains(&("notes-progression".to_owned(), true)));
    rt.click("notes-progression");
    rt.frame(0.016);
    assert!(
        rt.state.notice.contains("Placed 4 diatonic chords"),
        "{}",
        rt.state.notice
    );
    assert_eq!(
        Controller::midi_grid(current(&rt.state).unwrap())?.notes,
        expected_progression(1201)
    );
    assert_eq!(
        lane_element(&rt).and_then(|lane| lane.text),
        Some("1:2 F#m/A @1201 · 1:2 C#m/E @1681 · 1:3 D/F# @2161 · 1:3 Bm/D @2641".to_owned())
    );
    Ok(())
}

#[test]
fn progression_refuses_pentatonic_and_unavailable_diatonic_shapes_without_a_write()
-> anyhow::Result<()> {
    let (_dir, mut rt, _clip_id) = project_runtime(1)?;
    rt.frame(0.);
    for (root, scale, expected) in [
        (6_u8, Scale::Pentatonic, "seven-note key"),
        (2, Scale::Dorian, "Major and Minor keys only"),
    ] {
        let clip = current(&rt.state).unwrap().clone();
        rt.state.song.ctl.set_midi_key(&clip, root, scale)?;
        rt.invalidate();
        rt.frame(0.016);
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        rt.update(|_, tx| tx.focus("notes-grid", true));
        rt.frame(0.016);
        key(&mut rt, rune::Key::Text("g".into()));
        assert!(
            rt.state.notice.contains(expected),
            "{scale:?}: {}",
            rt.state.notice
        );
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        assert!(lane_element(&rt).is_none());
    }
    Ok(())
}

#[test]
fn chord_lane_matches_committed_midi_inversions_and_timing_after_reopen() -> anyhow::Result<()> {
    let (dir, mut rt, clip_id) = project_runtime(2)?;
    rt.state.notes.step_cursor = Some((clip_id, 0));
    rt.state.notes.step_duration = Some(480);
    rt.state.notes.gate = Gate::Full;
    rt.state.notes.inversion = 1;
    rt.state.notes.new_velocity = Some(90);
    rt.frame(0.);
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    rt.click("notes-progression");
    rt.frame(0.016);
    let after = rt.state.song.doc().clone();
    let expected = expected_progression(0);
    assert_eq!(
        Controller::midi_grid(current(&rt.state).unwrap())?.notes,
        expected
    );
    let expected_lane = "1:1 F#m/A @0 · 1:1 C#m/E @480 · 1:2 D/F# @960 · 1:2 Bm/D @1440";
    let lane = lane_element(&rt).expect("chord lane shown");
    assert_eq!(lane.text.as_deref(), Some(expected_lane));
    let detail = lane.label.as_deref().unwrap_or_default();
    assert!(detail.contains("F# minor triad (F#m/A)"), "{detail}");
    assert!(detail.contains("C# minor triad (C#m/E)"), "{detail}");
    assert!(detail.contains("Bass A4"), "{detail}");
    assert!(detail.contains("Source tick 0"), "{detail}");
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);

    assert!(rt.state.song.ctl.undo()?);
    rt.invalidate();
    rt.frame(0.016);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert!(lane_element(&rt).is_none());
    assert!(rt.state.song.ctl.redo()?);
    rt.invalidate();
    rt.frame(0.016);
    assert_eq!(rt.state.song.doc(), &after);
    assert_eq!(
        lane_element(&rt).and_then(|lane| lane.text),
        Some(expected_lane.to_owned())
    );

    let saved = dir.path().join("SavedChords.rizz");
    let _ = rt.state.song.ctl.save_as_verified(&saved)?;
    drop(rt);
    let reopened = crate::Score::load(&saved, true)?;
    let mut studio = Studio::new(reopened);
    assert_eq!(studio.song.doc().tracks()[0].clips().len(), 1);
    assert_eq!(studio.song.doc().tracks()[0].clips()[0].id(), clip_id);
    studio.select_clip(0, 0);
    let mut reopened_rt = Runtime::new(
        studio,
        |s, _: &mut Cx<Studio>| {
            let p = Palette::new(s.style, 1920., 1080., 1.);
            view(s, &p, 1920., 1080.)
        },
        (1920., 1080.),
        Env::new(true, 1.),
    );
    reopened_rt.frame(0.016);
    assert_eq!(
        Controller::midi_grid(current(&reopened_rt.state).unwrap())?.notes,
        expected
    );
    let lane = lane_element(&reopened_rt).expect("chord lane shown after reopen");
    assert_eq!(lane.text.as_deref(), Some(expected_lane));
    let grid = reopened_rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some("notes-grid"))
        .expect("grid after reopen");
    assert!(
        lane.rect[1] + lane.rect[3] <= grid.rect[1] + 0.5,
        "reopened lane stays above the grid"
    );
    Ok(())
}

#[test]
fn progression_button_clears_selected_note_summary_at_wide_width() -> anyhow::Result<()> {
    let (_dir, mut rt, clip_id) = project_runtime(1)?;
    let clip = current(&rt.state).unwrap().clone();
    rt.state.song.ctl.add_note(&clip, 0, 69, 90)?;
    rt.state.notes.step_cursor = Some((clip_id, 480));
    rt.invalidate();
    rt.frame(0.016);
    rt.click(&format!("notes-cell-{clip_id}-69-0"));
    rt.frame(0.016);
    let elements = rt.elements();
    let button = elements
        .iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(progression::BUTTON))
        .expect("progression button at 1920 width");
    let summary = elements
        .iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some("notes-selection-summary"))
        .expect("selected note summary");
    assert!(summary.rect[2] > 0.5, "{:?}", summary.rect);
    assert!(
        button.rect[0] + button.rect[2] <= summary.rect[0] + 0.5,
        "progression button {:?} overlaps selected-note summary {:?}",
        button.rect,
        summary.rect
    );
    Ok(())
}

#[test]
fn progression_undo_reopen_preserves_prior_notes() -> anyhow::Result<()> {
    let (_dir, mut rt, clip_id) = project_runtime(1)?;
    let clip = current(&rt.state).unwrap().clone();
    rt.state.song.ctl.add_note(&clip, 0, 69, 90)?;
    rt.state.notes.step_cursor = Some((clip_id, 1920));
    rt.state.notes.step_duration = Some(480);
    rt.state.notes.gate = Gate::Full;
    rt.state.notes.inversion = 1;
    rt.state.notes.new_velocity = Some(90);
    rt.invalidate();
    rt.frame(0.);
    let prior = Controller::midi_grid(current(&rt.state).unwrap())?.notes;
    assert_eq!(prior.len(), 1);
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();

    rt.click("notes-progression");
    rt.frame(0.016);
    let mut with_progression = prior.clone();
    with_progression.extend(expected_progression(1920));
    assert_eq!(
        Controller::midi_grid(current(&rt.state).unwrap())?.notes,
        with_progression
    );
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);

    assert!(rt.state.song.ctl.undo()?);
    rt.invalidate();
    rt.frame(0.016);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(
        Controller::midi_grid(current(&rt.state).unwrap())?.notes,
        prior
    );
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);

    let saved = rt.state.song.ctl.save_copy()?;
    drop(rt);
    let reopened = crate::Controller::open(saved, true)?;
    let clip = reopened.project().tracks()[0]
        .clips()
        .iter()
        .find(|clip| clip.id() == clip_id)
        .expect("reopened progression clip");
    assert_eq!(Controller::midi_grid(clip)?.notes, prior);
    assert_eq!(reopened.project().tracks()[0].clips().len(), 1);
    Ok(())
}

#[test]
fn progression_respects_carried_step_seam_guard() -> anyhow::Result<()> {
    let (_dir, mut rt, clip_id) = project_runtime(1)?;
    rt.state.notes.step_cursor = Some((clip_id, 1920));
    rt.state.notes.step_duration = Some(480);
    rt.state.notes.gate = Gate::Full;
    rt.state.notes.new_velocity = Some(90);
    rt.state.notes.inversion = 1;
    let revision = rt.state.song.ctl.document_revision();
    rt.state.notes.carried = Some((clip_id, 1920, revision.wrapping_add(1)));
    rt.frame(0.);
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    assert!(!toolbar_model(&rt.state).contains(&("notes-progression".to_owned(), true)));
    rt.update(|_, tx| tx.focus("notes-grid", true));
    rt.frame(0.016);
    key(&mut rt, rune::Key::Text("g".into()));
    assert!(
        rt.state.notice.contains("position the step cursor again"),
        "{}",
        rt.state.notice
    );
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    assert_eq!(rt.state.notes.step_cursor, Some((clip_id, 1920)));
    Ok(())
}
