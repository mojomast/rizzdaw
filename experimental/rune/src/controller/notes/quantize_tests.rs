use super::{tests::Folder, *};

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

fn phrase(notes: &[Note]) -> Result<(Folder, DocumentController, ClipId)> {
    let dir = Folder(std::env::temp_dir().join(format!("quantize-{}", ClipId::new())));
    fs::create_dir(&dir.0)?;
    let path = DocumentController::create(&dir.0.join("Phrase.rizz"))?;
    let mut ctl = DocumentController::open(path, true)?;
    let id = ctl.append_midi(ctl.project().tracks()[0].id())?;
    let first = notes.iter().map(|n| n.start).min().unwrap();
    ctl.paste_notes(&clip(&ctl, id), notes, first)?;
    Ok((dir, ctl, id))
}

#[test]
fn placement_rejects_partial_timing_edits_without_losing_redo_or_hidden_notes() -> Result<()> {
    use rizz_core::edit::TrimEdge;

    let notes = [
        note(260, 60, 60, 80),
        note(690, 70, 62, 90), // Snap to 720 would release at 790.
        note(80, 10, 64, 70),  // Before the slipped origin.
        note(755, 40, 65, 60), // Tail extends beyond the placement.
    ];
    let (_dir, mut ctl, id) = phrase(&notes)?;
    ctl.trim_clip(id, TrimEdge::End, 660 - BAR)?;
    ctl.slip_clip(id, 100)?;
    let source = clip(&ctl, id);
    assert_eq!(ctl.midi_window(&source), 100..760);
    let placement = ctl.midi_placement(&source).unwrap();
    let origin = source.start().get();
    assert_eq!(placement.seek_tick(260, 60), Some(origin + 160));
    assert_eq!(placement.seek_tick(80, 20), None);
    assert_eq!(placement.seek_tick(80, 21), Some(origin));
    assert_eq!(placement.seek_tick(760, 1), None);
    assert!(!placement.played(690, 70).unwrap().1);
    assert!(placement.played(755, 40).unwrap().1);
    let before = ctl.project().clone();
    ctl.set_note_velocity(&source, 2, 99)?;
    assert!(ctl.undo()?);
    let depth = ctl.undo_stack().undo_len();
    for delta in [
        MidiTransform {
            ticks: 1,
            ..Default::default()
        },
        MidiTransform {
            length: 1,
            ..Default::default()
        },
    ] {
        assert!(ctl.transform_notes(&source, &[0, 1], delta).is_err());
    }
    assert!(ctl.move_note(&source, 0, 99, 60).is_err());
    assert!(ctl.resize_note(&source, 1, 71).is_err());
    assert!(ctl.quantize_notes(&source, &[0, 1], 100).is_err());
    assert!(ctl.quantize_midi(&source).is_err());
    assert!(Arc::ptr_eq(&before, ctl.project()));
    assert_eq!(ctl.undo_stack().undo_len(), depth);
    assert!(ctl.redo()?);
    let mut expected = notes;
    expected[2].velocity = 99;
    assert_eq!(
        DocumentController::midi_grid(&clip(&ctl, id))?.notes,
        expected
    );
    assert!(ctl.undo()?);

    // Shortening to release exactly on tick 760 after Snap is legal. The
    // full-pattern operation must not pull either archived edge into view.
    ctl.resize_note(&source, 1, 40)?;
    ctl.quantize_midi(&clip(&ctl, id))?;
    let mut snapped = notes;
    snapped[0].start = 240;
    snapped[1] = note(720, 40, 62, 90);
    let reopened = DocumentController::open(ctl.save_copy()?, true)?;
    assert_eq!(reopened.midi_window(&clip(&reopened, id)), 100..760);
    assert_eq!(
        DocumentController::midi_grid(&clip(&reopened, id))?.notes,
        snapped
    );
    assert_eq!(ctl.undo_stack().undo_len(), depth + 2);
    Ok(())
}

#[test]
fn quantize_selection_rounds_both_ways_on_the_current_grid() -> Result<()> {
    let notes = [
        note(373, 91, 60, 80),
        note(47, 311, 70, 1), // Unselected, off grid.
        note(267, 73, 64, 127),
        note(480, 217, 67, 94), // Halfway between 320 and 640.
    ];
    let (_dir, mut ctl, id) = phrase(&notes)?;
    ctl.set_midi_step(&clip(&ctl, id), 320)?;
    let source = clip(&ctl, id);
    for (strength, starts) in [(100, [320, 47, 320, 640]), (50, [346, 47, 294, 560])] {
        ctl.quantize_notes(&source, &[3, 0, 2], strength)?;
        let mut expected = notes;
        for (n, start) in expected.iter_mut().zip(starts) {
            n.start = start;
        }
        assert_eq!(
            DocumentController::midi_grid(&clip(&ctl, id))?.notes,
            expected
        );
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(&source, &clip(&ctl, id)));
    }
    Ok(())
}

