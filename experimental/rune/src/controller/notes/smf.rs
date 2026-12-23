//! Note-only interchange, matching apps/rizzdaw/src/midi/smf.rs. Use the
//! shipping midly codec directly; the app's dialog and draft are GUI-owned.
use super::{BAR, DocumentController, EXISTING_BARS, Grid, MAX_NOTES, Note};
use anyhow::{Context, Result, ensure};
use midly::{Format, Header, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind};
use rizz_core::{Clip, ClipId, PPQ};
use std::collections::{HashMap, VecDeque};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;

const LIMIT: u64 = 2 << 20;

fn check_extension(path: &Path) -> Result<()> {
    ensure!(
        path.extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("mid") || s.eq_ignore_ascii_case("midi")),
        "Choose a .mid or .midi file"
    );
    Ok(())
}

pub(super) fn load(path: &Path) -> Result<(i64, Vec<Note>)> {
    check_extension(path)?;
    ensure!(path.is_file(), "Choose a regular MIDI file");
    let file = File::open(path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && meta.len() <= LIMIT,
        "MIDI file exceeds 2 MiB"
    );
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 == meta.len(),
        "MIDI file changed during import"
    );
    decode(&bytes)
}

// Stream events from the same bounded snapshot. Never reserve from a file's
// chunk length or event count. Match note offs FIFO per track, channel and key.
fn decode(bytes: &[u8]) -> Result<(i64, Vec<Note>)> {
    let (header, tracks) = midly::parse(bytes).context("Invalid MIDI header")?;
    let Timing::Metrical(ppq) = header.timing else {
        anyhow::bail!("Timecode MIDI is not metrical");
    };
    let ppq = i64::from(ppq.as_int());
    let expected = tracks.size_hint().0;
    ensure!(
        ppq > 0
            && header.format != Format::Sequential
            && (header.format != Format::SingleTrack || expected == 1),
        "Use type 0/1 MIDI with nonzero PPQ"
    );
    // Check the file clock before rounding to project ticks. Even a sparse
    // conductor track's final rest contributes to the musical length.
    let last_pulse = EXISTING_BARS * (BAR / PPQ) * ppq;
    let mut count = 0;
    let mut length = 0;
    let mut starts = 0;
    let mut notes = Vec::new();
    for track in tracks {
        count += 1;
        let mut pending = HashMap::<_, VecDeque<_>>::new();
        let mut absolute = 0;
        let mut ended = false;
        for event in track? {
            ensure!(!ended, "Unexpected data after MIDI track end");
            let event = event?;
            absolute += i64::from(event.delta.as_int());
            ensure!(
                absolute <= last_pulse,
                "MIDI exceeds {EXISTING_BARS} bars of 4/4 including rests · split the file into shorter sections"
            );
            let tick = (absolute * PPQ + ppq / 2) / ppq;
            length = length.max(tick);
            let TrackEventKind::Midi { channel, message } = event.kind else {
                ended = event.kind == TrackEventKind::Meta(MetaMessage::EndOfTrack);
                continue;
            };
            match message {
                MidiMessage::NoteOn { key, vel } if vel.as_int() != 0 => {
                    starts += 1;
                    ensure!(
                        starts <= MAX_NOTES,
                        "MIDI exceeds {MAX_NOTES} notes · split the file into smaller sections"
                    );
                    pending
                        .entry((channel, key))
                        .or_default()
                        .push_back((tick, vel.as_int()));
                }
                MidiMessage::NoteOff { key, .. } | MidiMessage::NoteOn { key, .. } => {
                    if let Some((start, velocity)) = pending
                        .get_mut(&(channel, key))
                        .and_then(VecDeque::pop_front)
                    {
                        let duration = (tick - start).max(1);
                        length = length.max(start + duration);
                        notes.push(Note {
                            start,
                            duration,
                            key: key.as_int(),
                            velocity,
                        });
                    }
                }
                _ => {}
            }
        }
        ensure!(
            ended && starts == notes.len(),
            "Incomplete MIDI track or unclosed notes"
        );
    }
    ensure!(expected == count, "Incorrect MIDI track count");
    ensure!(!notes.is_empty(), "No usable MIDI phrase");
    // A sub-tick strike at the very end still needs a whole project tick.
    ensure!(
        length <= EXISTING_BARS * BAR,
        "Last note needs a tick beyond {EXISTING_BARS} bars · split the file into shorter sections"
    );
    notes.sort_by_key(|n| n.start);
    Ok(((length + BAR - 1) / BAR, notes))
}

