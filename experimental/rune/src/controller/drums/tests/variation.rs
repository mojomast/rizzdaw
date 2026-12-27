//! Persist through the public controller boundary, without retaining a live
//! controller, document snapshot or resident print across a reopen.
use super::*;

fn reopen(ctl: DocumentController) -> Result<DocumentController> {
    let saved = ctl.save_copy()?;
    drop(ctl);
    let next = DocumentController::open(saved, true)?;
    assert!(next.warnings().is_empty(), "{:?}", next.warnings());
    assert_eq!(next.undo_stack().undo_len(), 0);
    Ok(next)
}

fn stereo(ctl: &DocumentController, id: ClipId) -> [Vec<f32>; 2] {
    let clip = ctl.project().tracks()[1].clip(id).unwrap();
    let pcm = ctl.native_audio(clip.media()).expect("resident drum print");
    assert_eq!(
        (pcm.sample_rate(), pcm.num_channels(), pcm.frames()),
        (48_000, 2, 96_000)
    );
    [pcm.channel(0).to_vec(), pcm.channel(1).to_vec()]
}

#[test]
fn shared_variations_split_independently_after_cold_reopen() -> Result<()> {
    let (_song, mut ctl) = blank()?;
    let beat = ctl.add_drum_track()?;
    ctl.set_drum_swing(beat, 35)?;
    ctl.set_drum_groove(beat, Groove::Pocket)?;
    ctl.edit_drum_pad(beat, 0, |pad| pad.expression[0].shift[0] = 10)?;
    let source = ctl.drum_rack(beat)?;
    let first = ctl.append_drum_variation(beat)?;
    let varied = ctl.drum_rack(first)?;
    assert_ne!(varied, source);
    assert_eq!((varied.swing, varied.groove), (35, Groove::Pocket));
    assert_eq!(varied.pads[0].expression[0].shift[0], 10);
    let original = stereo(&ctl, beat);
    let shared = stereo(&ctl, first);
    assert!(shared != original, "variation must change the printed beat");

    // Append again from the earlier bar. A single Undo must remove exactly
    // the new placement even when its audio already exists.
    let mut ctl = reopen(ctl)?;
    let second = {
        let before = ctl.project().clone();
        let id = ctl.append_drum_variation(beat)?;
        assert_eq!(ctl.undo_stack().undo_len(), 1);
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(&before, ctl.project()));
        assert_eq!(ctl.undo_stack().redo_label(), Some("Append drum variation"));
        assert!(ctl.redo()?);
        id
    };

    let mut ctl = reopen(ctl)?;
    let split = {
        let before = ctl.project().clone();
        let clips = before.tracks()[1].clips();
        assert_eq!(clips.len(), 3);
        for (clip, (id, start)) in clips.iter().zip([(beat, 0), (first, 3840), (second, 7680)]) {
            assert_eq!(
                (clip.id(), clip.start(), clip.length()),
                (id, Ticks(start), Ticks(3840))
            );
        }
        assert_eq!(clips[1].media(), clips[2].media());
        assert_eq!(ctl.drum_rack(beat)?, source);
        assert_eq!(ctl.drum_rack(second)?, varied);
        assert!(stereo(&ctl, beat) == original);
        assert!(stereo(&ctl, second) == shared);

        ctl.set_drum_step(second, 0, 0, 37)?;
        let edited = ctl.project().clone();
        let after = edited.tracks()[1].clips();
        assert!(Arc::ptr_eq(&clips[0], &after[0]));
        assert!(Arc::ptr_eq(&clips[1], &after[1]));
        assert_ne!(after[2].media(), clips[2].media());
        let split = stereo(&ctl, second);
        assert!(split != shared);
        assert_eq!(ctl.undo_stack().undo_len(), 1);
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(&before, ctl.project()));
        assert!(stereo(&ctl, second) == shared);
        assert!(ctl.redo()?);
        assert!(Arc::ptr_eq(&edited, ctl.project()));
        split
    };

    // Editing the source must leave both the shared and split prints alone.
    ctl.set_drum_step(beat, 0, 0, 81)?;
    let mut expected_source = source;
    expected_source.pads[0].steps[0] = 81;
    let mut expected_second = varied.clone();
    expected_second.pads[0].steps[0] = 37;
    let ctl = reopen(ctl)?;
    assert_eq!(ctl.drum_rack(beat)?, expected_source);
    assert_eq!(ctl.drum_rack(first)?, varied);
    assert_eq!(ctl.drum_rack(second)?, expected_second);
    assert!(stereo(&ctl, beat) != original);
    assert!(stereo(&ctl, first) == shared);
    assert!(stereo(&ctl, second) == split);
    Ok(())
}

