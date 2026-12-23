use super::*;
use std::path::PathBuf;

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn note(start: i64, duration: i64, key: u8, velocity: u8) -> Note {
    Note {
        start,
        duration,
        key,
        velocity,
    }
}

fn clip(ctl: &DocumentController, id: ClipId) -> Arc<Clip> {
    ctl.project().tracks()[0].clip(id).unwrap().clone()
}

const CHORD: &[usize] = &[3, 0, 2];

fn rolled_chord() -> Result<(Folder, DocumentController, ClipId)> {
    let dir = std::env::temp_dir().join(format!("group-{}", ClipId::new()));
    fs::create_dir(&dir)?;
    let folder = Folder(dir);
    let path = DocumentController::create(&folder.0.join("Chord.rizz"))?;
    let mut ctl = DocumentController::open(path, true)?;
    let id = ctl.append_midi(ctl.project().tracks()[0].id())?;
    let notes = [
        note(287, 180, 67, 122),
        note(720, 480, 60, 85), // Independent of the rolled chord.
        note(240, 360, 60, 4),
        note(263, 240, 64, 90),
    ];
    assert_eq!(ctl.paste_notes(&clip(&ctl, id), &notes, 240)?, 0..4);
    Ok((folder, ctl, id))
}

#[test]
fn notes_loop_copy_respects_slip_stationary_holds_and_exact_releases() -> Result<()> {
    let (_folder, mut ctl, id) = rolled_chord()?;
    ctl.set_tempo(120.)?;
    ctl.trim_clip(id, rizz_core::edit::TrimEdge::End, 1500 - BAR)?;
    ctl.slip_clip(id, 100)?;
    let source = clip(&ctl, id);
    // The selected C is [240,600) at source, [140,500) at playback.
    // The other C occupies [720,1200). A 959-tick interval misses by one.
    for bounds in [(141, 1101), (0, 499), (140, 1099), (140, 1141)] {
        ctl.set_loop(Some(bounds), false)?;
        let before = ctl.project().clone();
        let depth = ctl.undo_stack().undo_len();
        let interval = bounds.1 - bounds.0;
        assert!(ctl.loop_copy_plan(&source, CHORD, interval).is_err());
        assert!(ctl.copy_loop_pass(&source, CHORD, interval).is_err());
        assert_eq!(ctl.undo_stack().undo_len(), depth);
        assert!(Arc::ptr_eq(&before, ctl.project()));
    }
    ctl.set_loop(Some((140, 1100)), false)?;
    let before = ctl.project().clone();
    let depth = ctl.undo_stack().undo_len();
    let expected = [
        note(1223, 240, 64, 90),
        note(1247, 180, 67, 122),
        note(1200, 360, 60, 4),
    ];
    assert_eq!(ctl.loop_copy_plan(&source, CHORD, 960)?, expected);
    ctl.copy_loop_pass(&source, CHORD, 960)?;
    let after = clip(&ctl, id);
    assert_eq!(
        &DocumentController::midi_grid(&after)?.notes[4..],
        &expected
    );
    assert!(!ctl.project().loop_enabled());
    assert_eq!(ctl.undo_stack().undo_len(), depth + 1);
    assert!(ctl.copy_loop_pass(&source, CHORD, 960).is_err());
    assert!(ctl.copy_loop_pass(&after, CHORD, 960).is_err());
    assert!(ctl.undo()?);
    assert!(Arc::ptr_eq(&before, ctl.project()));
    Ok(())
}

