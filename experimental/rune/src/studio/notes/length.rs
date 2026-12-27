//! Tick and repeat entry adapted from WI-LENGTH-58 and WI-REPEAT-60. A draft targets one immutable
//! placement and selection, never whichever note is current on submit.
use super::*;
#[cfg(feature = "workspace-experimental")]
use crate::workspace_ui::transform_preview::{NoteSetFacts, NotesTransformModel, TransformKind};
use rune::{TextEdit, TextStyle};

struct Target {
    clip: Weak<Clip>,
    revision: u64,
    group: Vec<usize>,
    command: Command,
}

#[derive(Clone, Copy)]
enum Command {
    #[cfg(feature = "workspace-experimental")]
    Compare,
    Length(i64),
    Repeat,
    Ratchet,
    Strum,
    Staccato {
        rate: u32,
    },
    Invert,
    Retrograde {
        rate: u32,
    },
    Accent,
    Velocity(expression::Mode),
    Onsets,
    LoopCopy {
        rate: u32,
        primary: usize,
        interval: i64,
    },
    Move(Placement),
}

#[derive(Clone, Copy)]
struct Placement {
    cursor: i64,
    first: i64,
    primary: usize,
}

impl Placement {
    fn caption(self) -> String {
        if self.first == self.cursor {
            format!("Move → {}", self.cursor)
        } else {
            format!("End → {}", self.cursor)
        }
    }
}

fn parse_onsets(text: &str, end: i64) -> Option<std::ops::Range<i64>> {
    if text.len() > 32 {
        return None;
    }
    let mut fields = text.split_whitespace();
    let tick = |s: &str| {
        s.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| s.parse::<i64>().ok())
            .flatten()
    };
    let start = tick(fields.next()?)?;
    let stop = tick(fields.next()?)?;
    (fields.next().is_none() && start < stop && stop <= end).then_some(start..stop)
}

fn parse_ratchet(text: &str) -> Option<(usize, (u32, u32))> {
    if text.len() > 32 {
        return None;
    }
    let number = |token: &str| {
        token
            .bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| token.parse::<u32>().ok())
            .flatten()
    };
    let mut fields = text.split_whitespace();
    let count = fields.next()?;
    if count.len() > 4 {
        return None;
    }
    let gate = match fields.next() {
        None => (1, 1),
        Some("0") => (0, 1),
        Some(value) => {
            let (n, d) = value.split_once('/')?;
            (number(n)?, number(d)?)
        }
    };
    if fields.next().is_some() {
        return None;
    }
    Some((number(count)? as usize, gate))
}

// Interpret decimal beats exactly; pasted text must not overflow or round
// to a different grid location. Bound the input before parsing integers.
fn parse_repeat(text: &str) -> Option<(usize, i64, i16)> {
    if text.len() > 48 {
        return None;
    }
    let mut fields = text.split_whitespace();
    let count = fields.next()?;
    let beats = fields.next()?;
    let increment = match fields.next() {
        Some(token) => token.parse::<i16>().ok()?,
        None => 0,
    };
    let (whole, frac) = beats.split_once('.').unwrap_or((beats, ""));
    if fields.next().is_some()
        || whole.is_empty()
        || frac.len() > 6
        || beats.ends_with('.')
        || !count
            .bytes()
            .chain(whole.bytes())
            .chain(frac.bytes())
            .all(|c| c.is_ascii_digit())
    {
        return None;
    }
    let count = count.parse::<usize>().ok()?;
    let scale = 10i64.pow(frac.len() as u32);
    let fraction = if frac.is_empty() {
        0
    } else {
        frac.parse().ok()?
    };
    let ticks = whole
        .parse::<i64>()
        .ok()?
        .checked_mul(scale)?
        .checked_add(fraction)?
        .checked_mul(BAR / 4)?;
    (count > 0 && ticks > 0 && ticks % scale == 0).then_some((count, ticks / scale, increment))
}

#[test]
fn repeat_notes_requires_exact_whole_tick_intervals() {
    assert_eq!(parse_repeat(" 3  0.03125 "), Some((3, 30, 0)));
    assert_eq!(parse_repeat("2 1.250000 +5"), Some((2, 1200, 5)));
    assert_eq!(parse_repeat("3 0.5 -5"), Some((3, 480, -5)));
    for bad in [
        "2 0.001",
        "3 1.000001",
        "2 1.",
        "-3 2",
        "3 2 1 2",
        "3 2 1.5",
        "3 2 --2",
        "3 2 65536",
        "1 9223372036854775807.1",
    ] {
        assert_eq!(parse_repeat(bad), None, "{bad}");
    }
}

impl Target {
    fn resolve(&self, s: &Studio) -> Option<Arc<Clip>> {
        let clip = current(s)?;
        if let Command::Staccato { rate } | Command::Retrograde { rate } = self.command
            && rate != s.song.ctl.render_rate()
        {
            return None;
        }
        if let Command::LoopCopy { rate, primary, .. } = self.command
            && (rate != s.song.ctl.render_rate() || selected_note_index(s, clip) != Some(primary))
        {
            return None;
        }
        if let Command::Move(place) = self.command
            && (s.notes.step_cursor != Some((clip.id(), place.cursor))
                || step_tick(s, clip) != place.cursor
                || selected_note_index(s, clip) != Some(place.primary))
        {
            return None;
        }
        (s.song.ctl.document_revision() == self.revision
            && Arc::ptr_eq(clip, &self.clip.upgrade()?)
            && batch::indices(s, clip) == self.group)
            .then(|| clip.clone())
    }
}

#[derive(Default)]
pub(super) struct Entry {
    edit: TextEdit,
    target: Option<Target>,
    moved: Vec<MidiNote>,
    error: bool,
    message: String,
}

#[cfg(feature = "workspace-experimental")]
pub(super) fn active(s: &Studio) -> bool {
    s.notes.length.target.is_some()
}

pub(super) fn cancel(s: &mut Studio) {
    let entry = &mut s.notes.length;
    entry.moved.clear();
    if entry.target.take().is_some() && s.notice == entry.message {
        s.notice.clear();
    }
}

#[cfg(feature = "workspace-experimental")]
pub(super) fn interrupt_workspace(s: &mut Studio) {
    // A typed draft is pinned to its exact revision, source and selection.
    // Retire stale drafts and pointer-activatable placement confirmations:
    // the latter could otherwise accept a queued click after remount.
    if s.notes.length.target.as_ref().is_some_and(|target| {
        matches!(target.command, Command::Move(_) | Command::LoopCopy { .. })
            || target.resolve(s).is_none()
    }) {
        cancel(s);
    }
}