#[test]
fn quantize_rejects_invalid_batches_and_no_ops_preserve_redo() -> Result<()> {
    let (_dir, mut ctl, id) = phrase(&[
        note(200, 97, 60, 88),
        note(220, 48, 60, 90),
        note(3540, 300, 65, 70), // Moving to 3600 would truncate the tail.
        note(3839, 1, 67, 100),
    ])?;
    let source = clip(&ctl, id);
    let track = ctl.project().tracks()[0].id();
    ctl.set_track_locked(track, true)?;
    assert!(ctl.quantize_notes(&source, &[0], 100).is_err());
    assert!(ctl.undo()?);
    // At half strength the second note vacates the first one's destination.
    ctl.quantize_notes(&source, &[0, 1], 50)?;
    let moved = clip(&ctl, id);
    assert!(ctl.undo()?);
    let before = ctl.project().clone();
    assert!(ctl.quantize_notes(&moved, &[0], 100).is_err());
    for strength in [0, 101] {
        assert!(ctl.quantize_notes(&source, &[0], strength).is_err());
    }
    for indices in [
        &[][..],
        &[0, 0],
        &[0, usize::MAX],
        &[0, 1],
        &[0, 2],
        &[0, 3],
    ] {
        assert!(ctl.quantize_notes(&source, indices, 100).is_err());
    }
    assert!(ctl.quantize_notes(&source, &[0], 50).is_err()); // Stationary 220.
    ctl.quantize_notes(&source, &[0, 1], 1)?; // Both movements round to zero.
    assert!(Arc::ptr_eq(&before, ctl.project()));
    assert!(ctl.redo()?);
    assert!(Arc::ptr_eq(&moved, &clip(&ctl, id)));
    Ok(())
}

#[test]
fn quantize_all_keeps_terminal_chord_and_doubles_together() -> Result<()> {
    use rizz_core::edit::TrimEdge;

    // Unsorted, including a doubled pitch. The short tones could move
    // forward to 3600, but that would cut 60 ticks off the longest voice.
    let notes = [
        note(3540, 40, 64, 72),
        note(201, 50, 55, 88),
        note(3540, 300, 60, 109),
        note(3540, 90, 60, 93),
    ];
    let (_dir, mut ctl, id) = phrase(&notes)?;
    let before = ctl.project().clone();
    ctl.quantize_midi(&clip(&ctl, id))?;
    let mut expected = notes;
    for (n, start) in expected.iter_mut().zip([3360, 240, 3360, 3360]) {
        n.start = start;
    }
    assert_eq!(
        DocumentController::midi_grid(&clip(&ctl, id))?.notes,
        expected
    );
    assert!(ctl.undo()?);
    assert!(Arc::ptr_eq(&before, ctl.project()));

    // A trim through one sustain pins only that chord. The independent
    // attack still moves and every archived release is preserved.
    ctl.trim_clip(id, TrimEdge::End, -1)?;
    ctl.quantize_midi(&clip(&ctl, id))?;
    let mut pinned = notes;
    pinned[1].start = 240;
    assert_eq!(
        DocumentController::midi_grid(&clip(&ctl, id))?.notes,
        pinned
    );
    assert!(ctl.undo()? && ctl.undo()?);

    // Only the short voice collides at the shared destination. The whole
    // operation, including the independent attack, must roll back.
    ctl.insert_note(&clip(&ctl, id), 3360, 64, 40, 92)?;
    let blocked = ctl.project().clone();
    let err = ctl.quantize_midi(&clip(&ctl, id)).unwrap_err();
    assert!(err.to_string().contains("already starts"), "{err}");
    assert!(Arc::ptr_eq(&blocked, ctl.project()));
    Ok(())
}

#[test]
fn quantize_pattern_rejects_new_unisons_even_with_stationary_trimmed_tails() -> Result<()> {
    use rizz_core::edit::TrimEdge;
    for other in [note(255, 10, 60, 80), note(240, 140, 60, 80)] {
        let moving = note(201, 40, 60, 90);
        for pair in [[other, moving], [moving, other]] {
            let (_dir, mut ctl, id) = phrase(&pair)?;
            ctl.trim_clip(id, TrimEdge::End, 320 - BAR)?;
            let before = ctl.project().clone();
            let depth = ctl.undo_stack().undo_len();
            let err = ctl.quantize_midi(&clip(&ctl, id)).unwrap_err();
            assert!(err.to_string().contains("already starts"), "{err}");
            assert!(Arc::ptr_eq(&before, ctl.project()));
            assert_eq!(ctl.undo_stack().undo_len(), depth);
        }
    }
    let phrase_notes = [
        note(201, 40, 60, 90),
        note(201, 55, 60, 80),
        note(255, 10, 61, 70),
    ];
    let (_dir, mut ctl, id) = phrase(&phrase_notes)?;
    ctl.quantize_midi(&clip(&ctl, id))?;
    assert_eq!(
        DocumentController::midi_grid(&clip(&ctl, id))?.notes,
        phrase_notes.map(|p| Note { start: 240, ..p })
    );
    assert!(ctl.undo()?);
    assert_eq!(
        DocumentController::midi_grid(&clip(&ctl, id))?.notes,
        phrase_notes
    );
    Ok(())
}

#[test]
fn quantize_keeps_existing_doubles() -> Result<()> {
    let (_dir, mut ctl, id) = phrase(&[note(201, 51, 60, 80), note(201, 83, 60, 97)])?;
    ctl.quantize_notes(&clip(&ctl, id), &[1, 0], 100)?;
    let doubled = clip(&ctl, id);
    assert_eq!(
        DocumentController::midi_grid(&doubled)?.notes,
        [note(240, 51, 60, 80), note(240, 83, 60, 97)]
    );
    ctl.quantize_notes(&doubled, &[0], 100)?;
    assert!(Arc::ptr_eq(&doubled, &clip(&ctl, id)));
    Ok(())
}