#[test]
fn notes_loop_copy_earlier_guards_slipped_start_and_incoming_sustains() -> Result<()> {
    let (_folder, mut ctl, id) = rolled_chord()?;
    ctl.set_tempo(120.)?;
    ctl.move_phrase_to(&clip(&ctl, id), CHORD, 1200)?;
    ctl.trim_clip(id, rizz_core::edit::TrimEdge::End, 2300 - BAR)?;
    ctl.slip_clip(id, 100)?;
    let source = clip(&ctl, id);
    // A stationary C holds [720,1200). At -360 the destination starts
    // inside it; at -839 the destination ends one tick into it. -1101
    // would archive the attack before the first playable source tick.
    for span in [360, 839, 1101, 1201] {
        ctl.set_loop(Some((1100, 1100 + span)), false)?;
        let doc = ctl.project().clone();
        let depth = ctl.undo_stack().undo_len();
        assert!(ctl.copy_loop_pass(&source, CHORD, -span).is_err());
        assert!(Arc::ptr_eq(&doc, ctl.project()));
        assert_eq!(ctl.undo_stack().undo_len(), depth);
    }
    ctl.set_loop(Some((1100, 1940)), false)?;
    assert_eq!(
        ctl.loop_copy_plan(&source, CHORD, -840)?[2],
        note(360, 360, 60, 4)
    );
    ctl.set_loop(Some((1100, 2200)), false)?;
    let doc = ctl.project().clone();
    for wrong in [-840, 0, i64::MIN, i64::MAX] {
        assert!(ctl.copy_loop_pass(&source, CHORD, wrong).is_err());
    }
    ctl.copy_loop_pass(&source, CHORD, -1100)?;
    let next = clip(&ctl, id);
    assert_eq!(
        &DocumentController::midi_grid(&next)?.notes[4..],
        &[
            note(123, 240, 64, 90),
            note(147, 180, 67, 122),
            note(100, 360, 60, 4)
        ]
    );
    assert!(ctl.undo()?);
    assert!(Arc::ptr_eq(&doc, ctl.project()));
    Ok(())
}

#[test]
fn scale_key_preserves_trimmed_archives_and_reopens_without_retiming() -> Result<()> {
    let (_folder, mut ctl, id) = rolled_chord()?;
    ctl.trim_clip(id, rizz_core::edit::TrimEdge::End, 550 - BAR)?;
    ctl.slip_clip(id, 250)?;
    let source = clip(&ctl, id);
    let before = ctl.project().clone();
    let depth = ctl.undo_stack().undo_len();
    let original = DocumentController::midi_grid(&source)?;
    assert!(ctl.set_midi_key(&source, 12, Scale::Major).is_err());
    ctl.set_midi_key(&source, original.root, original.scale)?;
    assert!(Arc::ptr_eq(&before, ctl.project()));
    ctl.set_midi_key(&source, 11, Scale::Dorian)?;
    assert!(ctl.set_midi_key(&source, 4, Scale::Minor).is_err());
    let reopened = DocumentController::open(ctl.save_copy()?, true)?;
    let published = clip(&reopened, id);
    let grid = DocumentController::midi_grid(&published)?;
    assert_eq!((grid.root, grid.scale), (11, Scale::Dorian));
    assert_eq!(grid.notes, original.notes);
    assert_eq!(reopened.midi_window(&published), 250..800);
    assert_eq!(ctl.undo_stack().undo_len(), depth + 1);
    assert!(ctl.undo()?);
    assert!(Arc::ptr_eq(&before, ctl.project()));
    Ok(())
}

#[test]
fn repeat_notes_preflights_last_release_doubles_and_stationary_attacks() -> Result<()> {
    let (_folder, mut ctl, id) = rolled_chord()?;
    ctl.trim_clip(id, rizz_core::edit::TrimEdge::End, 1600 - BAR)?;
    ctl.slip_clip(id, 100)?;
    let source = clip(&ctl, id);
    let before = ctl.project().clone();
    let depth = ctl.undo_stack().undo_len();
    // Second copy hits the original C at 720 for interval 240. With
    // interval 551 it would extend two ticks past the right cut at 1700.
    for (count, interval) in [
        (2, 240),
        (2, 551),
        (usize::MAX, 1),
        (1, i64::MAX),
        (0, 1),
        (1, 0),
        (1, -1),
    ] {
        assert!(ctl.repeat_notes(&source, CHORD, count, interval).is_err());
        assert!(Arc::ptr_eq(&before, ctl.project()));
    }
    let expected = [
        note(813, 240, 64, 90),
        note(837, 180, 67, 122),
        note(790, 360, 60, 4),
        note(1363, 240, 64, 90),
        note(1387, 180, 67, 122),
        note(1340, 360, 60, 4),
    ];
    let grid = DocumentController::midi_grid(&source)?;
    assert_eq!(grid.repeat_plan(CHORD, 100..1700, 2, 550)?, expected);
    assert!(grid.repeat_plan(CHORD, 250..1700, 2, 550).is_err());
    assert_eq!(ctl.repeat_notes(&source, CHORD, 2, 550)?, 6);
    assert_eq!(ctl.undo_stack().undo_len(), depth + 1);
    let reopened = DocumentController::open(ctl.save_copy()?, true)?;
    let result = DocumentController::midi_grid(&clip(&reopened, id))?;
    assert_eq!(&result.notes[..4], grid.notes.as_slice());
    assert_eq!(&result.notes[4..], &expected);
    assert!(ctl.undo()?);
    assert!(Arc::ptr_eq(&before, ctl.project()));

    let mut grid = grid;
    grid.notes.push(note(240, 120, 60, 111));
    assert_eq!(
        grid.repeat_plan(&[2, 4], 100..1700, 1, 550)?,
        [note(790, 360, 60, 4), note(790, 120, 60, 111)]
    );
    grid.notes.resize(MAX_NOTES - 1, note(500, 30, 87, 75));
    assert!(grid.repeat_plan(&[2, 4], 100..1700, 1, 550).is_err());
    Ok(())
}