// The application previews Escape before the focused descendant. Require
// that the draft owns focus so an unmounted editor cannot intercept it.
pub(super) fn dismiss(s: &mut Studio, tx: &mut Tx) -> bool {
    let Some(target) = &s.notes.length.target else {
        return false;
    };
    let (field, back) = match target.command {
        #[cfg(feature = "workspace-experimental")]
        Command::Compare => ("notes-ghost-entry", "notes-grid"),
        Command::Length(_) => ("notes-length-entry", "notes-toolbar"),
        Command::Repeat => ("notes-repeat-entry", "notes-grid"),
        Command::Ratchet => ("notes-ratchet-entry", "notes-grid"),
        Command::Strum => ("notes-strum-entry", "notes-grid"),
        Command::Staccato { .. } => ("notes-staccato-entry", "notes-grid"),
        Command::Invert => ("notes-invert-entry", "notes-grid"),
        Command::Retrograde { .. } => ("notes-retrograde-entry", "notes-grid"),
        Command::Accent => ("notes-accent-entry", "notes-grid"),
        Command::Velocity(mode) => (mode.field(), "notes-grid"),
        Command::Onsets => ("notes-onsets-entry", "notes-grid"),
        Command::LoopCopy { .. } => ("notes-apply-loop-copy", "notes-grid"),
        Command::Move(_) => ("notes-apply-move", "notes-grid"),
    };
    if !tx.focus_within(field) {
        return false;
    }
    cancel(s);
    tx.focus(back, true);
    tx.instant();
    true
}

pub(super) fn open(s: &mut Studio, tx: &mut Tx) {
    if s.notes.drag.is_some() || s.notes.create.is_some() || s.notes.stroke.is_some() {
        s.notice = "Finish the note gesture first".into();
        return;
    }
    let Some(clip) = current(s) else { return };
    let Ok(grid) = Controller::midi_grid(clip) else {
        return;
    };
    let group = batch::indices(s, clip);
    let Ok(max) = grid.length_limit(&group, s.song.ctl.midi_window(clip)) else {
        return;
    };
    let duration = grid.notes[group[0]].duration;
    let same = group.iter().all(|&i| grid.notes[i].duration == duration);
    let mut edit = TextEdit::new(if same {
        duration.to_string()
    } else {
        String::new()
    });
    edit.anchor = 0;
    edit.focus = edit.text.len();
    let target = Target {
        clip: Arc::downgrade(clip),
        revision: s.song.ctl.document_revision(),
        group,
        command: Command::Length(max),
    };
    s.notice = format!(
        "Set {} selected to 1–{max} ticks · Enter to apply",
        target.group.len()
    );
    s.notes.length = Entry {
        edit,
        target: Some(target),
        moved: Vec::new(),
        error: false,
        message: s.notice.clone(),
    };
    tx.focus("notes-length-entry", false);
    tx.select_all_text("notes-length-entry");
}

pub(super) fn loop_copy_entry(s: &mut Studio, tx: &mut Tx, earlier: bool) -> anyhow::Result<()> {
    use anyhow::{Context, ensure};
    ensure!(
        s.notes.drag.is_none() && s.notes.create.is_none() && s.notes.stroke.is_none(),
        "Finish the note gesture first"
    );
    let clip = current(s).context("Select a MIDI clip first")?;
    let primary = selected_note_index(s, clip).context("Select notes first")?;
    let group = batch::indices(s, clip);
    let (a, b) = s
        .song
        .doc()
        .loop_range()
        .context("Set a rehearsal loop first")?;
    let interval = if earlier {
        a.get() - b.get()
    } else {
        b.get() - a.get()
    };
    let moved = s.song.ctl.loop_copy_plan(clip, &group, interval)?;
    let target = Target {
        clip: Arc::downgrade(clip),
        revision: s.song.ctl.document_revision(),
        group,
        command: Command::LoopCopy {
            rate: s.song.ctl.render_rate(),
            primary,
            interval,
        },
    };
    let first = moved
        .iter()
        .map(|n| n.start)
        .min()
        .context("Select notes first")?;
    let last = moved
        .iter()
        .map(|n| n.start + n.duration)
        .max()
        .context("Select notes first")?;
    s.notice = format!(
        "Copy {} notes {interval:+} ticks · source {first}–{last} · Enter applies · Escape cancels",
        moved.len()
    );
    s.notes.length = Entry {
        target: Some(target),
        moved,
        message: s.notice.clone(),
        ..Default::default()
    };
    tx.focus("notes-apply-loop-copy", true);
    Ok(())
}

pub(super) fn move_entry(s: &mut Studio, tx: &mut Tx, align_end: bool) {
    if s.notes.drag.is_some() || s.notes.create.is_some() || s.notes.stroke.is_some() {
        s.notice = "Finish the note gesture first".into();
        return;
    }
    let Some(source) = current(s).cloned() else {
        return;
    };
    let Some((_, at)) = s.notes.step_cursor.filter(|&(id, _)| id == source.id()) else {
        s.notice = "Position the step cursor first · O picks up an onset".into();
        return;
    };
    let group = batch::indices(s, &source);
    let plan = || -> anyhow::Result<_> {
        s.song.ctl.ensure_midi_batch_ready()?;
        let grid = Controller::editable_midi_grid(&s.song.doc().tracks()[s.track], &source)?;
        let window = s.song.ctl.midi_window(&source);
        let (first, moved) = if align_end {
            grid.phrase_end_plan(&group, window, at)?
        } else {
            (at, grid.phrase_move_plan(&group, window, at)?)
        };
        let primary =
            selected_note_index(s, &source).ok_or_else(|| anyhow::anyhow!("Select notes first"))?;
        let shift = moved[0].start - grid.notes[group[0]].start;
        Ok((
            moved,
            shift,
            Placement {
                cursor: at,
                first,
                primary,
            },
        ))
    };
    let (moved, shift, place) = match plan() {
        Ok(value) => value,
        Err(e) => {
            s.notice = e.to_string();
            return;
        }
    };
    let target = Target {
        clip: Arc::downgrade(&source),
        revision: s.song.ctl.document_revision(),
        group,
        command: Command::Move(place),
    };
    let edge = if align_end {
        "last release"
    } else {
        "first attack"
    };
    s.notice = format!(
        "Move {} notes {shift:+} ticks · {edge} {at} · Enter applies · Escape cancels",
        moved.len()
    );
    s.notes.length = Entry {
        target: Some(target),
        moved,
        message: s.notice.clone(),
        ..Default::default()
    };
    tx.focus("notes-apply-move", true);
}

pub(super) fn onset_entry(s: &mut Studio, tx: &mut Tx) {
    if s.notes.drag.is_some() || s.notes.create.is_some() || s.notes.stroke.is_some() {
        s.notice = "Finish the note gesture first".into();
        return;
    }
    let Some(clip) = current(s) else { return };
    let Ok(grid) = Controller::midi_grid(clip) else {
        return;
    };
    let target = Target {
        clip: Arc::downgrade(clip),
        revision: s.song.ctl.document_revision(),
        group: batch::indices(s, clip),
        command: Command::Onsets,
    };
    let end = grid.bars * BAR;
    s.notice =
        format!("Select attacks · source ticks 0 to {end} · end excluded · includes trimmed notes");
    s.notes.length = Entry {
        target: Some(target),
        edit: TextEdit::new(format!("0 {end}")),
        message: s.notice.clone(),
        ..Default::default()
    };
    tx.focus("notes-onsets-entry", false);
    tx.select_all_text("notes-onsets-entry");
}

