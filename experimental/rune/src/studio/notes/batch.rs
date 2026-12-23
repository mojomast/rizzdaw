//! Pattern-local selection and clipboard. Only copied note values cross clips;
//! every index and insertion point belongs to an exact immutable snapshot.
use super::{
    Arc, Clip, Controller, State, Studio, Tx, Weak, current, group_visible, reveal_group,
    reveal_note, roll_scale, select, selected_note_index, viewport, visible_group,
};
use rizzdaw_rune::controller::{MidiNote, MidiTransform};
use rune::{Key, KeyEvent};
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct Batch {
    others: BTreeSet<usize>,
    at: Option<(Weak<Clip>, i64, u64)>,
    clipboard: Vec<MidiNote>,
    preview: Option<Preview>,
}

struct Preview {
    path: Result<Vec<(i64, usize)>, String>,
    page: usize,
}

impl Batch {
    pub(super) fn clear(&mut self) {
        self.others.clear();
        self.at = None;
        self.preview = None;
    }

    pub(super) fn multiple(&self) -> bool {
        !self.others.is_empty()
    }

    pub(super) fn count(&self) -> usize {
        1 + self.others.len()
    }

    pub(super) fn contains(&self, primary: Option<usize>, index: usize) -> bool {
        primary.is_some_and(|i| i == index || self.others.contains(&index))
    }

    pub(super) fn insertion(&self, clip: &Arc<Clip>, revision: u64) -> Option<i64> {
        let (weak, at, saved) = self.at.as_ref()?;
        (*saved == revision && Arc::ptr_eq(&weak.upgrade()?, clip)).then_some(*at)
    }
}

pub(super) fn reset_clip(s: &mut Studio) {
    let clipboard = std::mem::take(&mut s.notes.batch.clipboard);
    s.notes = State::default();
    s.notes.batch.clipboard = clipboard;
}

pub(super) fn indices(s: &Studio, source: &Arc<Clip>) -> Vec<usize> {
    let Some(primary) = selected_note_index(s, source) else {
        return vec![];
    };
    let mut all = s.notes.batch.others.clone();
    all.insert(primary);
    all.into_iter().collect()
}

// Group moves preserve intervals: never clamp one attack to fit an edge.
// The controller also checks stationary collisions and document permissions.
pub(super) fn enabled(
    notes: &[MidiNote],
    group: &[usize],
    window: &std::ops::Range<i64>,
    delta: MidiTransform,
) -> bool {
    if delta.velocity != 0 {
        return group.iter().any(|&i| {
            let v = i16::from(notes[i].velocity);
            (v + delta.velocity).clamp(1, 127) != v
        });
    }
    group.iter().all(|&i| {
        let n = notes[i];
        let start = n.start + delta.ticks;
        let length = n.duration + delta.length;
        n.permits_timing(window, start, length)
            && (0..=127).contains(&(i16::from(n.key) + delta.semitones))
    })
}

pub(super) fn transform(
    s: &mut Studio,
    source: &Arc<Clip>,
    group: &[usize],
    focus: usize,
    delta: MidiTransform,
) {
    if group.len() < 2 || indices(s, source) != group || group.binary_search(&focus).is_err() {
        return;
    }
    // Follow the attack under the pointer, even if the previous primary is
    // several screens away. A rejected drag leaves focus and selection intact.
    super::edit(s, source, Some(focus), |ctl| {
        ctl.transform_notes(source, group, delta)
    });
    if s.notice.is_empty()
        && current(s)
            .is_some_and(|c| c.id() == source.id() && selected_note_index(s, c) == Some(focus))
    {
        s.notes
            .batch
            .others
            .extend(group.iter().copied().filter(|&i| i != focus));
    }
}