#[test]
fn split_notes_at_preserves_releases_across_reopen_and_undo() -> Result<()> {
    let (_folder, mut ctl, id) = rolled_chord()?;
    let source = clip(&ctl, id);
    let before = ctl.project().clone();
    let depth = ctl.undo_stack().undo_len();
    // Input order differs from both chronological and selection order.
    // The stationary C at 720 must keep its index. G has a one-tick tail.
    assert_eq!(ctl.split_notes_at(&source, &[3, 1, 0, 2], 466)?, 4..7);
    let expected = [
        note(287, 179, 67, 122),
        note(720, 480, 60, 85),
        note(240, 226, 60, 4),
        note(263, 203, 64, 90),
        note(466, 1, 67, 122),
        note(466, 134, 60, 4),
        note(466, 37, 64, 90),
    ];
    let result = clip(&ctl, id);
    assert_eq!(DocumentController::midi_grid(&result)?.notes, expected);
    assert!(ctl.split_notes_at(&source, CHORD, 400).is_err());
    assert!(
        ctl.split_notes_at(&result, &[0, 2, 3, 4, 5, 6], 466)
            .is_err()
    );
    assert_eq!(ctl.undo_stack().undo_len(), depth + 1);
    let reopened = DocumentController::open(ctl.save_copy()?, true)?;
    assert_eq!(
        DocumentController::midi_grid(&clip(&reopened, id))?.notes,
        expected
    );
    assert!(ctl.undo()?);
    assert!(Arc::ptr_eq(&before, ctl.project()));
    Ok(())
}

#[test]
fn split_notes_at_refuses_collisions_and_partial_sustains_atomically() -> Result<()> {
    let (_folder, mut ctl, id) = rolled_chord()?;
    let refuse = |ctl: &mut DocumentController, group: &[usize], tick| {
        let source = clip(ctl, id);
        let doc = ctl.project().clone();
        let revision = ctl.document_revision();
        assert!(ctl.split_notes_at(&source, group, tick).is_err());
        assert!(Arc::ptr_eq(&doc, ctl.project()));
        assert_eq!(ctl.document_revision(), revision);
    };
    refuse(&mut ctl, &[0, 0], 400);
    refuse(&mut ctl, &[2], 240);
    refuse(&mut ctl, &[2], 600);
    ctl.insert_note(&clip(&ctl, id), 400, 64, 20, 96)?;
    refuse(&mut ctl, CHORD, 400);
    assert!(ctl.undo()?);
    ctl.insert_note(&clip(&ctl, id), 310, 64, 150, 96)?;
    refuse(&mut ctl, &[0, 3, 4], 400);
    assert!(ctl.undo()?);
    // G would be a legal cut, but C extends beyond the right edge.
    ctl.trim_clip(id, rizz_core::edit::TrimEdge::End, 550 - BAR)?;
    refuse(&mut ctl, CHORD, 400);
    // With a slip the same C now begins outside the left edge.
    ctl.slip_clip(id, 250)?;
    refuse(&mut ctl, CHORD, 400);
    assert_eq!(ctl.split_notes_at(&clip(&ctl, id), &[0, 3], 400)?, 4..6);
    Ok(())
}