fn encode(mut grid: Grid, bpm: f64) -> Result<Vec<u8>> {
    ensure!(!grid.notes.is_empty(), "Add notes before exporting MIDI");
    let tempo = (60_000_000. / bpm).round() as u32;
    let mut events = vec![(0, TrackEventKind::Meta(MetaMessage::Tempo(tempo.into())))];
    // Separate overlapping unisons, skipping the percussion channel.
    let mut free_at = [[0; 16]; 128];
    grid.notes.sort_by_key(|n| n.start);
    for n in &grid.notes {
        let end = n.start + n.duration;
        let (ch, until) = free_at[n.key as usize]
            .iter_mut()
            .enumerate()
            .find(|(i, t)| *i != 9 && **t <= n.start)
            .context("Over 15 simultaneous unisons")?;
        *until = end;
        let midi = |message| TrackEventKind::Midi {
            channel: (ch as u8).into(),
            message,
        };
        let key = n.key.into();
        events.push((
            n.start,
            midi(MidiMessage::NoteOn {
                key,
                vel: n.velocity.into(),
            }),
        ));
        events.push((end, midi(MidiMessage::NoteOff { key, vel: 0.into() })));
    }
    events.push((
        grid.bars * BAR,
        TrackEventKind::Meta(MetaMessage::EndOfTrack),
    ));
    events.sort_by_key(|event| event.0);
    let mut smf = Smf::new(Header::new(
        Format::SingleTrack,
        Timing::Metrical((PPQ as u16).into()),
    ));
    let mut prev = 0;
    smf.tracks.push(
        events
            .into_iter()
            .map(|(tick, kind)| {
                let delta = ((tick - prev) as u32).into();
                prev = tick;
                TrackEvent { delta, kind }
            })
            .collect(),
    );
    let mut bytes = vec![];
    smf.write_std(&mut bytes)?;
    let (bars, mut back) = decode(&bytes)?;
    let order = |n: &Note| (n.start, n.key, n.duration, n.velocity);
    back.sort_unstable_by_key(order);
    grid.notes.sort_unstable_by_key(order);
    ensure!(
        bars == grid.bars && back == grid.notes,
        "MIDI verification failed"
    );
    Ok(bytes)
}

impl DocumentController {
    pub fn export_midi(&self, source: &Arc<Clip>, path: &Path) -> Result<()> {
        check_extension(path)?;
        ensure!(
            self.project()
                .tracks()
                .iter()
                .any(|t| t.clip(source.id()).is_some_and(|c| Arc::ptr_eq(c, source))),
            "MIDI clip changed · select again"
        );
        let bytes = encode(Self::midi_grid(source)?, self.project().tempo().get())?;
        let staging = path.with_file_name(format!(".midi-{}.tmp", ClipId::new()));
        let mut file = File::create_new(&staging)?;
        let result = (|| {
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            fs::hard_link(&staging, path)
                .context("Choose a new MIDI filename on a volume supporting hard links")
        })();
        let _ = fs::remove_file(staging);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controller::notes::tests::Folder;

    #[test]
    fn long_smf_keeps_conductor_rests_and_late_off_grid_note_at_project_tempo() -> Result<()> {
        // Type 1, 480 PPQ. The conductor specifies 60 BPM and ends on pulse
        // 122880. Track two has just one attack, at pulse 121019, for 471.
        let raw = b"MThd\0\0\0\x06\0\x01\0\x02\x01\xe0\
                    MTrk\0\0\0\x0d\0\xff\x51\x03\x0f\x42\x40\x87\xc0\0\xff\x2f\0\
                    MTrk\0\0\0\x0f\x87\xb1\x3b\x92\x40\x5d\x83\x57\x82\x40\0\0\xff\x2f\0";
        let dir = Folder(std::env::temp_dir().join(format!("long-smf-{}", ClipId::new())));
        fs::create_dir(&dir.0)?;
        let path = DocumentController::create(&dir.0.join("Long.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let track = ctl.project().tracks()[0].id();
        let input = dir.0.join("long.mid");
        let before = ctl.project().clone();
        let mut over = *raw;
        over[31] = 1; // Conductor rest exceeds the pattern by one pulse.
        fs::write(&input, over)?;
        let err = ctl.import_midi(track, &input).unwrap_err();
        assert!(err.to_string().contains("64 bars"), "{err}");
        assert!(Arc::ptr_eq(&before, ctl.project()));

        fs::write(&input, raw)?;
        let id = ctl.import_midi(track, &input)?;
        let source = ctl.project().tracks()[0].clip(id).unwrap().clone();
        assert_eq!(ctl.project().tempo().get(), 120.);
        assert_eq!(source.length().get(), 245_760);
        assert_eq!(ctl.note_span(&source, &[0])?.frames, 6_050_950..6_074_500);
        let expected = Note {
            start: 242_038,
            duration: 942,
            key: 64,
            velocity: 93,
        };
        let output = dir.0.join("export.mid");
        ctl.export_midi(&source, &output)?;
        assert_eq!(load(&output)?, (64, vec![expected]));
        let reopened = DocumentController::open(ctl.save_copy()?, true)?;
        let saved = reopened.project().tracks()[0].clip(id).unwrap();
        assert_eq!(DocumentController::midi_grid(saved)?.notes, [expected]);
        ctl.quantize_midi(&source)?;
        let snapped = ctl.project().tracks()[0].clip(id).unwrap();
        assert_eq!(
            DocumentController::midi_grid(snapped)?.notes,
            [Note {
                start: 241_920,
                ..expected
            }]
        );
        assert!(ctl.undo()? && ctl.undo()?);
        assert!(Arc::ptr_eq(&before, ctl.project()));
        Ok(())
    }
}