// Grid changes and timing edits publish a fresh clip without reordering notes.
// Keep the whole selection, so changing resolution never narrows the next edit.
pub(super) fn edit_selection(
    s: &mut Studio,
    source: &Arc<Clip>,
    command: impl FnOnce(&mut Controller, &[usize]) -> anyhow::Result<()>,
) {
    if current(s).is_none_or(|c| !Arc::ptr_eq(c, source)) {
        return;
    }
    let group = indices(s, source);
    let primary = selected_note_index(s, source);
    let preserve = Controller::midi_grid(source).ok().and_then(|grid| {
        let vp = viewport(s, source, &grid);
        visible_group(s, source, &grid, vp)
    });
    s.run(|ctl| command(ctl, &group));
    // Rebind without scrolling back to an offscreen primary. A group that was
    // visible before the edit is the exception: resolution alignment or a
    // transform must not push it out of the roll.
    if s.notice.is_empty()
        && let Some(primary) = primary
    {
        let clip = current(s).filter(|c| c.id() == source.id()).cloned();
        if let Some(clip) = clip {
            s.notes.selected = Some((Arc::downgrade(&clip), primary));
            if let Some(group) = preserve
                && let Ok(grid) = Controller::midi_grid(&clip)
            {
                let rows = super::visible_rows(s);
                let vp = viewport(s, &clip, &grid);
                if !group_visible(&grid, &group, vp, rows, s.notes.fold) {
                    reveal_group(s, &clip, &grid, &group);
                }
            }
        }
    }
}

// WI-UNISON-90. Unlike a range search this must keep the player's exact
// anchor, even if another voice is lower or an earlier duplicate exists.
pub(super) fn gather(s: &mut Studio) {
    if s.notes.drag.is_some() || s.notes.create.is_some() || s.notes.stroke.is_some() {
        s.notice = "Finish the note gesture first".into();
        return;
    }
    let Some(source) = current(s) else { return };
    let Some(primary) = selected_note_index(s, source) else {
        s.notice = "Select a note to gather its chord".into();
        return;
    };
    let Ok(grid) = Controller::midi_grid(source) else {
        return;
    };
    let Some(anchor) = grid.notes.get(primary) else {
        return;
    };
    let tick = anchor.start;
    let others = grid
        .notes
        .iter()
        .enumerate()
        .filter_map(|(i, n)| (i != primary && n.start == tick).then_some(i));
    replace(s, std::iter::once(primary).chain(others));
    let count = s.notes.batch.count();
    s.notice = if count == 1 {
        format!("Single attack at source tick {tick}")
    } else {
        format!("{count} simultaneous attacks selected · source tick {tick}")
    };
}

/// Both sets include shortened sustains: they play, but also touch a trim.
/// Indices always refer to the full archived pattern, including after a slip.
pub(super) fn select_placement(s: &mut Studio, trimmed: bool) {
    if s.notes.drag.is_some() || s.notes.create.is_some() || s.notes.stroke.is_some() {
        s.notice = "Finish the note gesture first".into();
        return;
    }
    let Some(source) = current(s).cloned() else {
        return;
    };
    let Ok(grid) = Controller::midi_grid(&source) else {
        return;
    };
    let Some(placement) = s.song.ctl.midi_placement(&source) else {
        s.notice = "Cannot determine the played interval for this clip".into();
        return;
    };
    let mut group = Vec::new();
    let mut short = 0;
    let mut hidden = 0;
    for (i, note) in grid.notes.iter().enumerate() {
        let heard = placement.played(note.start, note.duration);
        let shortened = matches!(heard, Some((_, true)));
        if shortened || heard.is_none() == trimmed {
            group.push(i);
            short += usize::from(shortened);
            hidden += usize::from(heard.is_none());
        }
    }
    let scope = if trimmed { "trimmed" } else { "played" };
    let count = group.len();
    select_matches(s, &source, &grid.notes, group);
    s.notice = format!("{count} {scope} selected · {short} shortened · {hidden} hidden");
}