#[test]
fn note_span_intersects_both_edges_without_modifying_rehearsal() -> Result<()> {
    let (_folder, mut ctl, id) = rolled_chord()?;
    let original = clip(&ctl, id);
    ctl.trim_clip(id, rizz_core::edit::TrimEdge::End, 300 - BAR)?;
    ctl.slip_clip(id, 300)?;
    ctl.set_loop(Some((60, 120)), true)?;
    let current = clip(&ctl, id);
    let doc = ctl.project().clone();
    let depth = ctl.undo_stack().undo_len();
    // Source [300,600). E4 ends at 503, G4 at 467. The stationary C
    // beginning at 720 contributes nothing even if selected first.
    let span = ctl.note_span(&current, &[1, 3, 0])?;
    assert_eq!(span.playing, 2);
    assert_eq!(span.frames, 0..5075);
    assert_eq!(span.ticks, 0..203);
    assert_eq!(ctl.note_span(&current, &[2, 1])?.frames, 0..7500);
    for group in [&[1][..], &[3, 3], &[0, 4], &[]] {
        assert!(ctl.note_span(&current, group).is_err());
    }
    assert!(ctl.note_span(&original, &[0]).is_err());
    assert!(Arc::ptr_eq(&doc, ctl.project()));
    assert_eq!(ctl.undo_stack().undo_len(), depth);
    Ok(())
}

#[test]
fn chord_stamp_preflights_capacity_trim_and_pitch_before_publishing() -> Result<()> {
    let (_folder, mut ctl, id) = rolled_chord()?;
    ctl.trim_clip(id, rizz_core::edit::TrimEdge::End, 600 - BAR)?;
    ctl.slip_clip(id, 100)?;
    let source = clip(&ctl, id);
    let before = ctl.project().clone();
    let depth = ctl.undo_stack().undo_len();
    let tones = [117, 121, 124, 127];
    for (tick, keys) in [
        (99, &tones[..]),
        (461, &tones),
        (460, &[118, 122, 125, 128]),
        (460, &[60, 60]),
        (460, &[]),
    ] {
        assert!(ctl.insert_notes(&source, tick, keys, 240, 99).is_err());
        assert!(Arc::ptr_eq(&before, ctl.project()));
    }
    let mut grid = DocumentController::midi_grid(&source)?;
    grid.notes.resize(MAX_NOTES - 3, note(100, 100, 40, 70));
    assert!(grid.stamp_fits(&(100..700), 460, 240, &tones[..3]));
    assert!(!grid.stamp_fits(&(100..700), 460, 240, &tones));
    ctl.insert_notes(&source, 460, &tones, 240, 99)?;
    assert_eq!(ctl.undo_stack().undo_len(), depth + 1);
    let reopened = DocumentController::open(ctl.save_copy()?, true)?;
    assert_eq!(
        &DocumentController::midi_grid(&clip(&reopened, id))?.notes[4..],
        &tones.map(|key| note(460, 240, key, 99))
    );
    assert!(ctl.undo()?);
    assert!(Arc::ptr_eq(&before, ctl.project()));
    Ok(())
}

