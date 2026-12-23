//! Written selection only: no viewport, playback, ghost or draft pitches.
use super::{BAR, MidiNote, Stamp, pitch, pitch_class};

pub(super) struct Reading {
    pub face: String,
    pub detail: String,
}

/// One chord-lane entry derived from committed MIDI notes, never from the
/// step-entry preview. `tick` is the earliest source onset of the chord.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Lane {
    pub tick: i64,
    pub face: String,
    pub detail: String,
}

impl Lane {
    /// Timing keeps bar:beat for familiar reading and the exact source tick
    /// so off-beat, off-grid or rolled chords cannot collide visually.
    pub fn caption(&self) -> String {
        let beat = BAR / 4;
        format!(
            "{}:{} {} @{}",
            self.tick / BAR + 1,
            self.tick % BAR / beat + 1,
            self.face,
            self.tick
        )
    }
}

fn interval(distance: u8) -> String {
    let simple = [
        "unison",
        "minor 2nd",
        "major 2nd",
        "minor 3rd",
        "major 3rd",
        "perfect 4th",
        "tritone",
        "perfect 5th",
        "minor 6th",
        "major 6th",
        "minor 7th",
        "major 7th",
    ][usize::from(distance % 12)];
    let octaves = distance / 12;
    if octaves == 0 {
        return simple.into();
    }
    let unit = if octaves == 1 { "octave" } else { "octaves" };
    if distance.is_multiple_of(12) {
        format!("{octaves} {unit}")
    } else {
        format!("{octaves} {unit} + {simple}")
    }
}

fn bit(key: u8) -> u16 {
    1 << (key % 12)
}

// Match the entire pitch-class set. Try the bass first for readability,
// but keep every matching root, including symmetric and suspended voicings.
fn chords(mask: u16, bass: u8) -> Vec<(String, String)> {
    let (_, major, maj) = Stamp::Major.shape();
    let (_, minor, min) = Stamp::Minor.shape();
    let (_, dominant, dom) = Stamp::Dominant.shape();
    let shapes: &[(&str, &str, &[u8])] = &[
        ("", major, maj),
        ("m", minor, min),
        ("7", dominant, dom),
        ("dim", "diminished triad", &[0, 3, 6]),
        ("aug", "augmented triad", &[0, 4, 8]),
        ("sus2", "suspended second", &[0, 2, 7]),
        ("sus4", "suspended fourth", &[0, 5, 7]),
        ("6", "major sixth", &[0, 4, 7, 9]),
        ("m6", "minor sixth", &[0, 3, 7, 9]),
        ("maj7", "major seventh", &[0, 4, 7, 11]),
        ("m7", "minor seventh", &[0, 3, 7, 10]),
        ("m(maj7)", "minor major seventh", &[0, 3, 7, 11]),
        ("m7b5", "half-diminished seventh", &[0, 3, 6, 10]),
        ("dim7", "diminished seventh", &[0, 3, 6, 9]),
    ];
    let mut matches = Vec::new();
    for root in bass % 12..bass % 12 + 12 {
        if mask & bit(root) == 0 {
            continue;
        }
        for &(suffix, name, tones) in shapes {
            if tones.len() != mask.count_ones() as usize
                || !tones.iter().all(|&offset| mask & bit(root + offset) != 0)
            {
                continue;
            }
            let mut symbol = format!("{}{suffix}", pitch_class(root));
            if root != bass % 12 {
                symbol.push('/');
                symbol.push_str(pitch_class(bass));
            }
            matches.push((symbol, format!("{} {name}", pitch_class(root))));
        }
    }
    matches
}

pub(super) fn read(notes: &[MidiNote], group: &[usize]) -> Option<Reading> {
    if group.len() < 2 {
        return None;
    }
    let (mut bass, mut top, mut mask) = (127, 0, 0);
    let (mut latest, mut release) = (i64::MIN, i64::MAX);
    for &index in group {
        let n = notes.get(index)?;
        bass = bass.min(n.key);
        top = top.max(n.key);
        mask |= bit(n.key);
        latest = latest.max(n.start);
        release = release.min(n.start.checked_add(n.duration)?);
    }
    // A chain of pairwise overlaps is not a chord. The intersection of all
    // half-open source spans must contain at least one tick, doubles included.
    let overlap = latest < release;
    let count = group.len();
    let reading = |face: String, explanation: String| Reading {
        face,
        detail: format!("{count} selected notes as written. {explanation}"),
    };
    if count == 2 {
        let distance = top - bass;
        let name = interval(distance);
        let timing = if overlap { "overlapping" } else { "separate" };
        return Some(reading(
            format!("{name} · {distance} st"),
            format!(
                "{} and {}, {timing}: {name}, {distance} semitones.",
                pitch(bass),
                pitch(top)
            ),
        ));
    }
    if !overlap {
        return Some(reading(
            "Phrase".into(),
            "No common overlap. Select notes that share a tick to identify a chord.".into(),
        ));
    }
    let classes = (0..12)
        .filter(|&key| mask & bit(key) != 0)
        .map(pitch_class)
        .collect::<Vec<_>>()
        .join(" ");
    let names = chords(mask, bass);
    let (face, description) = match names.as_slice() {
        [] => (format!("Pitches: {classes}"), "No exact chord match".into()),
        [(symbol, name)] => (symbol.clone(), format!("{name} ({symbol})")),
        _ => {
            let symbols = names
                .iter()
                .map(|(s, _)| s.as_str())
                .collect::<Vec<_>>()
                .join(" or ");
            let alternatives = names
                .iter()
                .map(|(_, n)| n.as_str())
                .collect::<Vec<_>>()
                .join(" or ");
            (format!("? {symbols}"), format!("Ambiguous: {alternatives}"))
        }
    };
    Some(reading(
        face,
        format!(
            "{description}. Bass {}. Pitch classes: {classes}. Shared source tick {latest}.",
            pitch(bass)
        ),
    ))
}