#[cfg(feature = "workspace-experimental")]
pub(super) fn comparison_entry(s: &mut Studio, tx: &mut Tx) {
    if s.notes.drag.is_some() || s.notes.create.is_some() || s.notes.stroke.is_some() {
        s.notice = "Finish the note gesture first".into();
        return;
    }
    let Some(clip) = current(s) else { return };
    let target = Target {
        clip: Arc::downgrade(clip),
        revision: s.song.ctl.document_revision(),
        group: batch::indices(s, clip),
        command: Command::Compare,
    };
    s.notice = format!(
        "Ghost MIDI · enter track 1–{} or 0 for off · Enter confirms · Esc cancels",
        s.song.doc().tracks().len()
    );
    s.notes.length = Entry {
        target: Some(target),
        message: s.notice.clone(),
        ..Default::default()
    };
    tx.focus("notes-ghost-entry", false);
    tx.instant();
}

pub(super) fn pattern_entry(s: &mut Studio, tx: &mut Tx, ratchet: bool) {
    open_pattern(
        s,
        tx,
        if ratchet {
            Command::Ratchet
        } else {
            Command::Repeat
        },
    );
}

pub(super) fn strum_entry(s: &mut Studio, tx: &mut Tx) {
    open_pattern(s, tx, Command::Strum);
}

pub(super) fn staccato_entry(s: &mut Studio, tx: &mut Tx) {
    let rate = s.song.ctl.render_rate();
    open_pattern(s, tx, Command::Staccato { rate });
}

pub(super) fn invert_entry(s: &mut Studio, tx: &mut Tx) {
    open_pattern(s, tx, Command::Invert);
}

fn parse_pivot(text: &str) -> Option<u8> {
    let text = text.trim();
    if text.is_empty() || text.len() > 16 {
        return None;
    }
    if text.bytes().all(|b| b.is_ascii_digit()) {
        return text.parse::<u8>().ok().filter(|&k| k <= 127);
    }
    let mut bytes = text.bytes();
    let base: i32 = match bytes.next()?.to_ascii_uppercase() {
        b'C' => 0,
        b'D' => 2,
        b'E' => 4,
        b'F' => 5,
        b'G' => 7,
        b'A' => 9,
        b'B' => 11,
        _ => return None,
    };
    let rest = &text[1..];
    let (accidental, octave_str) = if let Some(tail) = rest.strip_prefix('#') {
        (1, tail)
    } else if let Some(tail) = rest.strip_prefix('b') {
        (-1, tail)
    } else {
        (0, rest)
    };
    let digits = octave_str.strip_prefix('-').unwrap_or(octave_str);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let octave = octave_str.parse::<i32>().ok()?;
    let midi = (octave.checked_add(1)?.checked_mul(12)?)
        .checked_add(base)?
        .checked_add(accidental)?;
    (0..=127).contains(&midi).then_some(midi as u8)
}

#[test]
fn parse_pivot_accepts_midi_numbers_and_pitch_names() {
    assert_eq!(parse_pivot("0"), Some(0));
    assert_eq!(parse_pivot(" 60 "), Some(60));
    assert_eq!(parse_pivot("127"), Some(127));
    assert_eq!(parse_pivot("C4"), Some(60));
    assert_eq!(parse_pivot("c#4"), Some(61));
    assert_eq!(parse_pivot("Db4"), Some(61));
    assert_eq!(parse_pivot("C-1"), Some(0));
    assert_eq!(parse_pivot("G9"), Some(127));
    assert_eq!(parse_pivot("Bb3"), Some(58));
    for bad in ["", "128", "-1", "G#9", "C-2", "H4", "C4 60", "C+4", "60.0"] {
        assert_eq!(parse_pivot(bad), None, "{bad}");
    }
}

pub(super) fn retrograde_entry(s: &mut Studio, tx: &mut Tx) {
    let rate = s.song.ctl.render_rate();
    open_pattern(s, tx, Command::Retrograde { rate });
}

fn gate_percent(text: &str) -> Option<u8> {
    let text = text.trim();
    let digits = text.strip_suffix('%').unwrap_or(text);
    digits.parse().ok().filter(|n| (1..=99).contains(n))
}

pub(super) fn accent_entry(s: &mut Studio, tx: &mut Tx) {
    open_pattern(s, tx, Command::Accent);
}

pub(super) fn velocity_entry(s: &mut Studio, tx: &mut Tx, mode: expression::Mode) {
    open_pattern(s, tx, Command::Velocity(mode));
}

fn parse_accent(text: &str) -> Option<(usize, i16)> {
    if text.len() > 32 {
        return None;
    }
    let mut fields = text.split_whitespace();
    let every = fields.next()?.parse().ok()?;
    let delta = fields.next()?.parse().ok()?;
    (fields.next().is_none() && every > 0 && delta != 0).then_some((every, delta))
}

fn parse_strum(text: &str) -> Option<i64> {
    let interval = text.trim().parse::<i64>().ok()?;
    (interval != 0).then_some(interval)
}

fn invert_notice(count: usize, pivot: Option<u8>) -> String {
    match pivot {
        Some(pivot) => format!(
            "Invert {count} notes · pivot {} ({pivot}) · enter MIDI 0–127 or pitch (e.g. C4) · Enter applies · Esc cancels",
            pitch(pivot)
        ),
        None => format!(
            "Invert {count} notes · enter MIDI 0–127 or pitch (e.g. C4) · Enter applies · Esc cancels"
        ),
    }
}

