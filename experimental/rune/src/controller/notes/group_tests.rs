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

#[test]
fn invert_notes_reflects_pitches_recovers_on_double_apply_and_preserves_metadata_across_reopen()
-> Result<()> {
    let (_folder, mut ctl, id) = rolled_chord()?;
    // Attach an unknown sibling passthrough field to verify exact preservation.
    {
        let doc = ctl.project().clone();
        let mut tracks = doc.tracks().to_vec();
        let mut clips = tracks[0].clips().to_vec();
        let target = clips.iter_mut().find(|c| c.id() == id).unwrap();
        let mut fields: Value =
            serde_json::from_str(target.passthrough().as_json().unwrap_or("{}"))?;
        fields["org.example.custom"] = json!({"tag": "keep-me", "count": 42});
        *target = Arc::new(
            (**target)
                .clone()
                .with_passthrough(Passthrough::from_json(fields.to_string())),
        );
        tracks[0] = Arc::new((*tracks[0]).clone().with_clips(clips));
        ctl.commit_midi(
            Arc::new((*doc).clone().with_tracks(tracks)),
            "Attach passthrough",
        )?;
    }

    let source = clip(&ctl, id);
    let before = ctl.project().clone();
    let depth = ctl.undo_stack().undo_len();
    let original_grid = DocumentController::midi_grid(&source)?;

    // Selected CHORD = [3, 0, 2]: keys 64, 67, 60; unselected [1] at tick 720 key 60.
    // Invert about pivot 60: 67 -> 53, 60 -> 60, 64 -> 56; unselected [1] stays 60.
    let changed = ctl.invert_notes(&source, CHORD, 60)?;
    assert_eq!(changed, 2);
    assert_eq!(ctl.undo_stack().undo_len(), depth + 1);

    let inverted_clip = clip(&ctl, id);
    let inverted_grid = DocumentController::midi_grid(&inverted_clip)?;
    assert_eq!(
        inverted_grid.notes,
        [
            note(287, 180, 53, 122),
            note(720, 480, 60, 85),
            note(240, 360, 60, 4),
            note(263, 240, 56, 90),
        ]
    );
    assert_eq!(
        inverted_grid.fields["org.example.custom"],
        json!({"tag": "keep-me", "count": 42})
    );

    // Cold reopen of inverted state preserves exact pitches and unknown metadata.
    let reopened = DocumentController::open(ctl.save_copy()?, true)?;
    let reopened_grid = DocumentController::midi_grid(&clip(&reopened, id))?;
    assert_eq!(reopened_grid.notes, inverted_grid.notes);
    assert_eq!(
        reopened_grid.fields["org.example.custom"],
        json!({"tag": "keep-me", "count": 42})
    );

    // Apply twice about the same pivot recovers exact pitches, timing, rests, velocities, order.
    let second_changed = ctl.invert_notes(&inverted_clip, CHORD, 60)?;
    assert_eq!(second_changed, 2);
    assert_eq!(ctl.undo_stack().undo_len(), depth + 2);
    let recovered_grid = DocumentController::midi_grid(&clip(&ctl, id))?;
    assert_eq!(recovered_grid.notes, original_grid.notes);
    assert_eq!(
        recovered_grid.fields["org.example.custom"],
        json!({"tag": "keep-me", "count": 42})
    );

    // Undo / redo traverse exact single-step boundaries.
    assert!(ctl.undo()?);
    assert_eq!(
        DocumentController::midi_grid(&clip(&ctl, id))?.notes,
        inverted_grid.notes
    );
    assert!(ctl.undo()?);
    assert!(Arc::ptr_eq(&before, ctl.project()));
    assert!(ctl.redo()?);
    assert_eq!(
        DocumentController::midi_grid(&clip(&ctl, id))?.notes,
        inverted_grid.notes
    );
    assert!(ctl.redo()?);
    assert_eq!(
        DocumentController::midi_grid(&clip(&ctl, id))?.notes,
        original_grid.notes
    );
    Ok(())
}