fn group_stats(notes: &[MidiNote], group: &[usize]) -> Option<(u16, u8, usize)> {
    let mut mask = 0u16;
    let mut bass = 127u8;
    for &index in group {
        let note = notes.get(index)?;
        mask |= bit(note.key);
        bass = bass.min(note.key);
    }
    (mask.count_ones() >= 3).then_some((mask, bass, group.len()))
}

fn chord_face(mask: u16, bass: u8) -> (String, String, String) {
    let classes = (0..12)
        .filter(|&key| mask & bit(key) != 0)
        .map(pitch_class)
        .collect::<Vec<_>>()
        .join(" ");
    let names = chords(mask, bass);
    let (face, description) = match names.as_slice() {
        [] => (
            format!("Pitches: {classes}"),
            "No exact chord match".to_owned(),
        ),
        [(symbol, name)] => (symbol.clone(), format!("{name} ({symbol})")),
        _ => {
            let symbols = names
                .iter()
                .map(|(s, _)| s.as_str())
                .collect::<Vec<_>>()
                .join(" or ");
            let alternatives = names
                .iter()
                .map(|(_, n)| n.as_str())
                .collect::<Vec<_>>()
                .join(" or ");
            (format!("? {symbols}"), format!("Ambiguous: {alternatives}"))
        }
    };
    (face, description, classes)
}