fn open_pattern(s: &mut Studio, tx: &mut Tx, command: Command) {
    if s.notes.drag.is_some() || s.notes.create.is_some() || s.notes.stroke.is_some() {
        s.notice = "Finish the note gesture first".into();
        return;
    }
    let Some(clip) = current(s) else { return };
    let group = batch::indices(s, clip);
    if matches!(command, Command::Strum) && group.len() < 2 {
        s.notice = "Gather a chord first · Ctrl+Shift+U".into();
        return;
    }
    if matches!(command, Command::Accent) && group.len() < 2 {
        s.notice = "Select multiple notes to accent".into();
        return;
    }
    if matches!(command, Command::Ratchet) && group.len() != 1 {
        s.notice = "Select one note to subdivide".into();
        return;
    }
    if group.is_empty() {
        s.notice = if matches!(command, Command::Staccato { .. }) {
            "Select notes for staccato first"
        } else if matches!(command, Command::Invert) {
            "Select notes to invert first"
        } else if matches!(command, Command::Retrograde { .. }) {
            "Select notes to retrograde"
        } else if matches!(command, Command::Velocity(_)) {
            "Select notes to shape velocity"
        } else {
            "Select notes to repeat"
        }
        .into();
        return;
    }
    // A locked or linked recipe may still be inspected, but must never
    // advertise editable ghosts. The revision guard covers later changes.
    if let Err(err) = s.song.ctl.ensure_midi_batch_ready() {
        s.notice = err.to_string();
        return;
    }
    let grid = match Controller::editable_midi_grid(&s.song.doc().tracks()[s.track], clip) {
        Ok(grid) => grid,
        Err(err) => {
            s.notice = err.to_string();
            return;
        }
    };
    if group.iter().any(|&i| i >= grid.notes.len()) {
        s.notice = "Selection changed · select notes again".into();
        return;
    }
    if matches!(command, Command::Staccato { .. })
        && let Err(err) = grid.length_limit(&group, s.song.ctl.midi_window(clip))
    {
        s.notice = err.to_string();
        return;
    }
    if matches!(command, Command::Velocity(expression::Mode::Ramp))
        && group
            .iter()
            .all(|&i| grid.notes[i].start == grid.notes[group[0]].start)
    {
        s.notice = "Ramp needs two different attack times".into();
        return;
    }
    if matches!(command, Command::Strum)
        && group
            .iter()
            .any(|&i| grid.notes[i].start != grid.notes[group[0]].start)
    {
        s.notice = "Select simultaneous attacks · Ctrl+Shift+U".into();
        return;
    }
    let pivot = selected_note_index(s, clip)
        .filter(|&i| i < grid.notes.len())
        .map_or_else(|| grid.notes[group[0]].key, |i| grid.notes[i].key);
    let prefill_bounds = matches!(command, Command::Retrograde { .. }).then(|| {
        let first = group
            .iter()
            .map(|&i| grid.notes[i].start)
            .min()
            .unwrap_or(0);
        let last = group
            .iter()
            .map(|&i| grid.notes[i].start + grid.notes[i].duration)
            .max()
            .unwrap_or(grid.bars * BAR);
        (first, last)
    });
    let prefill = match command {
        Command::Velocity(expression::Mode::Set) => expression::uniform(&grid.notes, &group),
        Command::Staccato { .. } => Some(50),
        _ => None,
    };
    let target = Target {
        clip: Arc::downgrade(clip),
        revision: s.song.ctl.document_revision(),
        group,
        command,
    };
    let (field, message) = match command {
        Command::Staccato { .. } => (
            "notes-staccato-entry",
            format!("Staccato · {} notes · keep 1–99% of each playable length · Enter applies · Esc cancels", target.group.len()),
        ),
        Command::Invert => (
            "notes-invert-entry",
            invert_notice(target.group.len(), Some(pivot)),
        ),
        Command::Retrograde { .. } => {
            let (first, last) = prefill_bounds.unwrap_or((0, grid.bars * BAR));
            (
                "notes-retrograde-entry",
                format!(
                    "Retrograde · {} notes · half-open clip source ticks [{first}, {last}) · Enter applies · Esc cancels",
                    target.group.len()
                ),
            )
        }
        Command::Velocity(mode) => (mode.field(), format!("{} · Enter applies · Esc cancels", mode.hint())),
        Command::Accent => ("notes-accent-entry", "Accent every nth attack · e.g. 2 +10 · chords count once · includes selected trimmed notes".into()),
        Command::Strum => (
            "notes-strum-entry",
            format!(
                "Strum {} voices · signed ticks, e.g. +30 or -15 · releases stay fixed",
                target.group.len()
            ),
        ),
        Command::Ratchet => (
            "notes-ratchet-entry",
            "Ratchet · count and optional gate, e.g. 3 1/2 · Enter applies".into(),
        ),
        Command::Repeat => (
            "notes-repeat-entry",
            format!(
                "Repeat {} notes · count, beats, optional velocity change · e.g. 3 0.5 -5 · Enter applies",
                target.group.len()
            ),
        ),
        _ => return,
    };
    s.notice = message;
    s.notes.length = Entry {
        target: Some(target),
        message: s.notice.clone(),
        ..Default::default()
    };
    tx.focus(field, false);
    if let Some(value) = prefill {
        let mut edit = TextEdit::new(value.to_string());
        edit.anchor = 0;
        edit.focus = edit.text.len();
        s.notes.length.edit = edit;
        tx.select_all_text(field);
    } else if let Some((first, last)) = prefill_bounds
        && first >= 0
        && first < last
        && last <= grid.bars * BAR
    {
        let mut edit = TextEdit::new(format!("{first} {last}"));
        edit.anchor = 0;
        edit.focus = edit.text.len();
        s.notes.length.edit = edit;
        tx.select_all_text(field);
    } else if matches!(command, Command::Invert) {
        s.notes.length.edit = TextEdit::new(pivot.to_string());
        tx.select_all_text(field);
    }
}

fn levels(notes: &[MidiNote]) -> Option<String> {
    let mut values = notes.iter().map(|n| n.velocity);
    let start = values.next()?;
    let (lo, hi) = values.fold((start, start), |(lo, hi), v| (lo.min(v), hi.max(v)));
    Some(if lo == hi {
        lo.to_string()
    } else {
        format!("{lo}–{hi}")
    })
}

/// Indexed by original note identity. Keep the drag/step-entry data intact:
/// only the painted velocity stems, readout and cell colour use the draft.
pub(super) fn velocity_preview(s: &Studio, notes: &[MidiNote]) -> Option<Vec<u8>> {
    let entry = &s.notes.length;
    let target = entry.target.as_ref()?;
    let Command::Velocity(mode) = target.command else {
        return None;
    };
    target.resolve(s)?;
    s.song.ctl.ensure_midi_batch_ready().ok()?;
    let changes = mode.plan(notes, &target.group, &entry.edit.text).ok()?;
    let mut values: Vec<_> = notes.iter().map(|n| n.velocity).collect();
    for (index, velocity) in changes {
        values[index] = velocity;
    }
    Some(values)
}

/// Project just the pinned selection, including offscreen voices, from the
/// exact levels already drawn by the piano roll. Scaling velocity cannot
/// move attacks, change releases or introduce collisions.
#[cfg(feature = "workspace-experimental")]
pub(super) fn scale_preview(
    s: &Studio,
    notes: &[MidiNote],
    levels: &[u8],
) -> Option<NotesTransformModel> {
    let entry = &s.notes.length;
    let target = entry.target.as_ref()?;
    let Command::Velocity(expression::Mode::Scale) = target.command else {
        return None;
    };
    target.resolve(s)?;
    let percent = expression::scale_percent(&entry.edit.text)?;
    let count = target.group.len();
    let first = notes.get(*target.group.first()?)?;
    let (mut low, mut high) = (first.key, first.key);
    let (mut start, mut end) = (first.start, first.start + first.duration);
    let (mut before, mut after) = (0u64, 0u64);
    for &i in &target.group {
        let note = notes.get(i)?;
        low = low.min(note.key);
        high = high.max(note.key);
        start = start.min(note.start);
        end = end.max(note.start + note.duration);
        before += u64::from(note.velocity);
        after += u64::from(*levels.get(i)?);
    }
    let facts = |sum: u64| NoteSetFacts {
        count,
        lowest: pitch(low),
        highest: pitch(high),
        duration_beats: (end - start) as f64 / rizz_core::PPQ as f64,
        mean_velocity: Some(sum as f32 / count as f32),
    };
    Some(NotesTransformModel {
        key: "notes-scale-velocity".into(),
        label: "Scale velocity".into(),
        kind: TransformKind::VelocityScale { percent },
        original: facts(before),
        result: facts(after),
        collisions: 0,
        collision_ticks: Vec::new(),
        // Use the pinned text field's Enter / Escape transaction exclusively.
        enabled: false,
        revision: target.revision,
    })
}

