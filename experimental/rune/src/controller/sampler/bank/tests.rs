use super::*;
use rizz_core::edit::TrimEdge;
use rizz_engine::alloc_guard;
use std::{fs, mem::needs_drop};

#[test]
fn verified_trimmed_stereo_plays_uneven_ranges_with_lead_gaps_and_exact_ends() -> Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let project = DocumentController::create(&dir.path().join("Slices.rizz"))?;
    let mut ctl = DocumentController::open(project, true)?;
    let path = dir.path().join("stereo.wav");
    let pcm: Vec<_> = (0..16_000)
        .map(|i| [i as f32 / 32_000., -((i % 137 + 1) as f32) / 256.])
        .collect();
    super::super::write_pcm(fs::File::create_new(&path)?, 32_000, &pcm)?;
    let track = ctl.project().tracks()[0].id();
    let id = ctl.import_audio(&path, track, 3840)?;
    ctl.trim_clip(id, TrimEdge::Start, 192)?;
    let before = ctl.project().clone();
    let media = before.tracks()[0].clip(id).unwrap().media();
    let resident = ctl.audio.cache.get(media, 48_000).unwrap();

    let mut ranges = std::array::from_fn(|i| i * 150..i * 150 + 100);
    ranges[0] = 63..136;
    ranges[1] = 178..302;
    ranges[2] = 302..411;
    ranges[15] = 2235..2400;
    let prepare = || ctl.sampler_bank_job(id, Some(4128..4224), ranges.clone(), [0; 16]);
    let bank = std::thread::spawn(prepare()?).join().unwrap()?;
    assert_eq!((bank.rate(), bank.frames()), (48_000, 2400));

    let mut native = std::array::from_fn(|i| i * 100..i * 100 + 66);
    native[0] = 42..91;
    native[1] = 119..201;
    native[2] = 201..274;
    native[15] = 1490..1600;
    let from_editor =
        ctl.sampler_native_bank_job(id, Some(4128..4224), native.clone(), [0; 16])?()?;
    let mapped = from_editor.ranges();
    // 201 -> 302, 274 -> 411. Scaling the width would end at 412.
    assert_eq!(mapped[..3], [Some(63..137), Some(179..302), Some(302..411)]);
    assert_eq!(mapped[15], Some(2235..2400));
    native[15].end = usize::MAX;
    assert!(
        ctl.sampler_native_bank_job(id, Some(4128..4224), native, [0; 16])
            .is_err()
    );

    // A new snapshot must still verify the backing file even with warm PCM.
    let stale = prepare()?;
    fs::remove_file(path)?;
    assert!(stale().is_err());
    assert!(Arc::ptr_eq(&before, ctl.project()));

    // 25 engine frames/tick; the selected window starts 288 ticks from
    // the untrimmed source. Leave nonzero source data in the skipped gaps.
    let mut expected = vec![[0.; 2]; 2411];
    for range in &ranges {
        for i in range.clone() {
            expected[i] = [resident.channel(0)[7200 + i], resident.channel(1)[7200 + i]];
        }
    }
    assert_ne!(expected[63][0], expected[63][1]);
    assert_ne!(expected[2399], [0.; 2]);
    assert!(alloc_guard::is_installed());
    for block in [1, 37, 512] {
        let mut out = vec![[9.; 2]; 2411];
        alloc_guard::assert_no_alloc(|| {
            let mut voices = bank.voices();
            let mut cursor = 0;
            for (key, range) in bank.pads() {
                for span in out[cursor..range.start].chunks_mut(block) {
                    voices.render(&bank, span);
                }
                voices.note_on(&bank, key, 127).unwrap();
                cursor = range.start;
            }
            for span in out[cursor..].chunks_mut(block) {
                voices.render(&bank, span);
            }
        });
        assert_eq!(out, expected);
    }
    Ok(())
}

// The left channel identifies the pad; the right identifies the cursor.
fn fixture(choke: [u8; 16]) -> SliceBank {
    let pcm = (0..512)
        .map(|i| [(i / 32 + 1) as f32 / 32., -((i % 32 + 1) as f32) / 64.])
        .collect();
    SliceBank::build(
        Arc::new(pcm),
        48_000,
        std::array::from_fn(|i| Some(i * 32..(i + 1) * 32)),
        choke,
    )
    .unwrap()
}

#[test]
fn cut_move_preserves_key_referenced_deletion_fails_and_holes_never_compact() -> Result<()> {
    let bank = fixture([0; 16]);
    let notes = [MidiNote {
        start: 3,
        duration: 2,
        key: 61,
        velocity: 127,
    }];
    let mut ranges = bank.ranges();
    ranges[0] = Some(0..39);
    ranges[1] = Some(39..64);
    let moved = bank.recut(ranges, &notes)?;
    assert!(Arc::ptr_eq(&bank.pcm, &moved.pcm));
    assert_eq!(bank.pads().nth(1), Some((61, 32..64)));
    assert_eq!(moved.pads().nth(1), Some((61, 39..64)));
    let mut removed = moved.ranges();
    removed[1] = None;
    let error = moved.recut(removed.clone(), &notes).err().unwrap();
    assert!(error.to_string().contains("MIDI key 61"));
    let sparse = moved.recut(removed, &[])?;
    assert_eq!(sparse.pads().nth(1), Some((62, 64..96)));
    let mut voices = sparse.voices();
    assert!(voices.note_on(&sparse, 61, 127).is_none());

    let mut voices = moved.voices();
    let press = voices
        .note_on(&moved, notes[0].key, notes[0].velocity)
        .unwrap();
    let mut out = [[9.; 2]; 26];
    voices.render(&moved, &mut out);
    assert_eq!(out[..25], bank.pcm[39..64]);
    assert_eq!(out[25], [0.; 2]);
    assert!(!voices.note_off(press));
    Ok(())
}

