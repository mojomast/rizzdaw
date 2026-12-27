use super::super::super::write_pcm;
use super::*;

fn source(
    dir: &rizzdaw_cli::Staging,
    ctl: &mut DocumentController,
) -> Result<(ClipId, Vec<[f32; 2]>)> {
    let path = dir.path().join("Sparse.wav");
    let mut pcm = vec![[0.; 2]; 2400];
    for range in [63..136, 302..411, 2235..2400] {
        for i in range {
            pcm[i] = [(i + 1) as f32 / 4096., -((i % 13 + 1) as f32) / 16.];
        }
    }
    write_pcm(File::create_new(&path)?, 48_000, &pcm)?;
    let track = ctl.project().tracks()[0].id();
    Ok((ctl.import_audio(&path, track, 0)?, pcm))
}

// This recipe is supplied anew after Open. Only the ordinary clip, media
// identifiers and MIDI rows make the trip through the project file.
fn sparse(ctl: &DocumentController, id: ClipId, references: &[MidiNote]) -> Result<Arc<SliceBank>> {
    let mut draft = ctl.sampler_bank_draft(id, None)?;
    let mut cuts = std::array::from_fn(|_| None);
    cuts[0] = Some(63..136);
    cuts[2] = Some(302..411);
    cuts[15] = Some(2235..2400);
    draft.recut(cuts, [0; 16], references)?;
    let done = draft.prepare(ctl)?();
    Ok(Arc::new(draft.admit(ctl, id, None, references, done)?))
}

#[test]
fn rests_reserve_the_bank_span_while_an_ordinary_take_ends_at_the_last_played_bar() -> Result<()> {
    let (dir, mut ctl) = session()?;
    ctl.set_tempo(120.)?;
    let path = dir.path().join("Rest.wav");
    let mut pcm = vec![[0.; 2]; 192_000];
    pcm[0] = [0.5, -0.25];
    write_pcm(File::create_new(&path)?, 48_000, &pcm)?;
    let source = ctl.project().tracks()[0].id();
    let id = ctl.import_audio(&path, source, 0)?;
    let target = ctl.add_track("Trigger destination")?;
    let mut draft = ctl.sampler_bank_draft(id, None)?;
    let mut cuts = std::array::from_fn(|_| None);
    cuts[2] = Some(0..6_000);
    draft.recut(cuts, [0; 16], &[])?;
    let done = draft.prepare(&ctl)?();
    let bank = draft.admit(&ctl, id, None, &[], done)?;
    let placed = ctl.record_sampler_bank_groove(target, BAR_FIVE, &bank)?;
    let owner = ctl.project().track(target).unwrap();
    let clip = owner.clip(placed).unwrap();
    assert_eq!(clip.end(), Ticks(23_040));
    let grid = DocumentController::editable_midi_grid(owner, clip)?;
    assert_eq!(grid.notes.len(), 1);
    assert_eq!((grid.notes[0].key, grid.notes[0].duration), (62, 240));
    assert!(ctl.record_midi(target, 19_200, grid.notes.clone()).is_err());
    let ordinary = ctl.record_midi(target, 23_040, grid.notes)?;
    let cuts = std::array::from_fn(|i| i * 6000..(i + 1) * 6000);
    let longest = ctl.record_sampler_groove(target, 26_880, 48_000, 1_536_000, &cuts)?;
    let cold = DocumentController::open(ctl.save_copy()?, true)?;
    let track = cold.project().track(target).unwrap();
    assert_eq!(track.clip(placed).unwrap().end(), Ticks(23_040));
    assert_eq!(track.clip(ordinary).unwrap().end(), Ticks(26_880));
    assert_eq!(track.clip(longest).unwrap().end(), Ticks(88_320));
    Ok(())
}