#[test]
fn chord_progression_is_atomic_undoable_and_refuses_at_the_clip_end() -> Result<()> {
    let (_folder, mut ctl, id) = rolled_chord()?;
    let source = clip(&ctl, id);
    let window = ctl.midi_window(&source);
    assert_eq!(window, 0..BAR);
    let before = ctl.project().clone();
    let depth = ctl.undo_stack().undo_len();
    let revision = ctl.document_revision();
    let chords = vec![
        vec![60, 64, 67],
        vec![67, 71, 74],
        vec![69, 72, 76],
        vec![65, 69, 72],
    ];
    let overflow = vec![60, 64, 128];
    for (start, stride, duration, candidate) in [
        (1921_i64, 480_i64, 480_i64, chords.clone()),
        (1920, 480, 481, chords.clone()),
        (1920, 0, 480, chords.clone()),
        (1920, 480, 0, chords.clone()),
        (1920, 480, 480, vec![vec![60, 60, 67]; 4]),
        (1920, 480, 480, vec![vec![64, 60, 67]; 4]),
        (1920, 480, 480, vec![overflow.clone(); 4]),
        (1920, 480, 480, vec![]),
        (1920, 480, 480, vec![vec![]; 4]),
    ] {
        assert!(
            ctl.insert_progression(&source, start, stride, &candidate, duration, 90)
                .is_err(),
            "{start}/{stride}/{duration}"
        );
        assert!(Arc::ptr_eq(&before, ctl.project()));
        assert_eq!(ctl.undo_stack().undo_len(), depth);
        assert_eq!(ctl.document_revision(), revision);
    }
    let mut grid = DocumentController::midi_grid(&source)?;
    grid.notes.resize(MAX_NOTES - 5, note(100, 100, 40, 70));
    assert!(!grid.progression_fits(&window, 1920, 480, 480, &chords));
    assert!(grid.progression_fits(&window, 1920, 480, 480, &chords[..1]));

    let expected = [
        note(1920, 480, 60, 90),
        note(1920, 480, 64, 90),
        note(1920, 480, 67, 90),
        note(2400, 480, 67, 90),
        note(2400, 480, 71, 90),
        note(2400, 480, 74, 90),
        note(2880, 480, 69, 90),
        note(2880, 480, 72, 90),
        note(2880, 480, 76, 90),
        note(3360, 480, 65, 90),
        note(3360, 480, 69, 90),
        note(3360, 480, 72, 90),
    ];
    ctl.insert_progression(&source, 1920, 480, &chords, 480, 90)?;
    let after = ctl.project().clone();
    assert_ne!(before, after);
    assert_eq!(ctl.undo_stack().undo_len(), depth + 1);
    assert_eq!(
        &DocumentController::midi_grid(&clip(&ctl, id))?.notes[4..],
        &expected[..]
    );
    let reopened = DocumentController::open(ctl.save_copy()?, true)?;
    assert_eq!(
        &DocumentController::midi_grid(&clip(&reopened, id))?.notes[4..],
        &expected[..]
    );
    // The pre-edit clip handle is stale after publication.
    assert!(
        ctl.insert_progression(&source, 1920, 480, &chords, 480, 90)
            .is_err()
    );
    assert!(Arc::ptr_eq(&after, ctl.project()));
    assert_eq!(ctl.undo_stack().undo_len(), depth + 1);
    assert!(ctl.undo()?);
    assert!(Arc::ptr_eq(&before, ctl.project()));
    assert!(ctl.redo()?);
    assert_eq!(ctl.project(), &after);
    assert!(ctl.undo()?);
    assert!(Arc::ptr_eq(&before, ctl.project()));

    // An off-grid cursor keeps its exact phase; nothing snaps to the grid.
    ctl.insert_progression(&source, 360, 480, &chords[..2], 240, 77)?;
    let notes = DocumentController::midi_grid(&clip(&ctl, id))?.notes;
    assert_eq!(
        &notes[4..],
        &[
            note(360, 240, 60, 77),
            note(360, 240, 64, 77),
            note(360, 240, 67, 77),
            note(840, 240, 67, 77),
            note(840, 240, 71, 77),
            note(840, 240, 74, 77),
        ]
    );
    assert!(ctl.undo()?);
    assert!(Arc::ptr_eq(&before, ctl.project()));
    Ok(())
}

#[test]
fn staccato_gates_playable_tails_without_reordering_doubles_or_touching_archives() -> Result<()> {
    let (_folder, mut ctl, id) = rolled_chord()?;
    ctl.set_tempo(120.)?;
    ctl.insert_note(&clip(&ctl, id), 240, 60, 1, 77)?;
    ctl.trim_clip(id, rizz_core::edit::TrimEdge::End, 500 - BAR)?;
    ctl.change_midi(&clip(&ctl, id), "Sparse patch fixture", |grid| {
        // Classic presets have no patch. Exercise a real sparse edit.
        let preset = Tone::presets()
            .find(|tone| tone.patch().is_some_and(|patch| patch.attack != 137))
            .context("Missing editable synth preset")?;
        grid.fields[PATTERN]["midi"]["tone"] =
            json!({"preset":preset.name(), "patch":{"attack":137}});
        grid.fields["future"] = json!({"id":9007199254740993_u64});
        Ok(true)
    })?;
    let source = clip(&ctl, id);
    let before = ctl.project().clone();
    let depth = ctl.undo_stack().undo_len();
    let group = [3, 0, 4, 2];
    let grid = DocumentController::midi_grid(&source)?;
    // The trimmed E sounds for 237 ticks; the two Cs share an onset but
    // have independent lengths. The unselected C at 720 is archived.
    assert_eq!(
        grid.staccato_plan(&group, ctl.midi_window(&source), 50)?,
        [
            note(263, 118, 64, 90),
            note(287, 90, 67, 122),
            note(240, 1, 60, 77),
            note(240, 130, 60, 4),
        ]
    );
    for invalid in [&[][..], &[2, 2], &[2, 1], &[2, 5]] {
        assert!(ctl.staccato_notes(&source, invalid, 50).is_err());
    }
    for percent in [0, 100, 255] {
        assert!(ctl.staccato_notes(&source, &group, percent).is_err());
    }
    assert_eq!(ctl.staccato_notes(&source, &[4], 1)?, 0);
    assert!(Arc::ptr_eq(&before, ctl.project()));
    assert_eq!(ctl.staccato_notes(&source, &group, 50)?, 3);
    let result = clip(&ctl, id);
    let mut expected = grid.fields;
    for (index, duration) in [(0usize, 90), (2, 130), (3, 118)] {
        expected[PATTERN]["midi"]["notes"][index]["duration"] = json!(duration);
    }
    assert_eq!(DocumentController::midi_grid(&result)?.fields, expected);
    assert!(ctl.staccato_notes(&source, &group, 50).is_err());
    assert_eq!(ctl.undo_stack().undo_len(), depth + 1);
    assert!(ctl.undo()? && Arc::ptr_eq(&before, ctl.project()));
    assert!(ctl.redo()? && Arc::ptr_eq(&result, &clip(&ctl, id)));
    Ok(())
}