#[test]
fn rejects_short_crossed_overlapping_outside_and_empty_maps() {
    let bank = fixture([0; 16]);
    for (index, range) in [
        (0, 0..15),
        (0, 12..12),
        (0, Range { start: 17, end: 2 }),
        (1, 31..64),
        (15, 480..usize::MAX),
    ] {
        let mut ranges = bank.ranges();
        ranges[index] = Some(range);
        assert!(bank.recut(ranges, &[]).is_err());
    }
    assert!(bank.recut(std::array::from_fn(|_| None), &[]).is_err());
}

#[test]
fn velocity_retrigger_held_stop_repress_and_old_releases_are_guarded() {
    let bank = fixture([0; 16]);
    assert!(alloc_guard::is_installed());
    assert!(!needs_drop::<Voices>());
    assert!(!needs_drop::<Press>());
    alloc_guard::assert_no_alloc(|| {
        let mut voices = bank.voices();
        let mut out = [[9.; 2]; 2];
        let soft = voices.note_on(&bank, 60, 64).unwrap();
        for (key, velocity) in [(59, 1), (76, 1), (255, 1), (60, 0), (60, 128)] {
            assert!(voices.note_on(&bank, key, velocity).is_none());
        }
        voices.render(&bank, &mut out);
        assert_eq!(out, [[2. / 127., -1. / 127.], [2. / 127., -2. / 127.]]);
        let held = voices.note_on(&bank, 60, 127).unwrap();
        assert!(!voices.note_off(soft));
        voices.render(&bank, &mut out);
        assert_eq!(out, [[1. / 32., -1. / 64.], [1. / 32., -2. / 64.]]);
        voices.stop();
        voices.render(&bank, &mut out);
        assert_eq!(out, [[0.; 2]; 2]);
        let fresh = voices.note_on(&bank, 60, 127).unwrap();
        assert!(!voices.note_off(held));
        voices.render(&bank, &mut out);
        assert_eq!(out[0], [1. / 32., -1. / 64.]);
        assert!(voices.note_off(fresh));
        assert!(!voices.note_off(fresh));
        voices.render(&bank, &mut out);
        assert_eq!(out, [[0.; 2]; 2]);
    });
}

#[test]
fn choke_only_cuts_peers_and_stale_equal_length_bank_cannot_play() -> Result<()> {
    let mut groups = [0; 16];
    groups[..3].copy_from_slice(&[1, 1, 2]);
    let bank = fixture(groups);
    let next = bank.recut(bank.ranges(), &[])?;
    assert!(alloc_guard::is_installed());
    alloc_guard::assert_no_alloc(|| {
        let mut voices = bank.voices();
        let first = voices.note_on(&bank, 60, 127).unwrap();
        voices.note_on(&bank, 62, 127).unwrap();
        voices.note_on(&bank, 63, 127).unwrap();
        let mut out = [[0.; 2]; 1];
        voices.render(&bank, &mut out);
        assert_eq!(out[0], [8. / 32., -3. / 64.]);
        voices.note_on(&bank, 61, 127).unwrap();
        assert!(!voices.note_off(first));
        voices.render(&bank, &mut out);
        assert_eq!(out[0], [9. / 32., -5. / 64.]);
        assert!(voices.note_on(&next, 60, 127).is_none());
        voices.render(&next, &mut out);
        assert_eq!(out[0], [0.; 2]);
        voices.render(&bank, &mut out);
        assert_eq!(out[0], [0.; 2]);
        let mut installed = next.voices();
        installed.note_on(&next, 60, 127).unwrap();
        assert!(!installed.note_off(first));
    });
    Ok(())
}

#[test]
fn full_polyphony_is_bounded_unclipped_and_retires_at_the_exclusive_end() {
    let bank = fixture([0; 16]);
    assert!(alloc_guard::is_installed());
    alloc_guard::assert_no_alloc(|| {
        let mut voices = bank.voices();
        for _ in 0..128 {
            for key in 60..=75 {
                voices.note_on(&bank, key, 127).unwrap();
            }
        }
        let mut out = [[9.; 2]; 32];
        voices.render(&bank, &mut out);
        assert_eq!(out[0], [4.25, -0.25]);
        assert_eq!(out[31], [4.25, -8.]);
        assert!(voices.slots.iter().all(Option::is_none));
        voices.render(&bank, &mut out);
        assert_eq!(out, [[0.; 2]; 32]);
    });
}