#[test]
fn sparse_take_reconstructs_at_midi_edges_and_measures_both_channels() -> Result<()> {
    let (dir, mut ctl) = session()?;
    let (id, pcm) = source(&dir, &mut ctl)?;
    let bank = sparse(&ctl, id, &[])?;
    let target = ctl.add_track("Pad triggers")?;
    let before = ctl.project().clone();
    let take = ctl.record_sampler_bank_groove(target, BAR_FIVE, &bank)?;
    let recorded = ctl.project().clone();
    let owner = recorded.track(target).unwrap();
    let clip = owner.clip(take).unwrap();
    let grid = DocumentController::editable_midi_grid(owner, clip)?;
    let rows: Vec<_> = grid
        .notes
        .iter()
        .map(|n| (n.key, n.start, n.duration, n.velocity))
        .collect();
    assert_eq!(rows, [(60, 3, 2, 127), (62, 12, 4, 127), (75, 89, 7, 127)]);
    // Relative onset error +12, -2, -10; release error -11, -11, 0.
    for (index, span) in [384_075..384_125, 384_300..384_400, 386_225..386_400]
        .into_iter()
        .enumerate()
    {
        assert_eq!(ctl.note_span(clip, &[index])?.frames, span);
    }

    for (gate, first_end, second_end, changed) in [(false, 148, 409, 371), (true, 125, 400, 359)] {
        let job = ctl.sampler_groove_preview_job(target, take, bank.clone(), gate)?;
        let out = std::thread::spawn(job).join().unwrap()?;
        assert_eq!(out.len(), 96_000);
        // Independent expected PCM: cut lengths, never stretched to fill a
        // tick. Even the longer final gate cannot read beyond the last pad.
        let mut expected = vec![[0.; 2]; 96_000];
        expected[75..first_end].copy_from_slice(&pcm[63..63 + first_end - 75]);
        expected[300..second_end].copy_from_slice(&pcm[302..302 + second_end - 300]);
        expected[2225..2390].copy_from_slice(&pcm[2235..2400]);
        for (frame, (actual, reference)) in out.iter().zip(expected).enumerate() {
            assert_eq!(*actual, reference, "frame {frame}, gate={gate}");
        }
        // Against the *unquantized source*, count unequal stereo frames and
        // measure per-channel peak absolute error. The bar tail is all zero.
        let mut count = 0;
        let mut peak = [0_f32; 2];
        for (actual, original) in out.iter().zip(&pcm) {
            count += usize::from(actual != original);
            for c in 0..2 {
                peak[c] = peak[c].max((actual[c] - original[c]).abs());
            }
        }
        assert_eq!((count, peak), (changed, [0.5859375, 0.8125]));
    }
    assert!(Arc::ptr_eq(&recorded, ctl.project()));
    assert!(ctl.undo()?);
    assert!(Arc::ptr_eq(&before, ctl.project()));
    assert!(ctl.redo()?);
    assert!(Arc::ptr_eq(&recorded, ctl.project()));
    Ok(())
}

fn lookup(ctl: &DocumentController, track: TrackId, id: ClipId) -> Arc<rizz_core::Clip> {
    Arc::clone(ctl.project().track(track).unwrap().clip(id).unwrap())
}

#[test]
fn aligned_cuts_match_pcm_and_a_late_edit_only_extends_the_one_shot() -> Result<()> {
    let (dir, mut ctl) = session()?;
    let (id, pcm) = source(&dir, &mut ctl)?;
    let original = sparse(&ctl, id, &[])?;
    let mut ranges = original.ranges();
    ranges[0] = Some(50..150);
    ranges[2] = Some(300..425);
    ranges[15] = Some(2225..2400);
    let bank = Arc::new(original.recut(ranges, &[])?);
    let target = ctl.add_track("Aligned")?;
    let take = ctl.record_sampler_bank_groove(target, BAR_FIVE, &bank)?;
    for gate in [false, true] {
        let out = ctl.sampler_groove_preview_job(target, take, bank.clone(), gate)?()?;
        assert_eq!(&out[..2400], pcm.as_slice());
        assert!(out[2400..].iter().all(|frame| *frame == [0.; 2]));
    }

    ctl.resize_note(&lookup(&ctl, target, take), 2, 1)?;
    ctl.move_note(&lookup(&ctl, target, take), 2, 3839, 75)?;
    let shot = ctl.sampler_groove_preview_job(target, take, bank.clone(), false)?()?;
    let gate = ctl.sampler_groove_preview_job(target, take, bank, true)?()?;
    assert_eq!((shot.len(), gate.len()), (96_150, 96_000));
    assert_eq!(&shot[95_975..], &pcm[2225..]);
    assert_eq!(&gate[95_975..], &pcm[2225..2250]);
    Ok(())
}

