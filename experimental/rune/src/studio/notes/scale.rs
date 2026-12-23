//! Scale-lock pitch rules for the piano roll. Pure pitch math over the five
//! pattern spellings; no document, viewport, or controller state lives here.
use rizz_engine::music::pattern::Scale;
use rizz_engine::music::scale;

/// Whether `key` belongs to the clip's current key. Chromatic contains every
/// MIDI key, so callers that paint nonmembers also check the spelling.
pub(super) fn in_scale(root: u8, mode: Scale, key: u8) -> bool {
    scale::contains(key, root, mode.into())
}

/// True when the key is a nonmember of a non-chromatic key.
pub(super) fn outside(root: u8, mode: Scale, key: u8) -> bool {
    mode != Scale::Chromatic && !in_scale(root, mode, key)
}

fn all_keys(root: u8, mode: Scale) -> Vec<u8> {
    let spelling = mode.into();
    (0..=127)
        .filter(|&key| scale::contains(key, root, spelling))
        .collect()
}

/// Snap a pitch to the nearest key tone when the lock is enabled. Ties follow
/// `scale::snap` (downward) and MIDI boundaries stay inside 0..=127.
pub(super) fn place(root: u8, mode: Scale, key: u8, locked: bool) -> u8 {
    if locked {
        scale::snap(key, root, mode.into(), scale::SnapDirection::Nearest)
    } else {
        key
    }
}

/// Move to the next/previous key tone for step entry while locked. Unlike a
/// raw semitone shift this never skips past the key or stalls on a boundary.
pub(super) fn step_root_in_scale(root: u8, mode: Scale, key: i16, up: bool) -> Option<u8> {
    if !(0..=127).contains(&key) {
        return None;
    }
    if mode == Scale::Chromatic {
        let next = key + if up { 1 } else { -1 };
        return (0..=127).contains(&next).then_some(next as u8);
    }
    let seed = if up {
        if key >= 127 {
            return None;
        }
        (key + 1) as u8
    } else {
        if key <= 0 {
            return None;
        }
        (key - 1) as u8
    };
    let direction = if up {
        scale::SnapDirection::Up
    } else {
        scale::SnapDirection::Down
    };
    let snapped = scale::snap(seed, root, mode.into(), direction);
    if !in_scale(root, mode, snapped)
        || if up {
            snapped <= key as u8
        } else {
            snapped >= key as u8
        }
    {
        return None;
    }
    Some(snapped)
}

/// Constrain laid-in step tones to the key while keeping them strictly
/// ascending. Overflow pitches stay untouched so existing capacity checks
/// reject the whole voicing instead of silently hiding a voice.
pub(super) fn lock_tones(root: u8, mode: Scale, tones: &[u8]) -> Vec<u8> {
    if mode == Scale::Chromatic {
        return tones.to_vec();
    }
    let mut out = Vec::with_capacity(tones.len());
    for &tone in tones {
        if tone > 127 {
            out.push(tone);
            continue;
        }
        let mut key = place(root, mode, tone, true);
        if let Some(&last) = out.last()
            && key <= last
            && last < 127
        {
            key = scale::snap(last + 1, root, mode.into(), scale::SnapDirection::Up);
            if key <= last {
                key = last + 1;
            }
        }
        out.push(key);
    }
    out
}

/// One selected pitch edit under lock. Single-step edits move by scale degree;
/// octave shifts preserve the degree; off-scale material is refused instead
/// of being silently rewritten.
pub(super) fn transpose_locked(
    root: u8,
    mode: Scale,
    key: u8,
    semitones: i16,
) -> Result<u8, &'static str> {
    if mode == Scale::Chromatic {
        let target = i16::from(key) + semitones;
        return u8::try_from(target)
            .ok()
            .filter(|&target| target <= 127)
            .ok_or("Transpose would exceed MIDI pitch range");
    }
    if !in_scale(root, mode, key) {
        return Err("Fit the note to the scale first");
    }
    if semitones == 0 {
        return Ok(key);
    }
    if semitones.is_multiple_of(12) {
        let target = i16::from(key) + semitones;
        return u8::try_from(target)
            .ok()
            .filter(|&target| target <= 127)
            .ok_or("Transpose would exceed MIDI pitch range");
    }
    let keys = all_keys(root, mode);
    if semitones == 1 || semitones == -1 {
        let index = keys
            .binary_search(&key)
            .map_err(|_| "Fit the note to the scale first")?;
        let next = if semitones > 0 {
            index.checked_add(1)
        } else {
            index.checked_sub(1)
        };
        return next
            .and_then(|index| keys.get(index))
            .copied()
            .ok_or("Degree outside MIDI range");
    }
    let target = (i16::from(key) + semitones).clamp(0, 127) as u8;
    Ok(scale::snap(
        target,
        root,
        mode.into(),
        scale::SnapDirection::Nearest,
    ))
}