/// Derive the chord lane from committed MIDI. Simultaneous stacks are grouped
/// by exact onset; staggered stacks are grouped by a shared release whose
/// common half-open span still contains sound. A note merely ending where
/// another chord begins never joins it.
pub(super) fn lane(notes: &[MidiNote]) -> Vec<Lane> {
    use std::collections::BTreeMap;
    let mut starts: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    let mut releases: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for (index, note) in notes.iter().enumerate() {
        starts.entry(note.start).or_default().push(index);
        if let Some(end) = note.start.checked_add(note.duration) {
            releases.entry(end).or_default().push(index);
        }
    }
    let mut candidates: Vec<(i64, Vec<usize>)> = Vec::new();
    for (&tick, group) in &starts {
        if group_stats(notes, group).is_some() {
            candidates.push((tick, group.clone()));
        }
    }
    for (&release, group) in &releases {
        if group_stats(notes, group).is_none() {
            continue;
        }
        let mut first = i64::MAX;
        let mut latest = i64::MIN;
        for &index in group {
            let start = notes[index].start;
            first = first.min(start);
            latest = latest.max(start);
        }
        // Simultaneous stacks already came from the onset map. A rolled stack
        // shares one release and has a non-empty common intersection.
        if first != latest && latest < release {
            candidates.push((first, group.clone()));
        }
    }
    candidates.sort_by_key(|(tick, group)| (*tick, std::cmp::Reverse(group.len())));
    let mut by_tick: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for (tick, group) in candidates {
        by_tick.entry(tick).or_insert(group);
    }
    let mut result = Vec::with_capacity(by_tick.len());
    for (tick, group) in by_tick {
        let Some((mask, bass, count)) = group_stats(notes, &group) else {
            continue;
        };
        let (face, description, classes) = chord_face(mask, bass);
        result.push(Lane {
            tick,
            face,
            detail: format!(
                "{description}. Bass {}. Pitch classes: {classes}. {count} notes. Source tick {tick}.",
                pitch(bass)
            ),
        });
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(key: u8, start: i64) -> MidiNote {
        MidiNote {
            key,
            start,
            duration: 100,
            velocity: 90,
        }
    }

    fn together(keys: &[u8]) -> Reading {
        let notes: Vec<_> = keys.iter().map(|&key| note(key, 17)).collect();
        read(&notes, &(0..notes.len()).collect::<Vec<_>>()).unwrap()
    }

    #[test]
    fn dyads_retain_register_and_distinguish_successive_notes() {
        for (distance, name) in [
            (0, "unison"),
            (3, "minor 3rd"),
            (6, "tritone"),
            (7, "perfect 5th"),
            (12, "1 octave"),
            (16, "1 octave + major 3rd"),
            (24, "2 octaves"),
            (127, "10 octaves + perfect 5th"),
        ] {
            assert_eq!(
                together(&[distance, 0]).face,
                format!("{name} · {distance} st")
            );
        }
        let pair = [note(67, 0), note(60, 100)];
        let reading = read(&pair, &[1, 0]).unwrap();
        assert!(reading.detail.contains("C4 and G4, separate"));
        assert!(read(&pair, &[0]).is_none());
        assert!(read(&pair, &[0, 2]).is_none());
    }

    #[test]
    fn exact_chords_use_the_lowest_key_across_octaves_and_doubles() {
        for (keys, expected) in [
            (&[72, 67, 52, 64, 67][..], "C/E"),
            (&[55, 60, 63], "Cm/G"),
            (&[70, 72, 76, 79], "C7/A#"),
            (&[59, 60, 64, 67], "Cmaj7/B"),
            (&[66, 69, 72], "F#dim"),
            (&[127, 120, 124], "C"),
        ] {
            assert_eq!(together(keys).face, expected);
        }
        let extra = together(&[60, 64, 67, 73]);
        assert_eq!(extra.face, "Pitches: C C# E G");
        assert!(extra.detail.contains("No exact chord match"));
    }

    #[test]
    fn equivalent_roots_are_not_decided_by_bass_or_attack_order() {
        assert_eq!(together(&[60, 64, 67, 69]).face, "? C6 or Am7/C");
        assert_eq!(together(&[69, 72, 76, 79]).face, "? Am7 or C6/A");
        assert_eq!(together(&[60, 62, 67]).face, "? Csus2 or Gsus4/C");
        assert_eq!(together(&[60, 64, 68]).face, "? Caug or Eaug/C or G#aug/C");
        let symmetric = together(&[60, 63, 66, 69]);
        assert_eq!(symmetric.face, "? Cdim7 or D#dim7/C or F#dim7/C or Adim7/C");
        assert!(symmetric.detail.contains("Ambiguous"));
    }

    #[test]
    fn half_open_intersection_not_a_bucket_or_union_of_the_phrase() {
        let mut notes = [note(67, 100), note(64, 33), note(60, 0), note(61, 17)];
        let group = [2, 0, 1];
        assert_eq!(read(&notes, &group).unwrap().face, "Phrase");
        notes[0].start = 99;
        let chord = read(&notes, &group).unwrap();
        assert_eq!(chord.face, "C");
        assert!(chord.detail.contains("Shared source tick 99"));
        let passage: Vec<_> = (0..1024)
            .map(|i| note([60, 64, 67][i % 3], i as i64 * 100))
            .collect();
        assert_eq!(
            read(&passage, &(0..1024).collect::<Vec<_>>()).unwrap().face,
            "Phrase"
        );
    }

    fn lane_note(key: u8, start: i64, duration: i64) -> MidiNote {
        MidiNote {
            key,
            start,
            duration,
            velocity: 90,
        }
    }

    #[test]
    fn lane_uses_exact_source_timing_inversions_and_common_release_strums() {
        let notes = [
            // Rolled C major with a common release: the bass shows C/E.
            lane_note(64, 0, 480),
            lane_note(67, 115, 365),
            lane_note(72, 230, 250),
            // Second-inversion F major on the exact following beat.
            lane_note(69, 480, 480),
            lane_note(72, 480, 480),
            lane_note(77, 480, 480),
            // Off-grid chord: bar:beat floors while the exact tick stays visible.
            lane_note(67, 1201, 200),
            lane_note(71, 1201, 200),
            lane_note(74, 1201, 200),
        ];
        let entries = lane(&notes);
        assert_eq!(
            entries.iter().map(|entry| entry.tick).collect::<Vec<_>>(),
            [0, 480, 1201]
        );
        assert_eq!(entries[0].face, "C/E");
        assert_eq!(entries[1].face, "F/A");
        assert_eq!(entries[2].face, "G");
        assert_eq!(entries[0].caption(), "1:1 C/E @0");
        assert_eq!(entries[1].caption(), "1:1 F/A @480");
        assert_eq!(entries[2].caption(), "1:2 G @1201");
        assert!(entries[0].detail.contains("C major triad (C/E)"));
        assert!(entries[0].detail.contains("Bass E4"));
        assert!(entries[2].detail.contains("Source tick 1201"));
    }

    #[test]
    fn lane_does_not_merge_a_release_into_the_next_chord_or_count_dyads() {
        let notes = [
            lane_note(60, 0, 480),
            lane_note(64, 480, 480),
            lane_note(67, 480, 480),
            lane_note(72, 480, 480),
        ];
        let entries = lane(&notes);
        assert_eq!(entries.len(), 1);
        assert_eq!((entries[0].tick, entries[0].face.as_str()), (480, "C/E"));
        let dyad = [
            lane_note(60, 0, 480),
            lane_note(60, 0, 480),
            lane_note(64, 0, 480),
        ];
        assert!(lane(&dyad).is_empty());
    }
}
