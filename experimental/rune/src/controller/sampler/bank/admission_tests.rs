use super::*;
use crate::controller::project;
use rizz_audio_io::fake::{FakeBackend, FakeDevice};
use rizz_core::Samples;
use rizz_engine::alloc_guard;
use rizzdaw_cli::Staging;
use std::fs;

const SELECTION: Option<Range<i64>> = Some(3840..4032);

// Start three native frames into an imported file, independently of tick
// quantization. Reopen so the fake rate-change test has no pending undo media.
fn session() -> Result<(Staging, DocumentController, ClipId)> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let project = DocumentController::create(&dir.path().join("Source.rizz"))?;
    let mut ctl = DocumentController::open(project, true)?;
    let path = dir.path().join("stereo.wav");
    let pcm: Vec<_> = (0..8820)
        .map(|i| [(i % 97) as f32 / 128., -((i % 47 + 1) as f32) / 64.])
        .collect();
    super::super::write_pcm(fs::File::create_new(&path)?, 44_100, &pcm)?;
    let id = ctl.import_audio(&path, ctl.project().tracks()[0].id(), 3840)?;
    let track = ctl.project().tracks()[0].as_ref();
    let clip = track
        .clip(id)
        .unwrap()
        .as_ref()
        .clone()
        .with_source_offset(Samples(3))?;
    let track = track.clone().with_clips(vec![Arc::new(clip)]);
    let doc = ctl
        .project()
        .as_ref()
        .clone()
        .with_tracks(vec![Arc::new(track)]);
    let saved = project::publish(
        ctl.source(),
        &dir.path().join("Offset.rizz"),
        &doc,
        ctl.extensions(),
    )?;
    drop(ctl);
    Ok((dir, DocumentController::open(saved, true)?, id))
}

fn cuts() -> Ranges {
    let mut ranges = std::array::from_fn(|_| None);
    ranges[0] = Some(3..19);
    ranges[2] = Some(19..67);
    ranges[15] = Some(4300..4413);
    ranges
}

#[test]
fn absolute_projection_matches_real_pcm_at_offset_three_and_refuses_stretch() -> Result<()> {
    let (_dir, ctl, id) = session()?;
    let mut draft = ctl.sampler_bank_draft(id, SELECTION)?;
    let source = draft.source();
    let media = &ctl.project().media()[&source.media];
    assert_eq!(source.clip, id);
    assert_eq!(&source.digest, media.content_hash());
    assert_eq!(
        (source.native_rate, source.channels, source.frames),
        (44_100, 2, 8820)
    );
    assert_eq!(source.region, 3..4413);
    let resident = ctl.audio.cache.get(source.media, 48_000).unwrap();
    let sample = |i| [resident.channel(0)[i], resident.channel(1)[i]];
    assert_ne!(sample(20), sample(21));
    draft.recut(cuts(), [0; PADS], &[])?;
    let (region, mapped) = draft.project(&ctl)?;
    assert_eq!(region, 3..4803);
    assert_eq!(mapped[..3], [Some(0..18), None, Some(18..70)]);
    assert_eq!(mapped[15], Some(4677..4800));
    let done = std::thread::spawn(draft.prepare(&ctl)?).join().unwrap();
    let bank = draft.admit(&ctl, id, SELECTION, &[], done)?;
    assert_eq!(bank.ranges(), mapped);
    let mut voices = bank.voices();
    let mut out = [[0.; 2]; 19];
    voices.note_on(&bank, 60, 127).unwrap();
    voices.render(&bank, &mut out);
    for (i, frame) in out[..18].iter().enumerate() {
        assert_eq!(*frame, sample(3 + i));
    }
    assert_eq!(out[18], [0.; 2]);
    voices.note_on(&bank, 62, 127).unwrap();
    voices.render(&bank, &mut out);
    assert_eq!(out[0], sample(21));

    // The dense compatibility entry point takes selection-relative cuts.
    let dense = std::array::from_fn(|i| i * 16..(i + 1) * 16);
    let legacy = ctl.sampler_native_bank_job(id, SELECTION, dense.clone(), [0; PADS])?()?;
    assert_eq!(legacy.ranges()[0], Some(0..18));
    assert_eq!(legacy.pcm[18], sample(21));
    // Seven ticks after the origin: rendered start 178, projected native
    // start 179. Equal-length windows must still fail the origin check.
    for ticks in [3847..4039, 3840..4039] {
        assert!(
            ctl.sampler_native_bank_job(id, Some(ticks), dense.clone(), [0; PADS])
                .is_err()
        );
    }
    Ok(())
}