// Notes has one line alongside the live editor, not the shared panel's
// multi-row layout. Keep the full comparison on the focused field too.
#[cfg(feature = "workspace-experimental")]
pub(super) fn scale_caption(model: &NotesTransformModel) -> Option<(String, String)> {
    let TransformKind::VelocityScale { percent } = &model.kind else {
        return None;
    };
    let original = &model.original;
    let result = &model.result;
    let from = original.mean_velocity?;
    let to = result.mean_velocity?;
    Some((
        format!("Avg {from:.1} → {to:.1}"),
        format!(
            "{} {percent}% · {} selected · mean velocity {from:.1} → {to:.1} · {}–{} · written span {:.3} beats unchanged · Enter applies, Escape cancels",
            model.label, original.count, original.lowest, original.highest, original.duration_beats
        ),
    ))
}

pub(super) fn velocity_hint(s: &Studio, preview: Option<&[u8]>) -> Option<String> {
    let target = s.notes.length.target.as_ref()?;
    let Command::Velocity(mode) = target.command else {
        return None;
    };
    let example = match mode {
        // The inline field stays beside Snap. Keep the clip title visible.
        expression::Mode::Set => return None,
        expression::Mode::Scale => "Scale · 80%",
        expression::Mode::Ramp => "Ramp · 40 110 in",
    };
    target.resolve(s)?;
    if let Some(levels) = preview {
        let mut selected = target.group.iter().map(|&i| levels[i]);
        let first = selected.next()?;
        let (min, max) = selected.fold((first, first), |(a, b), v| (a.min(v), b.max(v)));
        return Some(format!("Vel {min}–{max} · {} selected", target.group.len()));
    }
    Some(example.into())
}

pub(super) fn preview_caption(s: &Studio, notes: &[MidiNote]) -> Option<(String, String)> {
    let target = s.notes.length.target.as_ref()?;
    match target.command {
        Command::Staccato { .. } => {
            let percent = gate_percent(&s.notes.length.edit.text)?;
            let min = notes.iter().map(|n| n.duration).min()?;
            let max = notes.iter().map(|n| n.duration).max()?;
            let ticks = if min == max {
                min.to_string()
            } else {
                format!("{min}–{max}")
            };
            Some((
                format!("{percent}% · {ticks}t"),
                format!(
                    "Staccato {percent}% · {} notes · {ticks} ticks",
                    notes.len()
                ),
            ))
        }
        Command::Invert => {
            let pivot = parse_pivot(&s.notes.length.edit.text)?;
            let low = notes.iter().map(|n| n.key).min()?;
            let high = notes.iter().map(|n| n.key).max()?;
            let span = if low == high {
                pitch(low)
            } else {
                format!("{}–{}", pitch(low), pitch(high))
            };
            Some((
                format!("Inv {} ({pivot}) · {span}", pitch(pivot)),
                format!(
                    "Invert about {} ({pivot}) · {} notes · {span}",
                    pitch(pivot),
                    notes.len()
                ),
            ))
        }
        Command::Retrograde { .. } => {
            let clip = target.resolve(s)?;
            let grid = Controller::midi_grid(&clip).ok()?;
            let bounds = parse_onsets(&s.notes.length.edit.text, grid.bars * BAR)?;
            Some((
                format!("Rev [{}, {})", bounds.start, bounds.end),
                format!(
                    "Retrograde [{}, {}) · {} notes · half-open clip source ticks",
                    bounds.start,
                    bounds.end,
                    notes.len(),
                ),
            ))
        }
        Command::Accent => {
            let range = levels(notes)?;
            let voices = notes.len();
            let steps = notes.chunk_by(|a, b| a.start == b.start).count();
            Some((
                format!("{voices} · Vel {range}"),
                format!("{steps} attacks · {voices} notes · velocity {range}"),
            ))
        }
        Command::Strum => {
            let first = notes.iter().min_by_key(|n| n.start)?;
            let last = notes.iter().max_by_key(|n| n.start)?;
            Some((
                format!("{} → {}", first.start, last.start),
                format!(
                    "First {} at {} · last {} at {} · releases fixed",
                    pitch(first.key),
                    first.start,
                    pitch(last.key),
                    last.start
                ),
            ))
        }
        Command::Ratchet => {
            let first = notes.first().map(|n| n.start + n.duration)?;
            let last = notes.last().map(|n| n.start + n.duration)?;
            Some((
                format!("Off {first} → {last}"),
                format!("First release {first} · last release {last}"),
            ))
        }
        Command::Repeat => {
            let group = target.group.len();
            let first = levels(notes.get(..group)?)?;
            let last = levels(notes.get(notes.len().checked_sub(group)?..)?)?;
            Some((
                format!("Vel {first} → {last}"),
                format!("First velocity {first} · last {last}"),
            ))
        }
        Command::Move(place) => Some((place.caption(), s.notes.length.message.clone())),
        Command::LoopCopy { interval, .. } => Some((
            format!("Copy {interval:+}t"),
            s.notes.length.message.clone(),
        )),
        _ => None,
    }
}

pub(super) fn preview<'a>(
    s: &'a Studio,
    grid: &rizzdaw_rune::controller::Grid,
) -> Option<std::borrow::Cow<'a, [MidiNote]>> {
    let entry = &s.notes.length;
    let target = entry.target.as_ref()?;
    #[cfg(feature = "workspace-experimental")]
    if matches!(target.command, Command::Compare) {
        return None;
    }
    if matches!(
        target.command,
        Command::Length(_) | Command::Onsets | Command::Velocity(_)
    ) {
        return None;
    }
    let source = target.resolve(s)?;
    s.song.ctl.ensure_midi_batch_ready().ok()?;
    if matches!(target.command, Command::Move(_) | Command::LoopCopy { .. }) {
        return Some(std::borrow::Cow::Borrowed(&entry.moved));
    }
    if matches!(target.command, Command::Staccato { .. }) {
        let percent = gate_percent(&entry.edit.text)?;
        return grid
            .staccato_plan(&target.group, s.song.ctl.midi_window(&source), percent)
            .ok()
            .map(std::borrow::Cow::Owned);
    }
    if matches!(target.command, Command::Invert) {
        let pivot = parse_pivot(&entry.edit.text)?;
        return grid
            .invert_plan(&target.group, pivot)
            .ok()
            .map(std::borrow::Cow::Owned);
    }
    if matches!(target.command, Command::Retrograde { .. }) {
        let bounds = parse_onsets(&entry.edit.text, grid.bars * BAR)?;
        return grid
            .retrograde_plan(&target.group, s.song.ctl.midi_window(&source), bounds)
            .ok()
            .map(std::borrow::Cow::Owned);
    }
    if matches!(target.command, Command::Accent) {
        let (every, delta) = parse_accent(&entry.edit.text)?;
        let changes = grid.accent_plan(&target.group, every, delta).ok()?;
        let voices = changes
            .into_iter()
            .map(|(i, velocity)| MidiNote {
                velocity,
                ..grid.notes[i]
            })
            .collect();
        return Some(std::borrow::Cow::Owned(voices));
    }
    if matches!(target.command, Command::Strum) {
        let interval = parse_strum(&entry.edit.text)?;
        return grid
            .strum_plan(&target.group, s.song.ctl.midi_window(&source), interval)
            .ok()
            .map(std::borrow::Cow::Owned);
    }
    if matches!(target.command, Command::Ratchet) {
        let (count, gate) = parse_ratchet(&entry.edit.text)?;
        return grid
            .gated_ratchet_plan(
                *target.group.first()?,
                s.song.ctl.midi_window(&source),
                count,
                gate,
            )
            .ok()
            .map(std::borrow::Cow::Owned);
    }
    let (count, interval, increment) = parse_repeat(&entry.edit.text)?;
    grid.dynamic_repeat_plan(
        &target.group,
        s.song.ctl.midi_window(&source),
        count,
        interval,
        increment,
    )
    .ok()
    .map(std::borrow::Cow::Owned)
}

