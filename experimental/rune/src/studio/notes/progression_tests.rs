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

    assert!(rt.state.song.ctl.undo()?);
    rt.frame(0.016);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert!(
        Controller::midi_grid(current(&rt.state).unwrap())?
            .notes
            .is_empty()
    );
    assert!(rt.state.song.ctl.redo()?);
    rt.frame(0.016);
    assert_eq!(rt.state.song.doc(), &after);
    assert_eq!(
        Controller::midi_grid(current(&rt.state).unwrap())?.notes,
        expected
    );
    Ok(())
}

#[test]
fn progression_preserves_off_grid_cursor_phase_without_snapping() -> anyhow::Result<()> {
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
    Ok(())
}

#[test]
fn progression_refuses_pentatonic_and_unavailable_diatonic_shapes_without_a_write()
-> anyhow::Result<()> {
    let (_dir, mut rt, _clip_id) = project_runtime(1)?;
    rt.frame(0.);
    for (root, scale, expected) in [
        (6_u8, Scale::Pentatonic, "seven-note key"),
        (2, Scale::Dorian, "no major or minor chord stamp"),
    ] {
        let clip = current(&rt.state).unwrap().clone();
        rt.state.song.ctl.set_midi_key(&clip, root, scale)?;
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
    }
    Ok(())
}