#[test]
fn rejects_bad_geometry_collapsed_gaps_and_overflow() {
    let project = |pcm| project_native_ranges(&(3..4413), 44_100, &pcm, 48_000, &cuts());
    for pcm in [4..4804, 4..4803, 3..4802, 3..4804] {
        assert!(project(pcm).is_err());
    }
    let mut ranges = cuts();
    ranges[0] = Some(0..33);
    ranges[2] = Some(34..128);
    ranges[15] = None;
    assert!(project_native_ranges(&(0..128), 96_000, &(0..64), 48_000, &ranges).is_err());
    let high = usize::MAX - 64..usize::MAX;
    ranges[0] = Some(high.clone());
    ranges[2] = None;
    assert!(project_native_ranges(&high, 8000, &(0..1536), 192_000, &ranges).is_err());
}

#[test]
fn same_bank_reinstallation_fences_delayed_releases_without_callback_allocation() -> Result<()> {
    let bank = SliceBank::build(
        Arc::new(vec![[0.5, -0.25]; 512]),
        48_000,
        std::array::from_fn(|i| Some(i * 32..(i + 1) * 32)),
        [0; PADS],
    )?;
    let mut old = bank.voices();
    let mut fresh = bank.voices();
    assert!(alloc_guard::is_installed());
    alloc_guard::assert_no_alloc(|| {
        let delayed = old.note_on(&bank, 60, 127).unwrap();
        let current = fresh.note_on(&bank, 60, 127).unwrap();
        assert_eq!((delayed.serial, current.serial), (1, 1));
        assert_ne!(delayed, current);
        assert!(!fresh.note_off(delayed));
        let mut out = [[0.; 2]; 1];
        fresh.render(&bank, &mut out);
        assert_eq!(out[0], [0.5, -0.25]);
        assert!(fresh.note_off(current));
        fresh.render(&bank, &mut out);
        assert_eq!(out[0], [0.; 2]);
    });
    bank.installations.store(u64::MAX, Relaxed);
    assert!(bank.voices().note_on(&bank, 60, 127).is_none());
    Ok(())
}

#[test]
fn sparse_recut_preserves_identity_and_supersedes_even_equal_length_jobs() -> Result<()> {
    let (_dir, ctl, id) = session()?;
    let mut draft = ctl.sampler_bank_draft(id, SELECTION)?;
    let notes = [MidiNote {
        start: 0,
        duration: 1,
        key: 62,
        velocity: 64,
    }];
    draft.recut(cuts(), [1; PADS], &notes)?;
    let original = draft.slices().nth(1).unwrap().1.id;
    let rev = draft.cut_revision();
    let obsolete = draft.prepare(&ctl)?;
    let mut moved = cuts();
    moved[2] = Some(23..71);
    draft.recut(moved.clone(), [1; PADS], &notes)?;
    assert_eq!(draft.cut_revision(), rev + 1);
    let retry = draft.prepare(&ctl)?;
    let current = draft.prepare(&ctl)?();
    for stale in [obsolete(), retry()] {
        assert!(draft.admit(&ctl, id, SELECTION, &notes, stale).is_err());
    }
    let bank = draft.admit(&ctl, id, SELECTION, &notes, current)?;
    assert_eq!(bank.slice_id(62), Some(original));
    assert_eq!(bank.slice_id(61), None);
    assert_eq!(bank.choke[2], 1);
    assert_eq!(
        bank.recut(bank.ranges(), &notes)?.slice_id(62),
        Some(original)
    );
    let mut removed = moved.clone();
    removed[2] = None;
    assert!(draft.recut(removed.clone(), [0; PADS], &notes).is_err());
    assert_eq!(draft.cut_revision(), rev + 1);
    draft.recut(removed, [0; PADS], &[])?;
    let orphan = draft.prepare(&ctl)?();
    assert!(draft.admit(&ctl, id, SELECTION, &notes, orphan).is_err());
    draft.recut(moved, [0; PADS], &[])?;
    assert_ne!(draft.slices().nth(1).unwrap().1.id, original);
    Ok(())
}