#[test]
fn legato_uses_unselected_attacks_and_keeps_doubles_and_archives() -> Result<()> {
    let (_folder, mut ctl, id) = rolled_chord()?;
    // Existing short C starts at 240; double it with a long overlapping C.
    // Both must end at 720, ignoring intervening E and G attacks.
    ctl.insert_note(&clip(&ctl, id), 240, 60, 900, 88)?;
    let source = clip(&ctl, id);
    let before = ctl.project().clone();
    let depth = ctl.undo_stack().undo_len();
    let group = [4, 0, 2, 3];
    assert_eq!(ctl.legato_notes(&source, &group)?, 2);
    let result = clip(&ctl, id);
    let expected = [
        note(287, 180, 67, 122),
        note(720, 480, 60, 85),
        note(240, 480, 60, 4),
        note(263, 240, 64, 90),
        note(240, 480, 60, 88),
    ];
    assert_eq!(DocumentController::midi_grid(&result)?.notes, expected);
    assert_eq!(ctl.legato_notes(&result, &group)?, 0);
    assert!(ctl.legato_notes(&source, &group).is_err());
    assert_eq!(ctl.undo_stack().undo_len(), depth + 1);
    let reopened = DocumentController::open(ctl.save_copy()?, true)?;
    assert_eq!(
        DocumentController::midi_grid(&clip(&reopened, id))?.notes,
        expected
    );
    assert!(ctl.undo()?);
    assert!(Arc::ptr_eq(&before, ctl.project()));
    ctl.trim_clip(id, rizz_core::edit::TrimEdge::End, 720 - BAR)?;
    let trimmed = clip(&ctl, id);
    let cut = ctl.project().clone();
    // The target starts precisely at the exclusive end: no audible successor.
    assert_eq!(ctl.legato_notes(&trimmed, &group)?, 0);
    assert!(ctl.legato_notes(&trimmed, &[2, 1]).is_err());
    assert!(Arc::ptr_eq(&cut, ctl.project()));
    Ok(())
}

#[test]
fn exact_length_respects_slipped_release_and_rejects_archived_members() -> Result<()> {
    let (_folder, mut ctl, id) = rolled_chord()?;
    ctl.trim_clip(id, rizz_core::edit::TrimEdge::End, 600 - BAR)?;
    ctl.slip_clip(id, 100)?;
    let source = clip(&ctl, id);
    let original = ctl.project().clone();
    // 100..700, with 287 the latest of three selected attacks.
    for (group, ticks) in [
        (CHORD, 414),
        (&[0, 1][..], 10),
        (&[3, 3][..], 120),
        (CHORD, i64::MAX),
    ] {
        assert!(ctl.set_note_lengths(&source, group, ticks).is_err());
        assert!(Arc::ptr_eq(&original, ctl.project()));
    }
    ctl.set_note_lengths(&source, CHORD, 413)?;
    let result = clip(&ctl, id);
    assert_eq!(
        DocumentController::midi_grid(&result)?.notes,
        [
            note(287, 413, 67, 122),
            note(720, 480, 60, 85),
            note(240, 413, 60, 4),
            note(263, 413, 64, 90)
        ]
    );
    ctl.set_note_lengths(&result, CHORD, 413)?;
    assert!(ctl.undo()?);
    assert!(Arc::ptr_eq(&original, ctl.project()));
    Ok(())
}