fn apply_placement(s: &mut Studio, tx: &mut Tx) {
    let Some(target) = s.notes.length.target.as_ref() else {
        return;
    };
    let command = target.command;
    let source = target.resolve(s);
    cancel(s);
    tx.focus("notes-grid", tx.press_point().is_none());
    let Some(source) = source else {
        s.notice = "Selection or cursor changed · preview again".into();
        return;
    };
    if s.notes.drag.is_some() || s.notes.create.is_some() || s.notes.stroke.is_some() {
        s.notice = "Finish the note gesture first".into();
        return;
    }
    if let Command::LoopCopy { interval, .. } = command {
        batch::edit_selection(s, &source, |ctl, indices| {
            ctl.copy_loop_pass(&source, indices, interval)
        });
        if s.notice.is_empty() {
            let direction = if interval < 0 { "earlier" } else { "later" };
            s.notice = format!("Copied one pass {direction} · {interval:+} ticks");
        }
        return;
    }
    let Command::Move(place) = command else {
        return;
    };
    batch::edit_selection(s, &source, |ctl, indices| {
        ctl.move_phrase_to(&source, indices, place.first)
    });
    if s.notice.is_empty() {
        s.notice = if place.first == place.cursor {
            format!("Moved phrase to tick {}", place.first)
        } else {
            format!("Moved phrase · ticks {}–{}", place.first, place.cursor)
        };
    }
}