#[test]
fn invert_notes_refuses_overflow_collision_noop_and_guards_atomically() -> Result<()> {
    let (_folder, mut ctl, id) = rolled_chord()?;
    // Add a stationary note at tick 263 key 56 so inverting index 3 (tick 263 key 64) about 60 collides.
    ctl.insert_note(&clip(&ctl, id), 263, 56, 120, 77)?;
    // Create a redo entry so we verify refusals and no-ops preserve redo and exact Arc/revision.
    let source = clip(&ctl, id);
    ctl.set_note_velocity(&source, 0, 99)?;
    let stale = clip(&ctl, id);
    assert!(ctl.undo()?);

    let before = ctl.project().clone();
    let rev = ctl.document_revision();
    let undo_len = ctl.undo_stack().undo_len();
    let redo_len = ctl.undo_stack().redo_len();
    assert_eq!(redo_len, 1);

    // Stale clip Arc rejected.
    assert!(ctl.invert_notes(&stale, CHORD, 62).is_err());
    // Invalid selection indices rejected.
    for bad in [&[][..], &[0, 3, 0], &[2, usize::MAX]] {
        assert!(ctl.invert_notes(&source, bad, 62).is_err());
    }
    // Pivot out of 0..=127 rejected.
    assert!(ctl.invert_notes(&source, CHORD, 128).is_err());
    // Overflow below 0 (key 67 about pivot 30 -> -7) and above 127 (key 60 about pivot 95 -> 130).
    assert!(ctl.invert_notes(&source, CHORD, 30).is_err());
    assert!(ctl.invert_notes(&source, CHORD, 95).is_err());
    // Same-onset unison collision with unselected stationary note (tick 263, key 64 -> 56).
    let collision = ctl.invert_notes(&source, CHORD, 60).unwrap_err();
    assert!(collision.to_string().contains("collide"), "{collision}");

    // Pure no-op: single selected note at key 60 about pivot 60 preserves Arc, revision, redo.
    assert_eq!(ctl.invert_notes(&source, &[2], 60)?, 0);

    assert!(Arc::ptr_eq(&source, &clip(&ctl, id)));
    assert!(Arc::ptr_eq(&before, ctl.project()));
    assert_eq!(ctl.document_revision(), rev);
    assert_eq!(ctl.undo_stack().undo_len(), undo_len);
    assert_eq!(ctl.undo_stack().redo_len(), redo_len);

    // Existing selected doubles move together cleanly (bijective).
    assert!(ctl.redo()?);
    let current = clip(&ctl, id);
    // Insert a selected double at tick 287 key 67, then invert both together about pivot 62 -> 57.
    let double_idx = DocumentController::midi_grid(&current)?.notes.len();
    {
        let mut grid = DocumentController::midi_grid(&current)?;
        grid.notes.push(note(287, 180, 67, 110));
        let updated = grid.write(&current)?;
        let doc = ctl.project().clone();
        let mut tracks = doc.tracks().to_vec();
        let mut clips = tracks[0].clips().to_vec();
        *clips.iter_mut().find(|c| c.id() == id).unwrap() = updated;
        tracks[0] = Arc::new((*tracks[0]).clone().with_clips(clips));
        ctl.commit_midi(Arc::new((*doc).clone().with_tracks(tracks)), "Add double")?;
    }
    let with_double = clip(&ctl, id);
    assert_eq!(ctl.invert_notes(&with_double, &[0, double_idx], 62)?, 2);
    let after_double = DocumentController::midi_grid(&clip(&ctl, id))?;
    assert_eq!(after_double.notes[0].key, 57);
    assert_eq!(after_double.notes[double_idx].key, 57);

    // Locked, linked, and frozen guards refuse atomically.
    for (flag, val) in [
        ("locked", json!(true)),
        ("org.rizzdaw.link", json!({"group": 1})),
    ] {
        let cur = clip(&ctl, id);
        let mut fields: Value = serde_json::from_str(cur.passthrough().as_json().unwrap_or("{}"))?;
        fields[flag] = val;
        let guarded = Arc::new(
            (*cur)
                .clone()
                .with_passthrough(Passthrough::from_json(fields.to_string())),
        );
        let doc = ctl.project().clone();
        let mut tracks = doc.tracks().to_vec();
        let mut clips = tracks[0].clips().to_vec();
        *clips.iter_mut().find(|c| c.id() == id).unwrap() = guarded;
        tracks[0] = Arc::new((*tracks[0]).clone().with_clips(clips));
        ctl.commit_midi(Arc::new((*doc).clone().with_tracks(tracks)), "Guard clip")?;
        let guarded_doc = ctl.project().clone();
        let guarded_clip = clip(&ctl, id);
        assert!(ctl.invert_notes(&guarded_clip, &[0], 62).is_err(), "{flag}");
        assert!(Arc::ptr_eq(&guarded_doc, ctl.project()), "{flag}");
        assert!(ctl.undo()?);
    }

    let track_id = ctl.project().tracks()[0].id();
    ctl.freeze_track(track_id)?;
    let frozen_doc = ctl.project().clone();
    let frozen_clip = clip(&ctl, id);
    assert!(ctl.invert_notes(&frozen_clip, &[0], 62).is_err());
    assert!(Arc::ptr_eq(&frozen_doc, ctl.project()));
    Ok(())
}