/// Whole-pattern semitone transpose must keep every resulting pitch in the
/// key. Check all notes before the controller mutates anything.
pub(super) fn pattern_transpose_ready(
    root: u8,
    mode: Scale,
    keys: impl IntoIterator<Item = u8>,
    semitones: i8,
) -> Result<(), &'static str> {
    for key in keys {
        let target = i16::from(key) + i16::from(semitones);
        let target = u8::try_from(target)
            .ok()
            .filter(|&target| target <= 127)
            .ok_or("Transpose would exceed MIDI pitch range")?;
        if !in_scale(root, mode, target) {
            return Err("transpose would leave the key");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn place_snaps_only_under_lock_and_respects_ties() {
        assert_eq!(place(6, Scale::Minor, 65, true), 64);
        assert_eq!(place(6, Scale::Minor, 65, false), 65);
        assert_eq!(place(6, Scale::Minor, 61, true), 61);
        assert_eq!(place(0, Scale::MajorPentatonic, 5, true), 4);
        assert_eq!(place(0, Scale::MajorPentatonic, 6, true), 7);
        assert_eq!(place(0, Scale::Chromatic, 66, true), 66);
        assert_eq!(place(0, Scale::Major, 127, true), 127);
        assert_eq!(place(1, Scale::Major, 127, true), 126);
    }

    #[test]
    fn locked_step_and_transpose_keep_degrees_and_refuse_off_scale() {
        assert_eq!(step_root_in_scale(6, Scale::Minor, 60, true), Some(61));
        assert_eq!(step_root_in_scale(6, Scale::Minor, 60, false), Some(59));
        assert_eq!(step_root_in_scale(0, Scale::Major, 60, true), Some(62));
        assert_eq!(step_root_in_scale(0, Scale::Major, 60, false), Some(59));
        assert_eq!(step_root_in_scale(6, Scale::Minor, 61, false), Some(59));
        assert_eq!(step_root_in_scale(0, Scale::Major, 0, false), None);
        assert_eq!(step_root_in_scale(0, Scale::Major, 127, true), None);
        assert_eq!(step_root_in_scale(0, Scale::Chromatic, 60, true), Some(61));
        assert_eq!(step_root_in_scale(0, Scale::Chromatic, 127, true), None);

        assert_eq!(transpose_locked(6, Scale::Minor, 64, 1), Ok(66));
        assert_eq!(transpose_locked(6, Scale::Minor, 64, -1), Ok(62));
        assert_eq!(transpose_locked(6, Scale::Minor, 64, 12), Ok(76));
        assert_eq!(transpose_locked(6, Scale::Minor, 64, -12), Ok(52));
        assert_eq!(
            transpose_locked(6, Scale::Minor, 65, 1),
            Err("Fit the note to the scale first")
        );
        assert_eq!(
            transpose_locked(6, Scale::Minor, 126, 1),
            Err("Degree outside MIDI range")
        );
        assert_eq!(
            transpose_locked(6, Scale::Minor, 116, 12),
            Err("Transpose would exceed MIDI pitch range")
        );
        assert_eq!(transpose_locked(0, Scale::Chromatic, 60, 1), Ok(61));
        assert_eq!(
            transpose_locked(0, Scale::Chromatic, 127, 1),
            Err("Transpose would exceed MIDI pitch range")
        );
    }

    #[test]
    fn locked_tones_snap_voicings_strictly_and_keep_overflow() {
        assert_eq!(lock_tones(6, Scale::Minor, &[66, 70, 73]), [66, 69, 73]);
        assert_eq!(lock_tones(6, Scale::Minor, &[64, 65]), [64, 66]);
        assert_eq!(lock_tones(6, Scale::Minor, &[128]), [128]);
        assert_eq!(lock_tones(0, Scale::Chromatic, &[60, 61]), [60, 61]);
        assert_eq!(lock_tones(6, Scale::Minor, &[60]), [59]);
    }

    #[test]
    fn pattern_transpose_checks_every_note_before_any_change() {
        assert_eq!(
            pattern_transpose_ready(0, Scale::Major, [60, 64, 67], 1),
            Err("transpose would leave the key")
        );
        assert_eq!(
            pattern_transpose_ready(0, Scale::Major, [60, 64, 67], -1),
            Err("transpose would leave the key")
        );
        assert_eq!(
            pattern_transpose_ready(0, Scale::Major, [60, 64, 67], 12),
            Ok(())
        );
        assert_eq!(
            pattern_transpose_ready(0, Scale::Major, [127], 1),
            Err("Transpose would exceed MIDI pitch range")
        );
        assert_eq!(
            pattern_transpose_ready(6, Scale::Minor, [65], 1),
            Err("transpose would leave the key")
        );
    }
}