#[test]
fn edited_retrigger_survives_cold_open_and_requires_an_explicit_kit() -> Result<()> {
    let (dir, mut ctl) = session()?;
    let (id, pcm) = source(&dir, &mut ctl)?;
    let track = ctl.project().tracks()[0].id();
    let media = lookup(&ctl, track, id).media();
    let bank = sparse(&ctl, id, &[])?;
    let target = ctl.add_track("Variation")?;
    let take = ctl.record_sampler_bank_groove(target, BAR_FIVE, &bank)?;
    let current = |ctl: &DocumentController| lookup(ctl, target, take);
    let backing = current(&ctl).media();
    assert_ne!(backing, media);
    ctl.move_note(&current(&ctl), 1, 4, 61)?;
    assert!(
        ctl.sampler_groove_preview_job(target, take, bank.clone(), true)
            .is_err()
    );
    assert!(ctl.undo()?);
    ctl.move_note(&current(&ctl), 1, 4, 60)?;
    ctl.set_note_velocity(&current(&ctl), 1, 64)?;
    ctl.resize_note(&current(&ctl), 1, 2)?;
    let expected = ctl.sampler_groove_preview_job(target, take, bank, true)?()?;
    assert_eq!(&expected[75..100], &pcm[63..88]);
    // The first press releases at 125, halfway through its replacement.
    for i in 0..50 {
        assert_eq!(expected[100 + i], pcm[63 + i].map(|v| v * (64. / 127.)));
    }
    assert_eq!(expected[150], [0.; 2]);
    let saved = dir.path().join("Variation.rizz");
    ctl.save_as(&saved)?;
    drop(ctl);
    let reopened = DocumentController::open(saved, true)?;
    assert!(!reopened.undo_stack().can_undo());
    assert_eq!(lookup(&reopened, track, id).media(), media);
    let clip = current(&reopened);
    assert_eq!(clip.media(), backing);
    let owner = reopened.project().track(target).unwrap();
    let grid = DocumentController::editable_midi_grid(owner, &clip)?;
    assert_eq!(
        grid.notes[1],
        MidiNote {
            start: 4,
            duration: 2,
            key: 60,
            velocity: 64
        }
    );
    assert_eq!(grid.notes[2].key, 75);
    let rebuilt = sparse(&reopened, id, &grid.notes)?;
    let replay = reopened.sampler_groove_preview_job(target, take, rebuilt, true)?()?;
    assert!(replay == expected);
    Ok(())
}

fn hit(start: i64, key: u8) -> MidiNote {
    MidiNote {
        start,
        duration: 1,
        key,
        velocity: 127,
    }
}

fn tail_bank(
    ctl: &DocumentController,
    id: ClipId,
    short: usize,
    long: usize,
    notes: &[MidiNote],
) -> Result<Arc<SliceBank>> {
    let mut draft = ctl.sampler_bank_draft(id, None)?;
    let mut cuts = std::array::from_fn(|_| None);
    cuts[0] = Some(63..63 + short);
    cuts[1] = Some(302..302 + long);
    cuts[2] = Some(450..450 + long); // independent, intentionally silent
    let mut groups = [0; 16];
    groups[..2].fill(1);
    draft.recut(cuts, groups, notes)?;
    let done = draft.prepare(ctl)?();
    Ok(Arc::new(draft.admit(ctl, id, None, notes, done)?))
}