#[test]
fn selection_session_and_undo_invalidate_pending_banks() -> Result<()> {
    let (_dir, mut ctl, id) = session()?;
    let mut draft = ctl.sampler_bank_draft(id, SELECTION)?;
    draft.recut(cuts(), [0; PADS], &[])?;
    let wrong = draft.prepare(&ctl)?();
    assert!(draft.admit(&ctl, id, Some(3841..4033), &[], wrong).is_err());
    let other = draft.prepare(&ctl)?();
    assert!(
        draft
            .admit(&ctl, ClipId::new(), SELECTION, &[], other)
            .is_err()
    );
    let cancelled = draft.prepare(&ctl)?;
    draft.cancel();
    assert!(draft.admit(&ctl, id, SELECTION, &[], cancelled()).is_err());
    let reopened = DocumentController::open(ctl.source(), true)?;
    let old = draft.prepare(&ctl)?();
    assert!(draft.admit(&reopened, id, SELECTION, &[], old).is_err());
    let before = ctl.project().clone();
    let undone = draft.prepare(&ctl)?;
    ctl.add_track("Other")?;
    assert!(ctl.undo()? && Arc::ptr_eq(&before, ctl.project()));
    assert!(draft.admit(&ctl, id, SELECTION, &[], undone()).is_err());
    Ok(())
}

#[test]
fn fake_rate_change_rejects_old_completion_and_reprojects_the_same_slices() -> Result<()> {
    let (_dir, mut ctl, id) = session()?;
    let mut draft = ctl.sampler_bank_draft(id, SELECTION)?;
    draft.recut(cuts(), [0; PADS], &[])?;
    let first = draft.slices().next().unwrap().1.id;
    let old = draft.prepare(&ctl)?;
    let backend = FakeBackend::new();
    backend.add_device(FakeDevice::new("alternate", "Alternate"));
    backend.set_default(Some("alternate"));
    backend.set_device_rate("alternate", 44_100);
    ctl.replace_output(
        Some(rizz_audio_io::AudioSettings {
            sample_rate: Some(44_100),
            ..Default::default()
        }),
        Box::new(backend),
    )?;
    assert_eq!(ctl.render_rate(), 44_100);
    assert!(draft.admit(&ctl, id, SELECTION, &[], old()).is_err());
    let current = draft.prepare(&ctl)?();
    let bank = draft.admit(&ctl, id, SELECTION, &[], current)?;
    assert_eq!(bank.slice_id(60), Some(first));
    assert_eq!(bank.ranges()[0], Some(0..16));
    assert_eq!(bank.frames(), 4410);
    Ok(())
}

#[test]
fn changed_or_missing_bytes_fail_despite_warm_pcm_and_allow_verified_retry() -> Result<()> {
    let (dir, ctl, id) = session()?;
    let mut draft = ctl.sampler_bank_draft(id, SELECTION)?;
    draft.recut(cuts(), [0; PADS], &[])?;
    let before = ctl.project().clone();
    let path = dir.path().join("stereo.wav");
    let bytes = fs::read(&path)?;
    let pending = draft.prepare(&ctl)?;
    let mut changed = bytes.clone();
    changed[128] ^= 1;
    fs::write(&path, changed)?;
    assert!(draft.admit(&ctl, id, SELECTION, &[], pending()).is_err());
    fs::remove_file(&path)?;
    let missing = draft.prepare(&ctl)?();
    assert!(draft.admit(&ctl, id, SELECTION, &[], missing).is_err());
    fs::write(&path, bytes)?;
    let retry = draft.prepare(&ctl)?();
    assert_eq!(draft.admit(&ctl, id, SELECTION, &[], retry)?.frames(), 4800);
    assert!(Arc::ptr_eq(&before, ctl.project()));
    Ok(())
}