fn assert_hits(pcm: &[Vec<f32>; 2], left: usize) {
    // At 120 BPM / 48 kHz one sixteenth is 6000 frames. Only the odd
    // sixteenth swings. The even hit is 15% late regardless of swing.
    for (channel, onset) in [(0, left), (1, 12_900)] {
        let samples = &pcm[channel];
        assert!(
            samples[..onset].iter().all(|x| x.abs() < 1e-6),
            "early hit on {channel}"
        );
        assert!(
            samples[onset..onset + 120].iter().any(|x| x.abs() > 0.001),
            "missing hit on {channel} at {onset}"
        );
    }
}

#[test]
fn swing_reprint_preserves_shifted_hits_and_undo_after_cold_reopen() -> Result<()> {
    let (_song, mut ctl) = blank()?;
    let beat = ctl.add_drum_track()?;
    ctl.set_drum_swing(beat, 40)?;
    let variation = ctl.append_drum_variation(beat)?;
    ctl.clear_drum_steps(variation)?;
    ctl.set_drum_groove(variation, Groove::Straight)?;
    ctl.edit_drum_pad(variation, 0, |pad| {
        pad.pan = -100;
        pad.steps[1] = 117;
        pad.expression[0].shift[1] = -10;
    })?;
    ctl.edit_drum_pad(variation, 1, |pad| {
        pad.pan = 100;
        pad.steps[2] = 109;
        pad.expression[0].shift[2] = 15;
    })?;
    let mut expected = ctl.drum_rack(variation)?;
    assert_eq!(expected.swing, 40);
    let source = stereo(&ctl, beat);
    let prior = stereo(&ctl, variation);
    assert_hits(&prior, 7_800); // 40% swing, 10% early.

    let mut ctl = reopen(ctl)?;
    assert_eq!(ctl.drum_rack(variation)?, expected);
    assert!(stereo(&ctl, variation) == prior);
    let changed = {
        let before = ctl.project().clone();
        ctl.set_drum_swing(variation, 20)?;
        let changed = stereo(&ctl, variation);
        assert_hits(&changed, 6_600); // 20% swing, same 10% advance.
        assert_eq!(ctl.undo_stack().undo_len(), 1);
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(&before, ctl.project()));
        assert!(stereo(&ctl, variation) == prior);
        assert!(ctl.redo()?);
        changed
    };
    expected.swing = 20;
    let ctl = reopen(ctl)?;
    assert_eq!(ctl.drum_rack(variation)?, expected);
    assert!(stereo(&ctl, variation) == changed);
    assert_eq!(ctl.drum_rack(beat)?.swing, 40);
    assert!(stereo(&ctl, beat) == source);
    Ok(())
}

fn cycling_pair() -> Result<(Song, DocumentController, ClipId, ClipId)> {
    let (song, mut ctl) = fixture(|track| {
        let mut rack = Rack::preset("empty").unwrap();
        rack.resize(4, 32).unwrap();
        rack.swing = 20;
        rack.pads[0].cycle = 10;
        rack.pads[0].expression[0].shift[1] = -10;
        track["clips"].as_array_mut().unwrap().truncate(1);
        let clip = &mut track["clips"][0];
        // Only a complete, unambiguous rack print is eligible for retiming.
        clip.as_object_mut().unwrap().remove("future");
        clip["length_ticks"] = json!(7680);
        clip[KEY] = json!(rack);
    })?;
    let beat = ctl.project().tracks()[0].clips()[0].id();
    ctl.set_drum_step(beat, 0, 1, 117)?;
    let variation = ctl.append_drum_variation(beat)?;
    assert_eq!(ctl.drum_rack(variation)?.pads[0].cycle, 10);
    // Isolate one repeating hit from any offbeats added by Variation.
    ctl.clear_drum_steps(variation)?;
    ctl.set_drum_swing(variation, 40)?;
    ctl.edit_drum_pad(variation, 0, |pad| {
        pad.cycle = 10;
        pad.steps[1] = 93;
        pad.expression[0].shift[1] = -10;
    })?;
    Ok((song, ctl, beat, variation))
}