#[test]
fn last_tick_choke_and_retrigger_size_only_surviving_one_shots() -> Result<()> {
    let (dir, mut ctl) = session()?;
    let (id, pcm) = source(&dir, &mut ctl)?;
    let target = ctl.add_track("Last tick")?;
    // Reverse chronological row order. The 51-frame hit would end one
    // frame past the bar, but the final 25-frame hit chokes it halfway.
    let notes = vec![hit(3839, 60), hit(3838, 61)];
    let take = ctl.record_midi(target, 0, notes.clone())?;
    let bank = tail_bank(&ctl, id, 25, 51, &notes)?;
    let preview = |ctl: &DocumentController| {
        ctl.sampler_groove_preview_job(target, take, bank.clone(), false)?()
    };
    let out = preview(&ctl)?;
    assert_eq!(out.len(), 96_000);
    assert!(out[..95_950].iter().all(|frame| *frame == [0.; 2]));
    assert_eq!(&out[95_950..95_975], &pcm[302..327]);
    assert_eq!(&out[95_975..], &pcm[63..88]);

    // Same-key retrigger restarts the entire slice at the second onset.
    ctl.move_note(&lookup(&ctl, target, take), 0, 3839, 61)?;
    let out = preview(&ctl)?;
    assert_eq!(out.len(), 96_026);
    assert_eq!(&out[95_975..], &pcm[302..353]);

    // At equal onsets the later row wins, even though its slice is shorter.
    ctl.move_note(&lookup(&ctl, target, take), 1, 3839, 60)?;
    let out = preview(&ctl)?;
    assert_eq!(out.len(), 96_000);
    assert_eq!(&out[95_975..], &pcm[63..88]);
    Ok(())
}

#[test]
fn one_shot_cap_accepts_a_choked_overrun_but_rejects_one_surviving_frame() -> Result<()> {
    let (dir, mut ctl) = session()?;
    ctl.set_tempo(61.44)?;
    let (id, pcm) = source(&dir, &mut ctl)?;
    let target = ctl.add_track("Preview limit")?;
    // At 48 kHz, 16 bars end at frame 3,000,000. The last two ticks
    // start at 2,999,902 and 2,999,951 on the absolute sample clock.
    let notes = vec![hit(61_438, 61), hit(61_439, 60)];
    let take = ctl.record_midi(target, 0, notes.clone())?;
    let bank = tail_bank(&ctl, id, 49, 99, &notes)?;
    let out = ctl.sampler_groove_preview_job(target, take, bank.clone(), false)?()?;
    assert_eq!(out.len(), 3_000_000);
    assert_eq!(&out[2_999_902..2_999_951], &pcm[302..351]);
    assert_eq!(&out[2_999_951..], &pcm[63..112]);
    drop(out);

    // An independent voice still needs its full tail, even for zero PCM.
    ctl.move_note(&lookup(&ctl, target, take), 0, 61_438, 62)?;
    let error = ctl
        .sampler_groove_preview_job(target, take, bank.clone(), false)
        .err()
        .expect("one frame beyond the cap");
    assert!(error.to_string().contains("3,000,000"), "{error}");
    assert!(
        ctl.sampler_groove_preview_job(target, take, bank, true)
            .is_ok()
    );
    Ok(())
}

#[test]
fn sparse_collapsed_gaps_and_pads_keep_the_original_pad_number_and_history() -> Result<()> {
    let (dir, mut ctl) = session()?;
    let (id, _) = source(&dir, &mut ctl)?;
    let bank = sparse(&ctl, id, &[])?;
    let target = ctl.add_track("Placement")?;
    let before = ctl.project().clone();
    let revision = ctl.document_revision();
    for (index, cut, reason) in [
        (0, 1..136, "Gap before pad 1"),
        (2, 137..411, "Gap before pad 3"),
        (2, 288..304, "Pad 3 disappears"),
    ] {
        let mut ranges = bank.ranges();
        ranges[index] = Some(cut);
        let bad = bank.recut(ranges, &[])?;
        let err = ctl
            .record_sampler_bank_groove(target, BAR_FIVE, &bad)
            .unwrap_err();
        assert!(err.to_string().contains(reason), "{err}");
    }
    assert!(Arc::ptr_eq(&before, ctl.project()));
    assert_eq!(revision, ctl.document_revision());
    Ok(())
}