#[test]
fn publication_rechecks_same_size_replacement_and_revokes_earlier_receipt() -> Result<()> {
    use rizz_persist::paths::MediaCheckError;

    let (dir, ctl, id) = session()?;
    let mut draft = ctl.sampler_bank_draft(id, SELECTION)?;
    draft.recut(cuts(), [0; PADS], &[])?;
    let done = draft.prepare(&ctl)?();
    let bank = draft.admit(&ctl, id, SELECTION, &[], done)?;
    let earlier = draft.revalidate_for_publication(&ctl, &bank)?()?;

    let path = dir.path().join("stereo.wav");
    let original = fs::read(&path)?;
    let mut changed = original.clone();
    changed[128] ^= 1;
    let replacement = dir.path().join("replacement.wav");
    fs::write(&replacement, changed)?;
    fs::rename(replacement, &path)?;
    assert_eq!(fs::metadata(&path)?.len(), original.len() as u64);

    // Scheduling is memory-only. The worker must see the changed digest
    // even though the already admitted bank and resident PCM are unchanged.
    let job = draft.revalidate_for_publication(&ctl, &bank)?;
    let error = std::thread::spawn(job).join().unwrap().err().unwrap();
    assert!(matches!(
        error.downcast_ref::<MediaCheckError>(),
        Some(MediaCheckError::HashMismatch { .. })
    ));
    assert!(
        draft
            .accept_receipt(&ctl, &bank, id, SELECTION, &[], earlier)
            .is_err()
    );

    fs::write(path, original)?;
    let fresh = draft.revalidate_for_publication(&ctl, &bank)?()?;
    draft.accept_receipt(&ctl, &bank, id, SELECTION, &[], fresh)
}

#[test]
fn deselection_revokes_completed_and_in_flight_checks_even_after_return() -> Result<()> {
    let (_dir, ctl, id) = session()?;
    let mut draft = ctl.sampler_bank_draft(id, SELECTION)?;
    draft.recut(cuts(), [0; PADS], &[])?;
    let done = draft.prepare(&ctl)?();
    let bank = draft.admit(&ctl, id, SELECTION, &[], done)?;
    let receipt = draft.revalidate_for_publication(&ctl, &bank)?()?;
    draft.cancel();
    assert!(
        draft
            .accept_receipt(&ctl, &bank, id, SELECTION, &[], receipt)
            .is_err()
    );
    assert!(draft.revalidate_for_publication(&ctl, &bank).is_err());

    let done = draft.prepare(&ctl)?();
    let bank = draft.admit(&ctl, id, SELECTION, &[], done)?;
    let delayed = draft.revalidate_for_publication(&ctl, &bank)?;
    draft.cancel();
    let done = draft.prepare(&ctl)?();
    let current = draft.admit(&ctl, id, SELECTION, &[], done)?;
    let fresh = draft.revalidate_for_publication(&ctl, &current)?()?;
    assert!(
        draft
            .accept_receipt(&ctl, &current, id, SELECTION, &[], delayed()?)
            .is_err()
    );
    draft.accept_receipt(&ctl, &current, id, SELECTION, &[], fresh)?;

    // Even identical cuts on an older bank do not share publication rights.
    let receipt = draft.revalidate_for_publication(&ctl, &current)?()?;
    assert!(
        draft
            .accept_receipt(&ctl, &bank, id, SELECTION, &[], receipt)
            .is_err()
    );
    Ok(())
}