// A disabled rehearsal is still a useful selection ruler. Missing bounds
// leave the previous selection intact; a valid empty search disarms it.
pub(super) fn select_loop(s: &mut Studio, attacks: bool) -> anyhow::Result<String> {
    use anyhow::Context;
    use rizz_core::{ConstantTempoMap, TimeMap};
    anyhow::ensure!(
        s.notes.drag.is_none() && s.notes.create.is_none() && s.notes.stroke.is_none(),
        "Finish the note gesture first"
    );
    let source = current(s).context("Select a MIDI clip first")?.clone();
    let doc = s.song.doc();
    let (a, b) = doc.loop_range().context("Set a rehearsal loop first")?;
    let map = ConstantTempoMap::new(doc.tempo(), s.song.ctl.render_rate())?;
    let window = map.ticks_to_samples(a).get()..map.ticks_to_samples(b).get();
    let placement = s
        .song
        .ctl
        .midi_placement(&source)
        .context("Missing playback clock")?;
    let grid = Controller::midi_grid(&source)?;
    let primary = selected_note_index(s, &source);
    let mut group = Vec::new();
    let mut preferred = None;
    for (i, n) in grid.notes.iter().enumerate() {
        let Some(frames) = placement.scheduled_frames(n.start, n.duration) else {
            continue;
        };
        if frames.end <= window.start || frames.start >= window.end {
            continue;
        }
        if attacks
            && !placement
                .scheduled_attack(n.start, n.duration)
                .is_some_and(|at| window.contains(&at.get()))
        {
            continue;
        }
        let order = (Some(i) != primary, frames.start, n.key, i, group.len());
        if preferred.is_none_or(|old| order < old) {
            preferred = Some(order);
        }
        group.push(i);
    }
    if let Some((_, _, key, i, pos)) = preferred {
        group.swap(0, pos);
        let n = grid.notes[i];
        let visible = placement
            .visible_source_ticks(n.start..n.start + n.duration)
            .context("Missing played source edge")?;
        reveal_note(s, &source, visible.start.floor() as i64, key);
    }
    let count = group.len();
    replace(s, group.into_iter());
    let scope = if attacks { "attacks" } else { "sounding notes" };
    Ok(format!(
        "{count} {scope} selected · loop ticks {}–{}",
        a.get(),
        b.get()
    ))
}

// Select from archived source ticks. A note held across the lower bound
// is not a new attack. Same-key doubles keep their separate recipe indices.
pub(super) fn select_onsets(
    s: &mut Studio,
    source: &Arc<Clip>,
    notes: &[MidiNote],
    ticks: std::ops::Range<i64>,
) {
    let group: Vec<_> = notes
        .iter()
        .enumerate()
        .filter_map(|(i, note)| ticks.contains(&note.start).then_some(i))
        .collect();
    let count = group.len();
    select_matches(s, source, notes, group);
    s.notice = format!(
        "{count} attacks selected · source ticks {} to {} (end excluded)",
        ticks.start, ticks.end
    );
}

// A valid empty search must not leave an unrelated selection armed.
// Choose the earliest match without seeking or reordering the pattern.
fn select_matches(s: &mut Studio, source: &Arc<Clip>, notes: &[MidiNote], mut group: Vec<usize>) {
    if let Some((pos, _)) = group.iter().enumerate().min_by_key(|&(_, &i)| {
        let n = notes[i];
        (n.start, n.key, i)
    }) {
        group.swap(0, pos);
        let n = notes[group[0]];
        reveal_note(s, source, n.start, n.key);
    }
    replace(s, group.into_iter());
}

pub(super) fn split(s: &mut Studio) {
    if s.notes.drag.is_some() || s.notes.create.is_some() || s.notes.stroke.is_some() {
        s.notice = "Finish the note gesture first".into();
        return;
    }
    let Some(source) = current(s).cloned() else {
        return;
    };
    let tick = super::step_tick(s, &source);
    let mut tails = 0..0;
    edit_selection(s, &source, |ctl, group| {
        tails = ctl.split_notes_at(&source, group, tick)?;
        Ok(())
    });
    if s.notice.is_empty() && !tails.is_empty() {
        s.notice = format!(
            "Split {} at source tick {tick} · both halves selected",
            tails.len()
        );
        s.notes.batch.others.extend(tails);
    }
}

pub(super) fn legato(s: &mut Studio) {
    let Some(source) = current(s).cloned() else {
        return;
    };
    if s.notes.drag.is_some() || s.notes.create.is_some() || s.notes.stroke.is_some() {
        s.notice = "Finish the note gesture first".into();
        return;
    }
    if selected_note_index(s, &source).is_none() {
        s.notice = "Select notes for legato first".into();
        return;
    }
    let mut changed = 0;
    edit_selection(s, &source, |ctl, indices| {
        changed = ctl.legato_notes(&source, indices)?;
        Ok(())
    });
    if s.notice.is_empty() {
        s.notice = if changed == 0 {
            "No release to move · already joined or last of its pitch".into()
        } else {
            format!("Legato · {changed} joined to the next attack of the same pitch")
        };
    }
}

pub(super) fn snap(s: &mut Studio, source: &Arc<Clip>, strength: u8) {
    if selected_note_index(s, source).is_none() {
        return;
    }
    if s.notes.drag.is_some() || s.notes.create.is_some() || s.notes.stroke.is_some() {
        s.notice = "Finish the note gesture first".into();
        return;
    }
    edit_selection(s, source, |ctl, group| {
        ctl.quantize_notes(source, group, strength)
    });
}

