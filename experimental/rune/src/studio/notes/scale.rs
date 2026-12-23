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
    if semitones % 12 == 0 {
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

/// Visible MIDI keys for a viewport slice. Unfolded rows are the chromatic
/// window; folded rows are the first `count` key tones at or above `low`,
/// clamped to the top slice so rows never run past MIDI 127.
pub(super) fn rows(root: u8, mode: Scale, low: u8, count: u8, fold: bool) -> Vec<u8> {
    let count = usize::from(count);
    if !fold {
        return (low..=127).take(count).collect();
    }
    if count == 0 {
        return Vec::new();
    }
    let keys = all_keys(root, mode);
    let start = keys.partition_point(|&key| key < low);
    let max_start = keys.len().saturating_sub(count);
    let start = start.min(max_start);
    keys[start..(start + count).min(keys.len())].to_vec()
}

/// Clamp a pitch anchor against the visible row map. Folded views normalize
/// `low` to a key tone so the first visible row is always the stored anchor.
pub(super) fn clamp_low(root: u8, mode: Scale, low: u8, count: u8, fold: bool) -> u8 {
    if count == 0 {
        return low;
    }
    if !fold {
        return low.min(128u8.saturating_sub(count));
    }
    let keys = all_keys(root, mode);
    let count = usize::from(count).min(keys.len());
    if count == 0 {
        return low;
    }
    let max_start = keys.len() - count;
    let start = keys.partition_point(|&key| key < low).min(max_start);
    keys[start]
}

/// Number of key tones in the inclusive range `bass..=top`.
pub(super) fn key_span(root: u8, mode: Scale, bass: u8, top: u8) -> usize {
    let keys = all_keys(root, mode);
    let first = keys.partition_point(|&key| key < bass);
    let end = keys.partition_point(|&key| key <= top);
    end.saturating_sub(first)
}

/// Octave-aware scroll used by the pitch up/down buttons, in semitones.
pub(super) fn scroll_low(
    root: u8,
    mode: Scale,
    low: u8,
    count: u8,
    fold: bool,
    semitones: i32,
) -> u8 {
    let raw = (i32::from(low) + semitones).clamp(0, 127) as u8;
    clamp_low(root, mode, raw, count, fold)
}

/// Row-aware scroll used by plain wheel input: one notch moves one visible
/// row in both unfolded and folded views.
pub(super) fn shift_rows_low(
    root: u8,
    mode: Scale,
    low: u8,
    count: u8,
    fold: bool,
    delta: i64,
) -> u8 {
    if !fold {
        let raw = (i64::from(low) + delta).clamp(0, 127) as u8;
        return clamp_low(root, mode, raw, count, false);
    }
    let keys = all_keys(root, mode);
    let max_start = keys.len().saturating_sub(usize::from(count));
    let base = clamp_low(root, mode, low, count, true);
    let index = keys.binary_search(&base).unwrap_or(0).min(max_start);
    let next = (index as i64 + delta).clamp(0, max_start as i64) as usize;
    keys.get(next).copied().unwrap_or(base)
}

/// Minimal pitch scroll to bring one note row into view. Off-scale keys are
/// not shown in folded mode, so they leave the viewport anchor untouched.
pub(super) fn reveal_low(root: u8, mode: Scale, low: u8, count: u8, key: u8, fold: bool) -> u8 {
    if !fold {
        let count = count.max(1);
        let mut next = low.min(128u8.saturating_sub(count));
        if key < low {
            next = key;
        } else if key >= low.saturating_add(count) {
            next = key.saturating_sub(count - 1);
        }
        return clamp_low(root, mode, next, count, false);
    }
    let base = clamp_low(root, mode, low, count, true);
    let visible = rows(root, mode, base, count, true);
    let Some(&first) = visible.first() else {
        return base;
    };
    let Some(&last) = visible.last() else {
        return base;
    };
    if key < first {
        if in_scale(root, mode, key) {
            clamp_low(root, mode, key, count, true)
        } else {
            base
        }
    } else if key > last {
        if !in_scale(root, mode, key) {
            return base;
        }
        let keys = all_keys(root, mode);
        let Some(index) = keys.binary_search(&key).ok() else {
            return base;
        };
        let count = usize::from(count).max(1).min(keys.len());
        let start = index.saturating_sub(count - 1);
        clamp_low(root, mode, keys[start], count as u8, true)
    } else {
        base
    }
}

/// Keep the anchor row under the pointer when pitch zoom changes the visible
/// row count. Chromatic views retain the previous arithmetic exactly.
pub(super) fn zoom_low(
    root: u8,
    mode: Scale,
    low: u8,
    old_count: u8,
    new_count: u8,
    anchor: f32,
    fold: bool,
) -> u8 {
    if new_count == 0 {
        return low;
    }
    let offset = |count: u8| {
        (anchor * f32::from(count))
            .floor()
            .clamp(0., f32::from(count.saturating_sub(1))) as usize
    };
    let old = rows(root, mode, low, old_count, fold);
    if old.is_empty() {
        return clamp_low(root, mode, low, new_count, fold);
    }
    if !fold {
        let old_off = offset(old_count) as i32;
        let new_off = offset(new_count) as i32;
        let next = (i32::from(low) + old_off - new_off)
            .clamp(0, i32::from(128u8.saturating_sub(new_count)));
        return next as u8;
    }
    let anchor_key = old[offset(old_count).min(old.len() - 1)];
    let keys = all_keys(root, mode);
    let Ok(index) = keys.binary_search(&anchor_key) else {
        return clamp_low(root, mode, low, new_count, true);
    };
    let count = usize::from(new_count).min(keys.len());
    if count == 0 {
        return clamp_low(root, mode, low, new_count, true);
    }
    let max_start = keys.len() - count;
    let start = index.saturating_sub(offset(new_count)).min(max_start);
    keys[start]
}

/// Translate a vertical drag by visible row delta. Folded views stay on the
/// drawn row map; locked chromatic drags snap the requested pitch, while a
/// zero row delta preserves existing off-scale material.
pub(super) fn drag_key(
    root: u8,
    mode: Scale,
    low: u8,
    count: u8,
    fold: bool,
    locked: bool,
    origin: u8,
    row_delta: i32,
) -> Option<u8> {
    if fold {
        let pitches = rows(root, mode, low, count, true);
        if pitches.is_empty() {
            return Some(origin);
        }
        let index = pitches.binary_search(&origin).ok()?;
        let next = (index as i32 + row_delta).clamp(0, pitches.len() as i32 - 1) as usize;
        return pitches.get(next).copied();
    }
    let raw = (i32::from(origin) + row_delta).clamp(0, 127) as u8;
    if locked && row_delta != 0 {
        Some(place(root, mode, raw, true))
    } else {
        Some(raw)
    }
}

/// Shared pitch map for one frame of the piano roll: construction, labels,
/// cells, hit testing, ghosts and drag mapping all read the same rows.
#[derive(Clone, Copy)]
pub(super) struct Map {
    pub root: u8,
    pub mode: Scale,
    pub low: u8,
    pub rows: u8,
    pub fold: bool,
}

impl Map {
    pub(super) fn new(root: u8, mode: Scale, low: u8, rows: u8, fold: bool) -> Self {
        Self {
            root,
            mode,
            low,
            rows,
            fold,
        }
    }

    pub(super) fn pitches(self) -> Vec<u8> {
        rows(self.root, self.mode, self.low, self.rows, self.fold)
    }

    pub(super) fn in_scale(self, key: u8) -> bool {
        in_scale(self.root, self.mode, key)
    }

    pub(super) fn outside(self, key: u8) -> bool {
        outside(self.root, self.mode, key)
    }

    pub(super) fn place(self, locked: bool, key: u8) -> u8 {
        place(self.root, self.mode, key, locked)
    }

    pub(super) fn drag_key(self, locked: bool, origin: u8, row_delta: i32) -> Option<u8> {
        drag_key(
            self.root, self.mode, self.low, self.rows, self.fold, locked, origin, row_delta,
        )
    }

    pub(super) fn step_key(self, origin: u8, row_delta: i32) -> u8 {
        let pitches = self.pitches();
        if pitches.is_empty() {
            return origin;
        }
        let index = pitches
            .binary_search(&origin)
            .unwrap_or_else(|index| index.min(pitches.len() - 1));
        let next = (index as i32 + row_delta).clamp(0, pitches.len() as i32 - 1) as usize;
        pitches[next]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn place_snaps_only_under_lock_and_respects_ties() {
        assert_eq!(place(6, Scale::Minor, 65, true), 64);
        assert_eq!(place(6, Scale::Minor, 65, false), 65);
        assert_eq!(place(6, Scale::Minor, 61, true), 61);
        assert_eq!(place(0, Scale::Pentatonic, 5, true), 4);
        assert_eq!(place(0, Scale::Pentatonic, 6, true), 7);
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
        // Readiness checks every resulting pitch against the key; an off-scale
        // source may enter the key, while a result outside the key refuses.
        assert_eq!(pattern_transpose_ready(6, Scale::Minor, [65], 1), Ok(()));
        assert_eq!(
            pattern_transpose_ready(6, Scale::Minor, [65], 12),
            Err("transpose would leave the key")
        );
    }

    #[test]
    fn folded_rows_slice_key_tones_and_clamp_at_edges() {
        assert_eq!(
            rows(6, Scale::Minor, 0, 12, true),
            [1, 2, 4, 6, 8, 9, 11, 13, 14, 16, 18, 20]
        );
        assert_eq!(clamp_low(6, Scale::Minor, 0, 12, true), 1);
        assert_eq!(
            rows(6, Scale::Minor, 61, 12, true),
            [61, 62, 64, 66, 68, 69, 71, 73, 74, 76, 78, 80]
        );
        assert_eq!(clamp_low(6, Scale::Minor, 60, 12, true), 61);
        let top = clamp_low(6, Scale::Minor, 127, 12, true);
        assert_eq!(clamp_low(6, Scale::Minor, 126, 12, true), top);
        let top_rows = rows(6, Scale::Minor, top, 12, true);
        assert_eq!(top_rows.len(), 12);
        assert_eq!(top_rows[0], top);
        assert_eq!(top_rows[11], 126);
        assert_eq!(
            rows(0, Scale::Chromatic, 60, 12, true),
            (60..72).collect::<Vec<u8>>()
        );
        assert_eq!(clamp_low(0, Scale::Chromatic, 127, 12, true), 116);
        assert_eq!(scroll_low(6, Scale::Minor, 61, 12, true, 12), 73);
        assert_eq!(scroll_low(6, Scale::Minor, 61, 12, true, -12), 49);
        assert_eq!(shift_rows_low(6, Scale::Minor, 61, 12, true, 1), 62);
        assert_eq!(shift_rows_low(6, Scale::Minor, 61, 12, true, -1), 59);
        assert_eq!(shift_rows_low(6, Scale::Minor, 61, 12, false, 1), 62);
    }

    #[test]
    fn reveal_and_pitch_zoom_keep_folded_anchor_rows() {
        assert_eq!(reveal_low(6, Scale::Minor, 6, 12, 14, true), 6);
        assert_eq!(reveal_low(6, Scale::Minor, 6, 12, 8, true), 6);
        let revealed = reveal_low(6, Scale::Minor, 6, 12, 30, true);
        assert_eq!(revealed, 11);
        assert_eq!(rows(6, Scale::Minor, revealed, 12, true).last(), Some(&30));
        let zoomed = zoom_low(6, Scale::Minor, 61, 12, 24, 0.5, true);
        let next = rows(6, Scale::Minor, zoomed, 24, true);
        assert_eq!(next.len(), 24);
        assert_eq!(next[12], 71);
        // Unfolded zoom keeps the previous arithmetic.
        assert_eq!(zoom_low(0, Scale::Chromatic, 60, 36, 24, 0.125, false), 61);
    }

    #[test]
    fn folded_drag_and_marquee_use_the_same_row_map() {
        let map = Map::new(6, Scale::Minor, 61, 12, true);
        let pitches = map.pitches();
        assert_eq!(map.drag_key(false, 64, 1), Some(66));
        assert_eq!(map.drag_key(true, 64, 2), Some(68));
        assert_eq!(map.drag_key(false, 64, -2), Some(61));
        assert_eq!(map.step_key(64, 1), 66);
        assert_eq!(map.step_key(64, -2), 61);
        assert_eq!(map.step_key(pitches[0], -1), pitches[0]);
        assert_eq!(map.step_key(pitches[11], 1), pitches[11]);

        let unfolded = Map::new(6, Scale::Minor, 60, 36, false);
        assert_eq!(unfolded.drag_key(false, 65, 0), Some(65));
        assert_eq!(unfolded.drag_key(true, 65, 0), Some(65));
        assert_eq!(unfolded.drag_key(true, 65, 1), Some(66));
        assert_eq!(unfolded.drag_key(true, 64, 1), Some(64));
        assert_eq!(unfolded.drag_key(false, 127, 1), Some(127));
        assert_eq!(unfolded.step_key(60, 1), 61);
        assert_eq!(unfolded.step_key(60, -1), 60);
    }
}