fn submit(s: &mut Studio, tx: &mut Tx) {
    let Some(target) = s.notes.length.target.as_ref() else {
        return;
    };
    if matches!(target.command, Command::Move(_) | Command::LoopCopy { .. }) {
        return;
    }
    let Some(source) = target.resolve(s) else {
        cancel(s);
        s.notice = "Selection changed · reopen the entry".into();
        return;
    };
    #[cfg(feature = "workspace-experimental")]
    if let Command::Compare = target.command {
        let number = s.notes.length.edit.text.trim().parse::<usize>().ok();
        match comparison::select(s, number) {
            Ok(message) => {
                cancel(s);
                s.notice = message;
                tx.focus("notes-grid", true);
            }
            Err(message) => {
                s.notice = message.into();
                s.notes.length.error = true;
                s.notes.length.message.clone_from(&s.notice);
                tx.focus("notes-ghost-entry", false);
            }
        }
        tx.instant();
        return;
    }
    if let Command::Onsets = target.command {
        let Ok(grid) = Controller::midi_grid(&source) else {
            cancel(s);
            return;
        };
        let end = grid.bars * BAR;
        if let Some(ticks) = parse_onsets(&s.notes.length.edit.text, end) {
            cancel(s);
            batch::select_onsets(s, &source, &grid.notes, ticks);
            tx.focus("notes-grid", true);
        } else {
            s.notice = format!("Enter start and exclusive end ticks · 0 ≤ start < end ≤ {end}");
            s.notes.length.error = true;
            s.notes.length.message.clone_from(&s.notice);
            tx.focus("notes-onsets-entry", false);
        }
        return;
    }
    if let Command::Staccato { .. } = target.command {
        if tx.key_repeat() {
            return;
        }
        if s.notes.drag.is_some() || s.notes.create.is_some() || s.notes.stroke.is_some() {
            s.notice = "Finish the note gesture first".into();
        } else if let Some(percent) = gate_percent(&s.notes.length.edit.text) {
            let mut changed = 0;
            batch::edit_selection(s, &source, |ctl, group| {
                changed = ctl.staccato_notes(&source, group, percent)?;
                Ok(())
            });
            if s.notice.is_empty() {
                cancel(s);
                s.notice = if changed == 0 {
                    "Staccato · already at the one-tick minimum".into()
                } else {
                    format!("Staccato {percent}% · {changed} notes shortened")
                };
                tx.focus("notes-grid", true);
                return;
            }
        } else {
            s.notice = "Enter a whole gate percentage from 1 to 99, e.g. 50%".into();
        }
        s.notes.length.error = true;
        s.notes.length.message.clone_from(&s.notice);
        tx.focus("notes-staccato-entry", false);
        return;
    }
    if let Command::Invert = target.command {
        if tx.key_repeat() {
            return;
        }
        if s.notes.drag.is_some() || s.notes.create.is_some() || s.notes.stroke.is_some() {
            s.notice = "Finish the note gesture first".into();
        } else if let Some(pivot) = parse_pivot(&s.notes.length.edit.text) {
            let mut changed = 0;
            batch::edit_selection(s, &source, |ctl, group| {
                changed = ctl.invert_notes(&source, group, pivot)?;
                Ok(())
            });
            if s.notice.is_empty() {
                cancel(s);
                s.notice = if changed == 0 {
                    format!(
                        "Invert · no pitches changed about {} ({pivot})",
                        pitch(pivot)
                    )
                } else {
                    format!("Inverted {changed} notes about {} ({pivot})", pitch(pivot))
                };
                tx.focus("notes-grid", true);
                return;
            }
        } else {
            s.notice = "Enter a MIDI pivot 0–127 or pitch name, e.g. 60 or C4".into();
        }
        s.notes.length.error = true;
        s.notes.length.message.clone_from(&s.notice);
        tx.focus("notes-invert-entry", false);
        return;
    }
    if let Command::Retrograde { .. } = target.command {
        if tx.key_repeat() {
            return;
        }
        if s.notes.drag.is_some() || s.notes.create.is_some() || s.notes.stroke.is_some() {
            s.notice = "Finish the note gesture first".into();
        } else {
            let Ok(grid) = Controller::midi_grid(&source) else {
                cancel(s);
                return;
            };
            let end = grid.bars * BAR;
            if let Some(bounds) = parse_onsets(&s.notes.length.edit.text, end) {
                let mut changed = 0;
                batch::edit_selection(s, &source, |ctl, group| {
                    changed = ctl.retrograde_notes(&source, group, bounds.clone())?;
                    Ok(())
                });
                if s.notice.is_empty() {
                    cancel(s);
                    s.notice = if changed == 0 {
                        format!(
                            "Retrograde [{}, {}) · already symmetric · no changes written",
                            bounds.start, bounds.end
                        )
                    } else {
                        format!(
                            "Retrograde · {changed} notes mirrored in clip source ticks [{}, {})",
                            bounds.start, bounds.end
                        )
                    };
                    tx.focus("notes-grid", true);
                    return;
                }
            } else {
                s.notice = format!(
                    "Enter half-open clip source bounds [from, to) · 0 ≤ from < to ≤ {end}"
                );
            }
        }
        s.notes.length.error = true;
        s.notes.length.message.clone_from(&s.notice);
        tx.focus("notes-retrograde-entry", false);
        return;
    }
    if let Command::Velocity(mode) = target.command {
        if s.notes.drag.is_some() || s.notes.create.is_some() || s.notes.stroke.is_some() {
            s.notice = "Finish the note gesture first".into();
        } else {
            let mut count = 0;
            let text = s.notes.length.edit.text.clone();
            batch::edit_selection(s, &source, |ctl, group| {
                ctl.ensure_midi_batch_ready()?;
                let grid = Controller::midi_grid(&source)?;
                let mut changes = mode.plan(&grid.notes, group, &text)?;
                changes.retain(|&(i, v)| grid.notes[i].velocity != v);
                count = changes.len();
                if count == 0 {
                    return Ok(());
                }
                ctl.set_note_velocities(&source, &changes)
            });
            if s.notice.is_empty() {
                cancel(s);
                s.notice = format!("Velocity · {count} notes changed");
                tx.focus("notes-grid", true);
                return;
            }
        }
        s.notes.length.error = true;
        s.notes.length.message.clone_from(&s.notice);
        tx.focus(mode.field(), false);
        return;
    }
    if let Command::Accent = target.command {
        if s.notes.drag.is_some() || s.notes.create.is_some() || s.notes.stroke.is_some() {
            s.notice = "Finish the note gesture first".into();
        } else if let Some((every, delta)) = parse_accent(&s.notes.length.edit.text) {
            let mut count = 0;
            batch::edit_selection(s, &source, |ctl, group| {
                ctl.ensure_midi_batch_ready()?;
                let changes = Controller::midi_grid(&source)?.accent_plan(group, every, delta)?;
                count = changes.len();
                ctl.set_note_velocities(&source, &changes)
            });
            if s.notice.is_empty() {
                cancel(s);
                s.notice = format!("Accent · {count} notes · velocity {delta:+}");
                tx.focus("notes-grid", true);
                return;
            }
        } else {
            s.notice = "Enter a positive step and nonzero velocity change, e.g. 2 +10".into();
        }
        s.notes.length.error = true;
        s.notes.length.message.clone_from(&s.notice);
        tx.focus("notes-accent-entry", false);
        return;
    }
    if let Command::Strum = target.command {
        if s.notes.drag.is_some() || s.notes.create.is_some() || s.notes.stroke.is_some() {
            s.notice = "Finish the note gesture first".into();
        } else if let Some(interval) = parse_strum(&s.notes.length.edit.text) {
            batch::edit_selection(s, &source, |ctl, group| {
                ctl.strum_notes(&source, group, interval)
            });
            if s.notice.is_empty() {
                cancel(s);
                s.notice = format!("Strummed {interval:+} ticks per voice · releases fixed");
                tx.focus("notes-grid", true);
                return;
            }
        } else {
            s.notice = "Enter nonzero whole ticks, e.g. +30 or -15".into();
        }
        s.notes.length.error = true;
        s.notes.length.message.clone_from(&s.notice);
        tx.focus("notes-strum-entry", false);
        return;
    }
    if let Command::Ratchet = target.command {
        if let Some((count, gate)) = parse_ratchet(&s.notes.length.edit.text) {
            batch::edit_selection(s, &source, |ctl, group| {
                let [index] = group else {
                    anyhow::bail!("Select one note to subdivide")
                };
                ctl.gated_ratchet_note(&source, *index, count, gate)
            });
            if s.notice.is_empty() {
                cancel(s);
                s.notice = format!("Ratchet · {count} strikes");
                tx.focus("notes-grid", true);
                return;
            }
        } else {
            s.notice = "Enter a whole strike count and optional gate, e.g. 3 1/2".into();
        }
        s.notes.length.error = true;
        s.notes.length.message.clone_from(&s.notice);
        tx.focus("notes-ratchet-entry", false);
        return;
    }
    let Command::Length(max) = target.command else {
        if let Some((count, interval, increment)) = parse_repeat(&s.notes.length.edit.text) {
            let mut added = 0;
            batch::edit_selection(s, &source, |ctl, indices| {
                added =
                    ctl.repeat_notes_with_velocity(&source, indices, count, interval, increment)?;
                Ok(())
            });
            if s.notice.is_empty() {
                cancel(s);
                s.notice = format!("Repeated {count} times · {added} notes added");
                tx.focus("notes-grid", true);
                return;
            }
        } else {
            s.notice =
                "Enter count, beats in whole ticks and optional velocity change, e.g. 2 0.5 -5"
                    .into();
        }
        s.notes.length.error = true;
        s.notes.length.message.clone_from(&s.notice);
        tx.focus("notes-repeat-entry", false);
        return;
    };
    let value = s.notes.length.edit.text.trim().parse::<i64>().ok();
    let Some(duration) = value.filter(|n| (1..=max).contains(n)) else {
        s.notice = format!("Length is whole ticks in 1..={max} · nothing was written");
        s.notes.length.error = true;
        s.notes.length.message.clone_from(&s.notice);
        tx.focus("notes-length-entry", false);
        return;
    };
    cancel(s);
    batch::edit_selection(s, &source, |ctl, indices| {
        ctl.set_note_lengths(&source, indices, duration)
    });
    s.notes.toolbar_cursor = Some("notes-length".into());
    tx.focus("notes-toolbar", true);
}

#[derive(PartialEq)]
pub(super) enum Slot {
    Header,
    Length,
    Velocity,
}