fn print_for(ctl: &DocumentController, id: ClipId) -> Arc<DecodedBuffer> {
    let clip = ctl.project().tracks()[0].clip(id).unwrap();
    ctl.native_audio(clip.media()).expect("two-bar drum print")
}

#[test]
fn last_cycle_repeat_edits_one_variation_cell_and_undo_restores_every_hit() -> Result<()> {
    let (_song, ctl, beat, variation) = cycling_pair()?;
    let mut ctl = reopen(ctl)?;
    let before = ctl.project().clone();
    let source = ctl.drum_rack(beat)?;
    let original = print_for(&ctl, beat);
    let prior = print_for(&ctl, variation);
    let mut expected = ctl.drum_rack(variation)?;
    // Step 31 is the fourth occurrence of cell 1 across the two pages.
    expected.pads[0].steps[1] = 0;
    ctl.set_drum_step(variation, 0, 31, 0)?;
    assert_eq!(ctl.drum_rack(variation)?, expected);
    assert_eq!(ctl.drum_rack(beat)?, source);
    assert!(print_for(&ctl, beat) == original);
    let silent = print_for(&ctl, variation);
    for ch in 0..2 {
        assert!(silent.channel(ch).iter().all(|&x| x == 0.));
    }
    assert_eq!(ctl.undo_stack().undo_len(), 1);
    assert!(ctl.undo()?);
    assert!(Arc::ptr_eq(&before, ctl.project()));
    let restored = print_for(&ctl, variation);
    assert!(restored == prior);
    check_cycle_timing(&restored, 192_000, [7800, 67_800, 127_800, 187_800]);
    Ok(())
}

fn check_cycle_timing(pcm: &DecodedBuffer, frames: usize, onsets: [usize; 4]) {
    assert_eq!(
        (pcm.sample_rate(), pcm.num_channels(), pcm.frames()),
        (48_000, 2, frames)
    );
    for ch in 0..2 {
        let samples = pcm.channel(ch);
        let mut attack = None;
        let mut start = 0;
        for frame in onsets {
            // Allow a short attack, but rounding each sixteenth separately
            // would accumulate audible-onset drift by the fourth repeat.
            assert!(
                samples[start..frame - 1].iter().all(|x| x.abs() < 0.001),
                "early hit before {frame} on {ch}"
            );
            let offset = samples[frame - 1..frame + 120]
                .iter()
                .position(|x| x.abs() > 0.001)
                .unwrap_or_else(|| panic!("missing hit at {frame} on {ch}"));
            let first = *attack.get_or_insert(offset);
            assert!(
                offset.abs_diff(first) <= 2,
                "hit drift at {frame} on {ch}: {offset} vs {first}"
            );
            start = frame + 48_000;
        }
    }
}

#[test]
fn two_bar_cycles_keep_independent_pcm_timing_at_fractional_tempo() -> Result<()> {
    let (_song, mut ctl, beat, variation) = cycling_pair()?;
    ctl.set_tempo(117.5)?;
    let mut ctl = reopen(ctl)?;
    let track = &ctl.project().tracks()[0];
    for (id, start) in [(beat, 0), (variation, 7680)] {
        let clip = track.clip(id).unwrap();
        assert_eq!((clip.start(), clip.length()), (Ticks(start), Ticks(7680)));
    }
    // At 117.5 BPM the sixteenth is 288000/47 frames. Steps 1, 11,
    // 21 and 31 are all odd, with a 10% advance on top of each swing.
    check_cycle_timing(
        &print_for(&ctl, beat),
        196_085,
        [6740, 68_017, 129_294, 190_570],
    );
    let unchanged = print_for(&ctl, variation);
    check_cycle_timing(&unchanged, 196_085, [7966, 69_243, 130_519, 191_796]);
    ctl.set_drum_swing(beat, 50)?;
    check_cycle_timing(
        &print_for(&ctl, beat),
        196_085,
        [8579, 69_855, 131_132, 192_409],
    );
    assert!(print_for(&ctl, variation) == unchanged);
    Ok(())
}