#[test]
fn native_trigger_mapping_requires_current_admission_after_reselection() -> Result<()> {
    let (dir, mut ctl) = session()?;
    let (id, _) = source(&dir, &mut ctl)?;
    let mut draft = ctl.sampler_bank_draft(id, None)?;
    let mut cuts = std::array::from_fn(|_| None);
    cuts[0] = Some(0..100);
    draft.recut(cuts, [0; 16], &[])?;
    let done = draft.prepare(&ctl)?();
    let old = draft.admit(&ctl, id, None, &[], done)?;
    let notes = ctl.sampler_native_bank_groove_notes(0, &old, &draft)?;
    assert_eq!((notes[0].key, notes[0].duration), (60, 4));
    draft.cancel();
    assert!(
        ctl.sampler_native_bank_groove_notes(0, &old, &draft)
            .is_err()
    );
    let done = draft.prepare(&ctl)?();
    let new = draft.admit(&ctl, id, None, &[], done)?;
    assert_eq!(new.slice_id(60), old.slice_id(60));
    assert_eq!(new.ranges(), old.ranges());
    assert!(
        ctl.sampler_native_bank_groove_notes(0, &old, &draft)
            .is_err()
    );
    assert_eq!(
        ctl.sampler_native_bank_groove_notes(0, &new, &draft)?,
        notes
    );
    Ok(())
}

#[test]
fn native_sparse_projection_checks_the_cuts_without_double_rounding() -> Result<()> {
    let (dir, mut ctl) = session()?;
    ctl.set_tempo(125.)?;
    let path = dir.path().join("Native.wav");
    write_pcm(
        File::create_new(&path)?,
        44_100,
        &vec![[0.125, -0.5]; 44_100],
    )?;
    let track = ctl.project().tracks()[0].id();
    let id = ctl.import_audio(&path, track, 0)?;
    let selection = Some(0..200);
    let mut draft = ctl.sampler_bank_draft(id, selection.clone())?;
    let mut cuts = std::array::from_fn(|i| Some(i * 100..i * 100 + 75));
    cuts[0] = Some(11..44);
    cuts[1] = None;
    cuts[2] = Some(209..275);
    draft.recut(cuts.clone(), [0; 16], &[])?;
    let done = draft.prepare(&ctl)?();
    let bank = draft.admit(&ctl, id, selection, &[], done)?;
    // 3850 * 22.05 -> 84893. Native frame 209 lands at tick 3860;
    // its projected frame 227 is just before the engine's half-tick.
    let notes = ctl.sampler_native_bank_groove_notes(3850, &bank, &draft)?;
    assert_eq!((notes[0].start, notes[0].duration), (1, 1));
    assert_eq!(
        (notes[1].key, notes[1].start, notes[1].duration),
        (62, 10, 2)
    );
    assert_eq!(ctl.sampler_bank_groove_notes(3850, &bank)?[1].start, 9);
    // Without the half-frame origin phase the same 11-frame lead vanishes.
    assert!(
        ctl.sampler_native_bank_groove_notes(0, &bank, &draft)
            .unwrap_err()
            .to_string()
            .contains("Gap before pad 1")
    );
    let target = ctl.add_track("Native groove")?;
    let take = ctl.record_midi(target, 3850, notes)?;
    let clip = ctl.project().track(target).unwrap().clip(take).unwrap();
    assert_eq!(ctl.note_span(clip, &[1])?.frames, 92_640..92_688);

    // A moved boundary retains its ID but invalidates the old projection.
    let references = DocumentController::midi_grid(clip)?.notes;
    cuts[2] = Some(209..280);
    draft.recut(cuts.clone(), [0; 16], &references)?;
    assert!(
        ctl.sampler_native_bank_groove_notes(3850, &bank, &draft)
            .is_err()
    );
    cuts[2] = Some(209..usize::MAX);
    assert!(draft.recut(cuts, [0; 16], &references).is_err());
    Ok(())
}