pub(super) fn field(s: &Studio, p: &Palette, slot: Slot) -> Option<El> {
    let entry = &s.notes.length;
    let target = entry.target.as_ref()?;
    let location = match target.command {
        Command::Length(_) => Slot::Length,
        Command::Velocity(expression::Mode::Set) => Slot::Velocity,
        _ => Slot::Header,
    };
    if location != slot {
        return None;
    }
    let count = target.group.len();
    if matches!(target.command, Command::Move(_) | Command::LoopCopy { .. }) {
        target.resolve(s)?;
        let (id, caption) = if matches!(target.command, Command::LoopCopy { .. }) {
            ("notes-apply-loop-copy", "Copy")
        } else {
            ("notes-apply-move", "Move")
        };
        return Some(
            p.control(id, caption, 62., true, |_| {})
                .label(entry.message.clone())
                .help(entry.message.clone())
                .on_press(apply_placement)
                .on_focus_change(|s: &mut Studio, focused, _| {
                    if !focused
                        && matches!(
                            s.notes.length.target.as_ref().map(|t| t.command),
                            Some(Command::Move(_) | Command::LoopCopy { .. })
                        )
                    {
                        cancel(s);
                    }
                })
                .on_key_preview(|s: &mut Studio, event, tx: &mut Tx| {
                    match event.key {
                        rune::Key::Escape => {
                            cancel(s);
                            tx.focus("notes-grid", true);
                        }
                        rune::Key::Enter => apply_placement(s, tx),
                        _ => return false,
                    }
                    true
                }),
        );
    }
    let (key, label, help, back) = match target.command {
        #[cfg(feature = "workspace-experimental")]
        Command::Compare => (
            "notes-ghost-entry",
            "Ghost MIDI track number, zero for off".into(),
            "Enter another track number to compare its overlapping MIDI notes. Zero turns ghosts off. Escape cancels.",
            "notes-grid",
        ),
        Command::Length(max) => (
            "notes-length-entry",
            format!("Length for {count} notes, 1 to {max} ticks"),
            "Enter sets every selected note to this duration. Escape cancels.",
            "notes-toolbar",
        ),
        Command::Onsets => (
            "notes-onsets-entry",
            "Select note attacks by source tick range".into(),
            "Start and exclusive end, e.g. 0 3840 for the first bar. Includes trimmed attacks. Escape cancels.",
            "notes-grid",
        ),
        Command::Repeat => (
            "notes-repeat-entry",
            format!(
                "Repeat {count} selected notes: count, beat interval and optional velocity change"
            ),
            "Type 3 1 for three copies a beat apart, or 3 1 -5 to soften each copy by five. Enter applies. Escape cancels.",
            "notes-grid",
        ),
        Command::Accent => (
            "notes-accent-entry",
            format!("Accent {count} selected notes by rhythmic step"),
            "Type 2 +10 to raise every second selected attack by ten, or 1 -5 to soften all. Chords count once. Enter applies. Escape cancels.",
            "notes-grid",
        ),
        Command::Velocity(mode) => (
            mode.field(),
            format!("Velocity for {count} selected notes. {}", mode.hint()),
            mode.hint(),
            "notes-grid",
        ),
        Command::Staccato { .. } => (
            "notes-staccato-entry",
            format!("Staccato gate for {count} selected notes, 1 to 99 percent"),
            "Keep a percentage of each playable length. Round down to whole ticks, minimum one. Attacks stay fixed. Enter applies. Escape cancels.",
            "notes-grid",
        ),
        Command::Invert => (
            "notes-invert-entry",
            format!("Invert {count} selected notes about a MIDI pivot or pitch name"),
            "Enter a MIDI number 0–127 or pitch name like C4. Enter applies. Escape cancels.",
            "notes-grid",
        ),
        Command::Retrograde { .. } => (
            "notes-retrograde-entry",
            format!(
                "Retrograde {count} selected notes within half-open clip source ticks [from, to)"
            ),
            "Enter start and exclusive end in clip source ticks, e.g. 960 3840. Uses note ends. Enter applies. Escape cancels.",
            "notes-grid",
        ),
        Command::Strum => (
            "notes-strum-entry",
            format!("Strum {count} voices by signed whole ticks"),
            "Lowest pitch stays put. Type +30 to delay higher notes or -15 to start them earlier. Enter applies. Escape cancels.",
            "notes-grid",
        ),
        Command::Ratchet => (
            "notes-ratchet-entry",
            "Subdivide one note: count and optional gate fraction".into(),
            "Type 3 for full strikes or 3 1/2 for half gates. Every release must land on a whole tick. Enter applies. Escape cancels.",
            "notes-grid",
        ),
        _ => return None,
    };
    target.resolve(s)?;
    let border = if entry.error {
        rune::Color::srgb_u8(244, 113, 99)
    } else {
        p.accent
    };
    Some(
        rune::text_input(&entry.edit, TextStyle::new(11., 600.).mono().lh(14.))
            .key(key)
            .label(label)
            .single_line()
            .size(
                if slot == Slot::Velocity {
                    42.
                } else if matches!(
                    target.command,
                    Command::Velocity(_) | Command::Retrograde { .. }
                ) {
                    78.
                } else {
                    62.
                } * p.scale,
                22. * p.scale,
            )
            .padding(3.)
            .color(p.ink)
            .fill(p.bg)
            .radius(3.)
            .border(1., border)
            .focus_ring(2., 1., border)
            .help(help)
            .on_edit(|s: &mut Studio| &mut s.notes.length.edit)
            .on_input_change(|s: &mut Studio, _| {
                if s.notes.length.error && s.notice == s.notes.length.message {
                    s.notice.clear();
                }
                s.notes.length.error = false;
                let update = s
                    .notes
                    .length
                    .target
                    .as_ref()
                    .filter(|target| {
                        matches!(target.command, Command::Invert | Command::Retrograde { .. })
                            && (s.notice.is_empty() || s.notice == s.notes.length.message)
                    })
                    .map(|target| {
                        let count = target.group.len();
                        if matches!(target.command, Command::Invert) {
                            return invert_notice(count, parse_pivot(&s.notes.length.edit.text));
                        }
                        target
                            .resolve(s)
                            .and_then(|clip| Controller::midi_grid(&clip).ok())
                            .and_then(|grid| {
                                parse_onsets(&s.notes.length.edit.text, grid.bars * BAR)
                            })
                            .map(|b| {
                                format!(
                                    "Retrograde [{}, {}) · {count} notes · half-open clip source ticks · Enter applies · Esc cancels",
                                    b.start, b.end
                                )
                            })
                            .unwrap_or_else(|| {
                                format!(
                                    "Retrograde · {count} notes · enter half-open clip source ticks [from, to) · Enter applies · Esc cancels"
                                )
                            })
                    });
                if let Some(next) = update {
                    s.notice = next.clone();
                    s.notes.length.message = next;
                }
            })
            .on_submit(submit)
            .on_focus_change(|s: &mut Studio, focused, _tx| {
                if focused {
                    return;
                }
                // A tab can take focus on Down, before workspace::interrupt
                // runs on release. Keep intentional expression text through
                // that transition, without taking focus back from the tab.
                #[cfg(feature = "workspace-experimental")]
                if crate::workspace::active(s)
                    && !_tx.focus_within("notes-editor")
                    && !s.notes.length.edit.text.is_empty()
                    && s.notes.length.target.as_ref().is_some_and(|target| {
                        matches!(target.command, Command::Velocity(_))
                            && target.resolve(s).is_some()
                    })
                {
                    return;
                }
                cancel(s);
            })
            .on_key_preview(move |s: &mut Studio, event, tx: &mut Tx| {
                if event.key != rune::Key::Escape {
                    return false;
                }
                cancel(s);
                tx.focus(back, true);
                true
            }),
    )
}