fn replace(s: &mut Studio, mut next: impl Iterator<Item = usize>) {
    if let Some(first) = next.next() {
        select(s, first);
        s.notes.batch.others.extend(next);
    } else {
        super::length::cancel(s);
        s.notes.batch.clear();
        s.notes.selected = None;
    }
}

pub(super) fn toggle(s: &mut Studio, source: &Arc<Clip>, index: usize) {
    let mut group = indices(s, source);
    if let Ok(position) = group.binary_search(&index) {
        group.remove(position);
        replace(s, group.into_iter());
    } else {
        replace(s, std::iter::once(index).chain(group));
    }
}

pub(super) fn anchor(s: &mut Studio, source: &Arc<Clip>, tick: i64) {
    s.notes.selected = None;
    s.notes.batch.clear();
    s.notes.batch.at = Some((Arc::downgrade(source), tick, s.song.ctl.document_revision()));
    if s.notes.batch.clipboard.is_empty() {
        s.notice = "Copy notes first · Ctrl+C".into();
        return;
    }
    let ctl = &s.song.ctl;
    let path = ctl
        .preview_notes_across(source, &s.notes.batch.clipboard, tick)
        .map_err(|err| err.to_string());
    s.notes.batch.preview = Some(Preview { path, page: 0 });
    s.notice = "Shift+Left/Right reviews clips · Ctrl+V here · Ctrl+Shift+V across".into();
}

fn preview(s: &Studio) -> Option<&Preview> {
    s.notes
        .batch
        .insertion(current(s)?, s.song.ctl.document_revision())?;
    s.notes.batch.preview.as_ref()
}

pub(super) fn preview_caption(s: &Studio) -> Option<String> {
    let p = preview(s)?;
    Some(match &p.path {
        Err(reason) => format!("Paste blocked · {reason}"),
        Ok(path) => {
            let &(tick, count) = path.get(p.page)?;
            format!(
                "Paste {}/{} · +{count} · clip starts at project tick {tick} · {} total",
                p.page + 1,
                path.len(),
                s.notes.batch.clipboard.len()
            )
        }
    })
}

pub(super) fn review(s: &mut Studio, forward: bool) -> bool {
    let Some(p) = preview(s) else { return false };
    let Ok(path) = &p.path else { return false };
    let page = if forward {
        (p.page + 1).min(path.len().saturating_sub(1))
    } else {
        p.page.saturating_sub(1)
    };
    if let Some(p) = &mut s.notes.batch.preview {
        p.page = page;
    }
    true
}

pub(super) fn marquee(
    s: &mut Studio,
    source: &Arc<Clip>,
    ticks: std::ops::Range<i64>,
    a: u8,
    b: u8,
) {
    let Ok(grid) = Controller::midi_grid(source) else {
        return;
    };
    let keys = a.min(b)..=a.max(b);
    let folded = s.notes.fold;
    replace(
        s,
        grid.notes.iter().enumerate().filter_map(|(i, n)| {
            (ticks.contains(&n.start)
                && keys.contains(&n.key)
                && (!folded || roll_scale::in_scale(grid.root, grid.scale, n.key)))
            .then_some(i)
        }),
    );
}

pub(super) fn remove(s: &mut Studio, source: &Arc<Clip>) {
    let group = indices(s, source);
    if !group.is_empty() {
        s.run(|ctl| ctl.remove_notes(source, &group));
        if s.notice.is_empty() {
            s.notes.selected = None;
            s.notes.batch.clear();
        }
    }
}

// Advance by a whole number of grid steps, preserving the pickup's original
// sub-step timing. Only a deliberate paste anchor snaps the first onset.
fn after(notes: &[MidiNote], step: i64) -> Option<i64> {
    let start = notes.iter().map(|n| n.start).min()?;
    let end = notes.iter().map(|n| n.start + n.duration).max()?;
    Some(start + ((end - start + step - 1) / step) * step)
}