#[test]
fn invert_notes_numerical_render_preserves_timing_rests_and_recovers_exact_pcm() -> Result<()> {
    let dir = std::env::temp_dir().join(format!("invert-render-{}", ClipId::new()));
    fs::create_dir(&dir)?;
    let folder = Folder(dir);
    let path = DocumentController::create(&folder.0.join("InvertRender.rizz"))?;
    let mut ctl = DocumentController::open(path, true)?;
    let id = ctl.append_midi(ctl.project().tracks()[0].id())?;
    let notes = [
        note(0, 480, 72, 100),   // C5 -> C3 (48)
        note(1440, 480, 67, 95), // G4 -> F3 (53)
        note(2880, 480, 64, 90), // E4 -> G#3 (56)
    ];
    assert_eq!(ctl.paste_notes(&clip(&ctl, id), &notes, 0)?, 0..3);

    let wav_before = folder.0.join("before.wav");
    let wav_after1 = folder.0.join("after1.wav");
    let wav_after2 = folder.0.join("after2.wav");

    use crate::controller::export::{WavDepth, WavRange};
    ctl.export_wav_to(&wav_before, WavRange::Song, WavDepth::Float32)?;
    assert_eq!(ctl.invert_notes(&clip(&ctl, id), &[0, 1, 2], 60)?, 3);
    ctl.export_wav_to(&wav_after1, WavRange::Song, WavDepth::Float32)?;
    assert_eq!(ctl.invert_notes(&clip(&ctl, id), &[0, 1, 2], 60)?, 3);
    ctl.export_wav_to(&wav_after2, WavRange::Song, WavDepth::Float32)?;

    let b0 = fs::read(&wav_before)?;
    let b1 = fs::read(&wav_after1)?;
    let b2 = fs::read(&wav_after2)?;

    // Exact bit-for-bit PCM recovery after applying inversion twice.
    assert_eq!(b0.len(), b2.len());
    assert_eq!(b0, b2, "double inversion must recover bit-exact WAV PCM");
    assert_ne!(b0, b1, "first inversion must change rendered audio");

    fn wav_mono_f32(bytes: &[u8]) -> (u32, Vec<f32>) {
        assert_eq!(&bytes[0..4], b"RIFF");
        let channels = u16::from_le_bytes([bytes[22], bytes[23]]) as usize;
        let rate = u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]);
        let mut pos = 12;
        while pos + 8 <= bytes.len() {
            let len = u32::from_le_bytes([
                bytes[pos + 4],
                bytes[pos + 5],
                bytes[pos + 6],
                bytes[pos + 7],
            ]) as usize;
            if &bytes[pos..pos + 4] == b"data" {
                let pcm = &bytes[pos + 8..pos + 8 + len];
                let frames = pcm.len() / (4 * channels);
                let mut mono = Vec::with_capacity(frames);
                for f in 0..frames {
                    let mut sum = 0.0f32;
                    for ch in 0..channels {
                        let off = (f * channels + ch) * 4;
                        sum += f32::from_le_bytes([
                            pcm[off],
                            pcm[off + 1],
                            pcm[off + 2],
                            pcm[off + 3],
                        ]);
                    }
                    mono.push(sum / channels as f32);
                }
                return (rate, mono);
            }
            pos += 8 + len + (len % 2);
        }
        panic!("missing data chunk");
    }

    let (rate, s0) = wav_mono_f32(&b0);
    let (rate1, s1) = wav_mono_f32(&b1);
    assert_eq!(rate, rate1);
    assert_eq!(s0.len(), s1.len());

    let diff_rms = (s0
        .iter()
        .zip(&s1)
        .map(|(a, b)| {
            let d = f64::from(*a - *b);
            d * d
        })
        .sum::<f64>()
        / s0.len() as f64)
        .sqrt();
    assert!(
        diff_rms > 1e-3,
        "expected audible pitch change, diff_rms={diff_rms}"
    );

    // Verify attack onset timing, rest silence, and lower zero-crossing pitch per note.
    let map = rizz_core::ConstantTempoMap::new(ctl.project().tempo(), rate)?;
    let onset_frame = |samples: &[f32], expected: usize| -> usize {
        let lo = expected.saturating_sub(64);
        let hi = (expected + 1024).min(samples.len());
        (lo..hi)
            .find(|&i| samples[i].abs() > 1e-3)
            .expect("audible attack")
    };
    let rms = |slice: &[f32]| -> f64 {
        (slice
            .iter()
            .map(|&x| f64::from(x) * f64::from(x))
            .sum::<f64>()
            / slice.len() as f64)
            .sqrt()
    };
    let zcr_hz = |slice: &[f32]| -> f64 {
        let crossings = slice
            .windows(2)
            .filter(|w| (w[0] <= 0.0 && w[1] > 0.0) || (w[0] >= 0.0 && w[1] < 0.0))
            .count();
        crossings as f64 * rate as f64 / (2.0 * slice.len() as f64)
    };

    println!(
        "RENDER_SUMMARY rate={rate} frames={} bytes_before={} bytes_after1={} bytes_after2={} diff_rms={diff_rms:.6} exact_recovery={}",
        s0.len(),
        b0.len(),
        b1.len(),
        b2.len(),
        b0 == b2
    );
    for tick in [0i64, 1440, 2880] {
        let start = map.ticks_to_samples(Ticks(tick)).get() as usize;
        let a0 = onset_frame(&s0, start);
        let a1 = onset_frame(&s1, start);
        assert!(
            a0.abs_diff(a1) <= 16,
            "attack onset drifted at tick {tick}: before={a0} after1={a1}"
        );
        let sustain_lo = start + (rate as usize / 25);
        let sustain_hi = start + (rate as usize / 5);
        let f0 = zcr_hz(&s0[sustain_lo..sustain_hi]);
        let f1 = zcr_hz(&s1[sustain_lo..sustain_hi]);
        println!(
            "RENDER_NOTE tick={tick} onset_before={a0} onset_after1={a1} zcr_before_hz={f0:.1} zcr_after1_hz={f1:.1}"
        );
        assert!(
            f1 < f0 * 0.85,
            "expected inverted pitch to drop at tick {tick}: before={f0:.1}Hz after1={f1:.1}Hz"
        );
    }

    // Rest windows just before notes 1 and 2 stay quiet in both renders.
    for rest_end_tick in [1440i64, 2880] {
        let hi = map.ticks_to_samples(Ticks(rest_end_tick)).get() as usize;
        let lo = hi.saturating_sub(rate as usize / 10);
        let r0 = rms(&s0[lo..hi]);
        let r1 = rms(&s1[lo..hi]);
        println!("RENDER_REST before_tick={rest_end_tick} rms_before={r0:.6} rms_after1={r1:.6}");
        assert!(
            r0 < 0.02 && r1 < 0.02,
            "rest not quiet before tick {rest_end_tick}: r0={r0} r1={r1}"
        );
    }
    Ok(())
}
