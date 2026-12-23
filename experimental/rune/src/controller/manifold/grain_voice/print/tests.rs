use super::*;
use crate::controller::MidiNote;
use rizz_core::edit::TrimEdge;
use std::{io::Write, path::PathBuf};

struct Folder(PathBuf);

impl Folder {
    fn new() -> Result<Self> {
        let path = std::env::temp_dir().join(format!("grain-print-{}", MediaId::new()));
        fs::create_dir(&path)?;
        let folder = Self(rizz_persist::paths::canonical_path(&path)?);
        fs::write(folder.project(), b"saved project")?;
        Ok(folder)
    }

    fn project(&self) -> PathBuf {
        self.0.join("Project.rizz")
    }

    fn media(&self, owner: ProjectId) -> PathBuf {
        self.0.join(format!("Rune Media {owner}"))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const RATE: u32 = 48_000;
const NOTE: Note = Note {
    start: 13,
    end: 2021,
    pitch: 60,
    velocity: 1.,
};

fn voice(level: f32) -> Result<GrainVoice> {
    let mut v = GrainVoice::prepare([level, -level / 2.].repeat(128), RATE, RATE)?;
    // Ten-ms rectangular grains at 100 Hz, unity pitch, no scatter.
    for (id, value) in [(0, 10.), (1, 100.), (2, 0.), (4, 0.), (7, 4.)] {
        assert!(v.set_parameter(id, value));
    }
    Ok(v)
}

fn donor(dir: &Folder) -> Result<(DocumentController, TrackId)> {
    let path = DocumentController::create(&dir.0.join("Donor.rizz"))?;
    let mut ctl = DocumentController::open(path, true)?;
    ctl.set_tempo(120.)?;
    assert_eq!(ctl.render_rate(), RATE);
    let track = ctl.project().tracks()[0].id();
    Ok((ctl, track))
}

fn midi(start: i64, duration: i64, key: u8, velocity: u8) -> MidiNote {
    MidiNote {
        start,
        duration,
        key,
        velocity,
    }
}

#[test]
fn region_keeps_leading_rest_velocity_and_attack_priority_in_the_print() -> Result<()> {
    let dir = Folder::new()?;
    let (mut ctl, track) = donor(&dir)?;
    // Deliberately away from zero. At 120 BPM / 48 kHz one tick is 25 frames.
    let id = ctl.record_midi(
        track,
        4001,
        vec![
            midi(120, 240, 60, 1),
            midi(360, 240, 67, 64),
            midi(360, 120, 62, 127),
        ],
    )?;
    let before = ctl.project().clone();
    let depth = ctl.undo_stack().undo_len();
    let notes = region_notes(&ctl, track, id)?;
    assert_eq!(
        notes
            .iter()
            .map(|n| (n.start, n.end, n.pitch, n.velocity))
            .collect::<Vec<_>>(),
        [
            (3000, 9000, 60, 1.0 / 127.),
            (9000, 15000, 67, 64.0 / 127.),
            (9000, 12000, 62, 1.),
        ]
    );
    let edges = schedule(RATE, &notes)?;
    assert_eq!(
        edges
            .iter()
            .filter(|e| e.frame == 9000)
            .map(|e| (e.pitch, e.velocity))
            .collect::<Vec<_>>(),
        [(60, None), (67, Some(64.0 / 127.)), (62, Some(1.))]
    );
    let file = write(voice(0.5)?, RATE, &notes, ctl.source(), before.meta().id)?;
    let mut wav = hound::WavReader::open(file.import_path()?)?;
    assert_eq!(wav.duration(), 15000 + 3840);
    let pcm = wav.samples::<f32>().collect::<hound::Result<Vec<_>>>()?;
    assert!(pcm[..6000].iter().all(|v| *v == 0.));
    assert!(pcm[6000..18000].iter().any(|v| *v != 0.));
    assert!(Arc::ptr_eq(&before, ctl.project()));
    assert_eq!(depth, ctl.undo_stack().undo_len());
    Ok(())
}

#[test]
fn region_uses_absolute_edges_at_fractional_frames_per_beat() -> Result<()> {
    let dir = Folder::new()?;
    let (mut ctl, track) = donor(&dir)?;
    ctl.set_tempo(123.)?;
    let id = ctl.record_midi(
        track,
        0,
        vec![midi(960, 960, 60, 95), midi(1920, 960, 62, 95)],
    )?;
    let notes = region_notes(&ctl, track, id)?;
    // 23,414.634... frames per beat: the second gate is one frame longer.
    assert_eq!((notes[0].start, notes[0].end), (23_415, 46_829));
    assert_eq!((notes[1].start, notes[1].end), (46_829, 70_244));
    Ok(())
}

#[test]
fn region_clips_sustains_at_both_edges_and_ignores_hidden_notes() -> Result<()> {
    let dir = Folder::new()?;
    let (mut ctl, track) = donor(&dir)?;
    let id = ctl.record_midi(
        track,
        960,
        vec![
            midi(0, 100, 55, 90),
            midi(40, 170, 60, 70),
            midi(375, 180, 67, 92),
            midi(500, 40, 72, 100),
        ],
    )?;
    // The source window is [100, 500). Touching either edge is not enough.
    ctl.trim_clip(id, TrimEdge::End, 400 - 3840)?;
    ctl.slip_clip(id, 100)?;
    let notes = region_notes(&ctl, track, id)?;
    assert_eq!(
        notes
            .iter()
            .map(|n| (n.start, n.end, n.pitch))
            .collect::<Vec<_>>(),
        [(0, 2750, 60), (6875, 10000, 67)]
    );
    ctl.slip_clip(id, 500)?;
    assert!(region_notes(&ctl, track, id).is_err());
    Ok(())
}

#[test]
fn region_refuses_empty_missing_and_late_notes_without_truncating() -> Result<()> {
    let dir = Folder::new()?;
    let (mut ctl, track) = donor(&dir)?;
    let empty = ctl.append_midi(track)?;
    assert!(region_notes(&ctl, track, empty).is_err());
    // One tick over the limit, then exactly 30 seconds at the final note-off.
    let id = ctl.record_midi(
        track,
        15360,
        vec![midi(0, 120, 60, 70), midi(57500, 101, 67, 92)],
    )?;
    assert!(region_notes(&ctl, TrackId::new(), id).is_err());
    assert!(region_notes(&ctl, track, ClipId::new()).is_err());
    let before = ctl.project().clone();
    assert!(
        region_notes(&ctl, track, id)
            .unwrap_err()
            .to_string()
            .contains("30 seconds")
    );
    assert!(Arc::ptr_eq(&before, ctl.project()));
    ctl.resize_note(before.track(track).unwrap().clip(id).unwrap(), 1, 100)?;
    assert_eq!(region_notes(&ctl, track, id)?[1].end, 1_440_000);
    Ok(())
}

#[test]
fn exact_stereo_phrase_matches_direct_unsliced_performance() -> Result<()> {
    let folder = Folder::new()?;
    // Unsorted input. Release the original key before the two simultaneous
    // attacks; the last will be heard first, then the earlier held key.
    let notes = [
        Note {
            start: 2021,
            end: 5103,
            pitch: 66,
            velocity: 0.25,
        },
        NOTE,
        Note {
            start: 2021,
            end: 3507,
            pitch: 60,
            velocity: 0.75,
        },
    ];
    let owner = ProjectId::new();
    let path = write(voice(0.5)?, RATE, &notes, &folder.project(), owner)?
        .import_path()?
        .to_owned();
    let repeat = write(voice(0.5)?, RATE, &notes, &folder.project(), owner)?
        .import_path()?
        .to_owned();
    assert_ne!(path, repeat);
    assert_eq!(path.parent(), Some(folder.media(owner).as_path()));
    assert_eq!(repeat.parent(), path.parent());
    assert_eq!(fs::read(&path)?, fs::read(&repeat)?);
    assert_eq!(fs::read_dir(&folder.0)?.count(), 2); // project and owner folder
    assert_eq!(fs::read_dir(folder.media(owner))?.count(), 3); // marker and two WAVs
    let mut wav = hound::WavReader::open(path)?;
    let spec = wav.spec();
    assert_eq!(spec.sample_format, hound::SampleFormat::Float);
    assert_eq!(
        (spec.channels, spec.bits_per_sample, spec.sample_rate),
        (2, 32, RATE)
    );
    assert_eq!(wav.duration(), 5103 + 3840);
    let mut v = voice(0.5)?;
    let (mut l, mut r) = (vec![0.; 8943], vec![0.; 8943]);
    v.note_on(60, 1.);
    v.render(&mut l[13..2021], &mut r[13..2021]);
    v.note_off(60);
    v.note_on(66, 0.25);
    v.note_on(60, 0.75);
    v.render(&mut l[2021..3507], &mut r[2021..3507]);
    v.note_off(60);
    v.render(&mut l[3507..5103], &mut r[3507..5103]);
    v.note_off(66);
    v.render(&mut l[5103..], &mut r[5103..]);
    assert_eq!((l[492], r[492]), (0.25, -0.125));
    assert!(l[..492].iter().all(|&v| v == 0.));
    assert!(l[5103] > 0. && l[8942] == 0.);
    let pcm: Vec<f32> = wav.samples().collect::<hound::Result<_>>()?;
    for (i, frame) in pcm.chunks_exact(2).enumerate() {
        assert_eq!(frame, [l[i], r[i]], "frame {i}");
    }
    Ok(())
}

#[test]
fn invalid_windows_or_notes_fail_before_render() {
    let limit = 30 * u64::from(RATE);
    assert!(schedule(RATE, &[Note { end: limit, ..NOTE }]).is_ok());
    assert!(schedule(RATE, &[]).is_err());
    assert!(schedule(RATE, &[NOTE; 4097]).is_err());
    assert!(schedule(u32::MAX, &[NOTE]).is_err());
    for bad in [
        Note {
            end: limit + 1,
            ..NOTE
        },
        Note {
            end: u64::MAX,
            ..NOTE
        },
        Note {
            start: 2021,
            ..NOTE
        },
        Note { pitch: 128, ..NOTE },
        Note {
            velocity: f32::NAN,
            ..NOTE
        },
        Note {
            velocity: f32::INFINITY,
            ..NOTE
        },
        Note {
            velocity: 1.1,
            ..NOTE
        },
        Note {
            velocity: 0.,
            ..NOTE
        },
    ] {
        assert!(schedule(RATE, &[bad]).is_err());
    }
}

#[test]
fn silent_clipped_and_mismatched_prints_leave_no_audio_or_scratch() -> Result<()> {
    let folder = Folder::new()?;
    let owner = ProjectId::new();
    let project = folder.project();
    for level in [0., 3.] {
        assert!(write(voice(level)?, RATE, &[NOTE], &project, owner).is_err());
    }
    assert!(write(voice(0.1)?, 44_100, &[NOTE], &project, owner).is_err());
    assert_eq!(fs::read_dir(folder.media(owner))?.count(), 1);
    Ok(())
}

#[test]
fn occupied_public_name_is_never_replaced() -> Result<()> {
    let folder = Folder::new()?;
    let owner = ProjectId::new();
    let mut dest = Destination::new(&folder.project(), owner, "Grain collision-0.wav")?;
    let existing = folder.media(owner).join("Grain collision-0.wav");
    fs::write(&existing, b"existing audio")?;
    let (stage, mut writer) = dest.scratch()?;
    writer.write_all(b"new audio")?;
    drop(writer);
    publish(&stage, &mut dest, "collision")?;
    let path = PathBuf::from(dest.absolute()?);
    drop(stage);
    assert_ne!(path, existing);
    assert_eq!(fs::read(existing)?, b"existing audio");
    assert_eq!(fs::read(path)?, b"new audio");
    assert_eq!(fs::read_dir(folder.media(owner))?.count(), 3);
    Ok(())
}

#[test]
fn missing_project_and_occupied_family_directory_fail_closed() -> Result<()> {
    let folder = Folder::new()?;
    let owner = ProjectId::new();
    assert!(
        write(
            voice(0.5)?,
            RATE,
            &[NOTE],
            &folder.0.join("Absent.rizz"),
            owner
        )
        .is_err()
    );
    let occupied = folder.media(owner);
    fs::write(&occupied, b"reserved")?;
    assert!(write(voice(0.5)?, RATE, &[NOTE], &folder.project(), owner).is_err());
    assert_eq!(fs::read(occupied)?, b"reserved");
    Ok(())
}

#[cfg(unix)]
#[test]
fn redirected_folder_and_swapped_print_are_rejected_even_with_identical_bytes() -> Result<()> {
    use std::os::unix::fs::symlink;
    let folder = Folder::new()?;
    let owner = ProjectId::new();
    let dir = folder.media(owner);
    let external = Folder::new()?;
    symlink(&external.0, &dir)?;
    assert!(write(voice(0.5)?, RATE, &[NOTE], &folder.project(), owner).is_err());
    assert_eq!(fs::read_dir(&external.0)?.count(), 1);
    fs::remove_file(&dir)?;
    let printed = write(voice(0.5)?, RATE, &[NOTE], &folder.project(), owner)?;
    let path = printed.import_path()?.to_owned();
    let original = external.0.join("Original.wav");
    fs::rename(&path, &original)?;
    fs::copy(&original, &path)?;
    assert!(printed.import_path().is_err());
    fs::remove_file(&path)?;
    symlink(&original, &path)?;
    assert!(printed.import_path().is_err());
    drop(printed);
    assert!(path.is_symlink());
    assert!(original.is_file());
    Ok(())
}