#[test]
fn rolled_chord_keeps_its_timing_and_order_in_one_undo_step() -> Result<()> {
    let (_folder, mut ctl, id) = rolled_chord()?;
    let before = clip(&ctl, id);
    let up = MidiTransform {
        ticks: 240,
        semitones: 2,
        length: 60,
        velocity: 10,
    };
    ctl.transform_notes(&before, CHORD, up)?;
    let raised = clip(&ctl, id);
    assert_eq!(
        DocumentController::midi_grid(&raised)?.notes,
        [
            note(527, 240, 69, 127),
            note(720, 480, 60, 85),
            note(480, 420, 62, 14),
            note(503, 300, 66, 100),
        ]
    );
    assert!(ctl.undo()?);
    assert!(Arc::ptr_eq(&before, &clip(&ctl, id)));
    assert!(ctl.redo()?);
    assert!(Arc::ptr_eq(&raised, &clip(&ctl, id)));

    let down = MidiTransform {
        ticks: -257,
        semitones: -5,
        length: -90,
        velocity: -20,
    };
    ctl.transform_notes(&raised, CHORD, down)?;
    assert_eq!(
        DocumentController::midi_grid(&clip(&ctl, id))?.notes,
        [
            note(270, 150, 64, 107),
            note(720, 480, 60, 85),
            note(223, 330, 57, 1),
            note(246, 210, 61, 80),
        ]
    );
    Ok(())
}

#[test]
fn rejected_transforms_preserve_the_exact_clip_and_redo() -> Result<()> {
    let (_folder, mut ctl, id) = rolled_chord()?;
    let source = clip(&ctl, id);
    ctl.set_note_velocity(&source, 0, 99)?;
    let stale = clip(&ctl, id);
    assert!(ctl.undo()?);
    let before = ctl.project().clone();
    let zero = MidiTransform::default();
    let step = MidiTransform { ticks: 240, ..zero };
    assert!(ctl.transform_notes(&stale, CHORD, step).is_err());
    for indices in [&[][..], &[0, 3, 0], &[2, usize::MAX]] {
        assert!(ctl.transform_notes(&source, indices, step).is_err());
    }
    // Only the last selected attack collides with the unselected C at 720.
    for ticks in [480, -241, 3241, i64::MIN, i64::MAX] {
        let delta = MidiTransform { ticks, ..zero };
        assert!(
            ctl.transform_notes(&source, CHORD, delta).is_err(),
            "ticks {ticks}"
        );
    }
    for length in [-180, 3241, i64::MIN, i64::MAX] {
        let delta = MidiTransform { length, ..zero };
        assert!(
            ctl.transform_notes(&source, CHORD, delta).is_err(),
            "length {length}"
        );
    }
    for semitones in [-61, 61, i16::MIN, i16::MAX] {
        let delta = MidiTransform { semitones, ..zero };
        assert!(
            ctl.transform_notes(&source, CHORD, delta).is_err(),
            "semitones {semitones}"
        );
    }
    assert!(Arc::ptr_eq(&source, &clip(&ctl, id)));
    assert!(Arc::ptr_eq(&before, ctl.project()));
    assert!(ctl.redo()?);
    assert!(Arc::ptr_eq(&stale, &clip(&ctl, id)));
    Ok(())
}

#[test]
fn extreme_velocity_deltas_clamp_without_overflow() -> Result<()> {
    let (_folder, mut ctl, id) = rolled_chord()?;
    for (velocity, expected) in [(i16::MAX, 127), (i16::MIN, 1)] {
        let delta = MidiTransform {
            velocity,
            ..Default::default()
        };
        ctl.transform_notes(&clip(&ctl, id), CHORD, delta)?;
        let notes = DocumentController::midi_grid(&clip(&ctl, id))?.notes;
        assert_eq!(
            notes.iter().map(|n| n.velocity).collect::<Vec<_>>(),
            [expected, 85, expected, expected]
        );
    }
    Ok(())
}