#[test]
fn absolute_native_cut_uses_the_selected_pcm_origin_and_refuses_a_shifted_window() -> Result<()> {
    let (dir, mut ctl) = session()?;
    // 2.94 native and 3.2 resident frames/tick. Tick 1 selects source
    // frame 3 on both clocks; 1500 more ticks span exactly 4410 / 4800.
    ctl.set_tempo(937.5)?;
    let path = dir.path().join("Origin.wav");
    let pcm: Vec<_> = (0..8820)
        .map(|i| [(i + 1) as f32 / 16384., -((i % 37 + 1) as f32) / 64.])
        .collect();
    write_pcm(File::create_new(&path)?, 44_100, &pcm)?;
    let track = ctl.project().tracks()[0].id();
    let id = ctl.import_audio(&path, track, 0)?;
    let media = lookup(&ctl, track, id).media();
    let selection = Some(1..1501);
    let (native, window) = ctl.sampler_selection(id, selection.clone())?;
    assert_eq!(window, 3..4413);
    assert_eq!(native.channel(0)[window.start + 16], pcm[19][0]);
    let resident = ctl.audio.cache.get(media, 48_000).unwrap();
    let at = |i: usize| [resident.channel(0)[i], resident.channel(1)[i]];
    let captured = ctl.sampler_pcm_job(id, selection.clone())?()?;
    assert_eq!(captured.len(), 4800);
    assert_eq!((captured[0], captured[4799]), (at(3), at(4802)));
    assert_ne!(at(20), at(21));

    // Absolute native cuts: round(19 * 160/147) - round(3 * 160/147)
    // is 21 - 3 = 18. Subsequent cuts advance in exact 147:160 steps.
    let cuts = |origin: usize| {
        std::array::from_fn(|i| {
            Some(match i {
                0 => origin..origin + 16,
                1 => origin + 16..origin + 147,
                _ => origin + (i - 1) * 147..origin + i * 147,
            })
        })
    };
    let mut draft = ctl.sampler_bank_draft(id, selection.clone())?;
    draft.recut(cuts(3), [0; 16], &[])?;
    let done = draft.prepare(&ctl)?();
    let bank = draft.admit(&ctl, id, selection.clone(), &[], done)?;
    assert_eq!(bank.ranges()[..2], [Some(0..18), Some(18..160)]);
    let notes = ctl.sampler_native_bank_groove_notes(0, &bank, &draft)?;
    assert_eq!((notes[0].duration, notes[1].start), (5, 5));
    let mut voices = bank.voices();
    voices.note_on(&bank, 61, 127).unwrap();
    let mut attack = [[0.; 2]; 2];
    voices.render(&bank, &mut attack);
    assert_eq!(attack, [at(21), at(22)]);
    let mut ranges = bank.ranges();
    ranges[0] = Some(0..17);
    ranges[1] = Some(17..160);
    let wrong = bank.recut(ranges, &[])?;
    assert!(
        ctl.sampler_native_bank_groove_notes(0, &wrong, &draft)
            .is_err()
    );
    // Even identical cuts from a different draft have different slice IDs.
    let mut other = ctl.sampler_bank_draft(id, selection)?;
    other.recut(cuts(3), [0; 16], &[])?;
    assert_eq!(other.project(&ctl)?.1, bank.ranges());
    assert!(
        ctl.sampler_native_bank_groove_notes(0, &bank, &other)
            .is_err()
    );

    // Tick 2 selects native frame 6 (converts to 7) but the actual PCM
    // starts at 6. The lengths and every relative pad boundary still fit.
    let shifted = Some(2..1502);
    assert_eq!(ctl.sampler_selection(id, shifted.clone())?.1, 6..4416);
    assert_eq!(ctl.sampler_pcm_job(id, shifted.clone())?()?[0], at(6));
    // Also reject a matching start with an incompatible exclusive end.
    for (ticks, origin) in [(shifted, 6), (Some(1..1502), 3)] {
        let mut incompatible = ctl.sampler_bank_draft(id, ticks)?;
        incompatible.recut(cuts(origin), [0; 16], &[])?;
        assert!(incompatible.prepare(&ctl).is_err());
        let err = ctl
            .sampler_native_bank_groove_notes(0, &bank, &incompatible)
            .unwrap_err();
        assert!(err.to_string().contains("engine PCM window"), "{err}");
    }

    // Even matching relative geometry cannot turn a converted cache entry
    // into the original media.
    ctl.audio.cache.insert_native(media, resident);
    let err = ctl
        .sampler_native_bank_groove_notes(0, &bank, &draft)
        .unwrap_err();
    assert!(err.to_string().contains("source format changed"), "{err}");
    Ok(())
}