fn paste(s: &mut Studio, source: &Arc<Clip>, notes: &[MidiNote], at: i64) {
    if notes.is_empty() {
        s.notice = "Copy notes first · Ctrl+C".into();
        return;
    }
    if s.notes.lock
        && let Ok(grid) = Controller::midi_grid(source)
        && notes
            .iter()
            .any(|note| !roll_scale::in_scale(grid.root, grid.scale, note.key))
    {
        s.notice = "Scale lock · clipboard contains out-of-key notes".into();
        return;
    }
    let mut inserted = 0..0;
    s.run(|ctl| {
        inserted = ctl.paste_notes(source, notes, at)?;
        Ok(())
    });
    if s.notice.is_empty()
        && let Some(clip) = current(s).filter(|c| c.id() == source.id()).cloned()
    {
        replace(s, inserted);
        if let Some(first) = notes.iter().min_by_key(|n| n.start) {
            reveal_note(s, &clip, at, first.key);
        }
    }
}

pub(super) fn paste_across(s: &mut Studio) {
    if s.notes.drag.is_some() || s.notes.create.is_some() || s.notes.stroke.is_some() {
        s.notice = "Finish the note gesture first".into();
        return;
    }
    let Some(source) = current(s).cloned() else {
        return;
    };
    if s.notes.batch.at.is_none() {
        s.notice = "Shift-click an empty cell to place the phrase first".into();
        return;
    }
    let Some(at) = s
        .notes
        .batch
        .insertion(&source, s.song.ctl.document_revision())
    else {
        s.notice = "Paste preview expired · Shift-click the destination again".into();
        return;
    };
    let copied = s.notes.batch.clipboard.clone();
    let Some(first) = copied.iter().min_by_key(|n| n.start) else {
        s.notice = "Copy notes first · Ctrl+C".into();
        return;
    };
    let mut result = None;
    s.run(|ctl| {
        result = Some(ctl.paste_notes_across(&source, &copied, at)?);
        Ok(())
    });
    if let Some((inserted, count)) = result
        && let Some(clip) = current(s).filter(|c| c.id() == source.id()).cloned()
    {
        let local = inserted.len();
        replace(s, inserted);
        reveal_note(s, &clip, at, first.key);
        s.notice = format!(
            "Pasted {} notes · {count} clips · {local} selected here",
            copied.len()
        );
    }
}

pub(super) fn shortcut(s: &mut Studio, event: &KeyEvent, tx: &mut Tx) -> bool {
    if tx.text_focused() || event.mods.alt || event.mods.shift {
        return false;
    }
    let command = match event.key {
        Key::Command(c @ ('a' | 'c' | 'x' | 'v' | 'd')) => c,
        Key::Delete | Key::Backspace if !event.mods.cmd && !event.mods.ctrl && !event.mods.logo => {
            '\x7f'
        }
        _ => return false,
    };
    let Some(source) = current(s).cloned() else {
        return false;
    };
    let Ok(grid) = Controller::midi_grid(&source) else {
        return false;
    };
    let group = indices(s, &source);
    if group.is_empty() && !matches!(command, 'a' | 'v') {
        // The docked grid shares a window with the arrangement. Never let
        // an empty note selection redirect cut/delete/duplicate to its clip.
        s.notice = "Select notes first".into();
        tx.instant();
        return true;
    }
    tx.instant();
    if s.notes.drag.is_some() || s.notes.create.is_some() || s.notes.stroke.is_some() {
        s.notice = "Finish the note gesture first".into();
        return true;
    }
    let notes: Vec<_> = group.iter().map(|&i| grid.notes[i]).collect();
    match command {
        'a' => replace(s, 0..grid.notes.len()),
        'c' => {
            s.notice = format!(
                "Copied {} notes · Shift-click an empty cell to place",
                notes.len()
            );
            s.notes.batch.clipboard = notes;
            s.notes.batch.preview = None;
        }
        'x' => {
            remove(s, &source);
            if s.notice.is_empty() {
                s.notes.batch.clipboard = notes;
                s.notes.batch.preview = None;
            }
        }
        'd' => {
            if let Some(at) = after(&notes, grid.step) {
                paste(s, &source, &notes, at);
            }
        }
        'v' => {
            let at = match s
                .notes
                .batch
                .insertion(&source, s.song.ctl.document_revision())
            {
                Some(at) => at,
                None if s.notes.batch.at.is_some() => {
                    s.notice = "Paste point expired · Shift-click the destination again".into();
                    return true;
                }
                None => {
                    after(&notes, grid.step).unwrap_or_else(|| viewport(s, &source, &grid).start())
                }
            };
            let copied = s.notes.batch.clipboard.clone();
            paste(s, &source, &copied, at);
        }
        _ => remove(s, &source),
    }
    true
}
