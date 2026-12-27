//! A scrolling, zooming viewport over the whole clip: four bars and three
//! octaves by default, navigating through the engine's pattern limit. The view never owns a
//! mutable copy of the roll.
use super::{Controller, Page, Palette, Studio};
#[cfg(test)]
use rizz_core::PPQ;
use rizz_core::{Clip, ClipId, time::TICKS_PER_BAR as BAR};
use rizz_engine::music::{pattern::Scale, scale};
use rizzdaw_rune::controller::{MidiNote, MidiTransform};
use rune::{El, FileDialogOptions, Tx, el};
use std::cell::Cell;
use std::sync::{Arc, Weak};

#[path = "notes/batch.rs"]
mod batch;
#[cfg(all(test, feature = "workspace-experimental"))]
#[path = "arrange_mix/compact.rs"]
mod compact_mix;
#[cfg(feature = "workspace-experimental")]
#[path = "notes/comparison.rs"]
mod comparison;
#[path = "notes/expression.rs"]
mod expression;
#[cfg(test)]
#[path = "notes/group_journey.rs"]
mod group_journey;
#[path = "notes/harmony.rs"]
mod harmony;
#[path = "notes/length.rs"]
mod length;
#[cfg(test)]
#[path = "notes/midi_parity.rs"]
mod midi_parity;
#[cfg(test)]
#[path = "notes/midi_paths.rs"]
mod midi_paths;
#[path = "notes/navigation.rs"]
mod navigation;
#[path = "notes/overview.rs"]
pub(super) mod overview;
#[cfg(feature = "workspace-experimental")]
#[path = "notes/performance.rs"]
mod performance;
#[path = "notes/progression.rs"]
mod progression;
#[path = "notes/scale.rs"]
mod roll_scale;
#[path = "notes/ruler.rs"]
pub(super) mod ruler;
#[cfg(test)]
#[path = "notes/scale_tests.rs"]
mod scale_tests;
#[path = "notes/surface.rs"]
mod surface;
#[path = "notes/targets.rs"]
mod targets;
#[cfg(feature = "workspace-experimental")]
#[path = "notes/tools.rs"]
mod tools;
#[cfg(feature = "workspace-experimental")]
pub(super) use performance::sync_playhead;
#[cfg(test)]
#[path = "notes/viewport_tests.rs"]
mod viewport_tests;

/// Progressive layout tiers for small panels, mirroring the mixer strip
/// philosophy: positions always derive from the panel bounds, and lower-value
/// control groups hide as space runs out instead of overlapping or escaping.
/// Written by `view` through interior mutability so the toolbar model, the
/// key handler and construction always agree on what exists.
#[derive(Clone, Copy, Default)]
struct NotesTiers {
    summary: bool,
    shape: bool,
    /// h < 230: the whole bottom control strip and the velocity lane hide.
    cramped: bool,
    /// w < 1050: the quantize/shift-all pattern cluster hides.
    narrow: bool,
    length: bool,
    staccato: bool,
    invert: bool,
    /// w < 850: file, grid-step and edit-row controls yield to Snap and append.
    slim: bool,
    /// Default rows: three octaves at full height, two when compact. Short
    /// docks start at one octave and can fit a wider recorded phrase.
    rows: u8,
    opening: Option<OpeningPitch>,
    /// Left edge of the optional pair of pitch zoom buttons.
    pitch_controls: Option<f32>,
    /// Note selectors share the division chooser's space or, in a short
    /// dock, the pitch zoom slot.
    note_controls: Option<f32>,
    velocity_entry: bool,
    key_controls: bool,
    scale_lock: bool,
    scale_fold: bool,
    octave_controls: bool,
    direct_step: bool,
    can_step: bool,
    step: bool,
    edits: bool,
}

impl NotesTiers {
    fn selection_velocity(self) -> bool {
        // The slim row has no timing buttons and can fit the same velocity
        // actions (including keyboard roving) as the expanded editor.
        self.edits && (!self.narrow || (cfg!(feature = "workspace-experimental") && self.slim))
    }
}

/// Visible slice of the roll. Panning moves one bar at a time, preserving
/// the grid-aligned offset set by pointer zoom. Every time surface and
/// gesture reads the same absolute source origin from `start()`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Viewport {
    clip: ClipId,
    bar: i64,
    inset: i64,
    low: u8,
    zoom: i64,
}

/// Three octaves of rows in the canonical viewport.
const ROWS: u8 = 36;

/// Remember the instrument phrase's original extent, so edits do not move
/// the keys under the pointer. Keep can fill an empty starter in place.
#[derive(Clone, Copy)]
struct OpeningPitch {
    clip: ClipId,
    bass: u8,
    top: u8,
}

impl OpeningPitch {
    fn for_roll(s: &Studio, clip: ClipId, notes: &[MidiNote]) -> Option<Self> {
        let first = notes.first()?;
        if let Some(saved) = s.notes.tiers.get().opening.filter(|p| p.clip == clip) {
            return Some(saved);
        }
        if s.layout.float_editor
            || s.notes.fold
            || s.notes.window.is_some_and(|vp| vp.clip == clip)
            || !rizzdaw_rune::controller::forge::live_midi(s.song.doc().tracks().get(s.track)?)
        {
            return None;
        }
        let mut bass = first.key;
        let mut top = first.key;
        for note in notes {
            bass = bass.min(note.key);
            top = top.max(note.key);
        }
        Some(Self { clip, bass, top })
    }

    fn rows(self) -> u8 {
        // Two spare keys on each side and at least one octave for entry.
        (self.top - self.bass + 5).max(12)
    }

    fn low(self, rows: u8, first: u8) -> u8 {
        let span = self.top - self.bass + 1;
        if span > rows {
            // Keep the opening attack visible without wasting rows beyond
            // either end of a phrase wider than the panel can show.
            first
                .saturating_sub(rows / 2)
                .clamp(self.bass, self.top + 1 - rows)
        } else {
            self.bass.saturating_sub((rows - span) / 2)
        }
    }
}

/// A full-height grid can fit one extra octave while retaining at least
/// two points per row. Compact tiers already use all the available space.
fn row_limit(tiers: NotesTiers) -> u8 {
    match tiers.rows {
        0 | ROWS => 48,
        rows => rows,
    }
}

fn visible_rows(s: &Studio) -> u8 {
    let tiers = s.notes.tiers.get();
    let default = if tiers.rows == 0 { ROWS } else { tiers.rows };
    s.notes
        .pitch_rows
        .or_else(|| {
            let fit = tiers.opening?;
            (fit.clip == current(s)?.id()).then(|| fit.rows())
        })
        .unwrap_or(default)
        .min(row_limit(tiers))
}
const ZOOMS: [i64; 4] = [1, 2, 4, 8];

impl Viewport {
    // The played bass can sit above the pitch chosen as the root. Fit
    // the sounding interval, even on a twelve-row roll at MIDI 127.
    fn reveal_voicing_for(
        &mut self,
        bars: i64,
        rows: u8,
        tick: i64,
        tones: &[u8],
        root: u8,
        mode: Scale,
        fold: bool,
    ) {
        if let (Some(&bass), Some(&top)) = (tones.first(), tones.last())
            && bass <= 127
            && top <= 127
            && if fold {
                roll_scale::in_scale(root, mode, bass)
                    && roll_scale::in_scale(root, mode, top)
                    && roll_scale::key_span(root, mode, bass, top) <= usize::from(rows)
            } else {
                top.saturating_sub(bass) < rows
            }
        {
            self.reveal_for(bars, rows, tick, bass, root, mode, fold);
            self.reveal_for(bars, rows, tick, top, root, mode, fold);
        }
    }

    fn start(self) -> i64 {
        self.bar * BAR + self.inset
    }

    fn span(self) -> i64 {
        self.zoom * BAR
    }

    fn clamped_for(mut self, bars: i64, rows: u8, root: u8, mode: Scale, fold: bool) -> Self {
        self.zoom = self.zoom.clamp(1, 8);
        let origin = self.start().clamp(0, (bars - self.zoom).max(0) * BAR);
        self.bar = origin / BAR;
        self.inset = origin % BAR;
        self.low = roll_scale::clamp_low(root, mode, self.low, rows, fold);
        self
    }

    #[cfg(test)]
    fn clamped(self, bars: i64, rows: u8) -> Self {
        self.clamped_for(bars, rows, 0, Scale::Chromatic, false)
    }

    /// Keep the exact source cell under the pointer, including when a
    /// short pattern renders fewer columns than the nominal zoom. Using
    /// the difference of column indices lets opposite zoom steps cancel
    /// until the viewport hits a clip edge.
    #[cfg(feature = "workspace-experimental")]
    fn anchor_zoom(&mut self, old_zoom: i64, bars: i64, step: i64, fraction: f32) {
        let column = |zoom: i64| {
            let count = zoom.min(bars) * (BAR / step);
            ((fraction * count as f32).floor() as i64).clamp(0, count - 1)
        };
        self.inset += (column(old_zoom) - column(self.zoom)) * step;
        // `clamped` normalizes this signed displacement before publication.
    }

    /// Minimal scroll bringing tick `start` and `key` inside the viewport;
    /// already-visible notes never move the view.
    fn reveal_for(
        &mut self,
        bars: i64,
        rows: u8,
        start: i64,
        key: u8,
        root: u8,
        mode: Scale,
        fold: bool,
    ) {
        if start < self.start() {
            self.bar = start / BAR;
            self.inset = 0;
        } else if start >= self.start() + self.span() {
            self.bar = start / BAR - (self.zoom - 1);
            self.inset = 0;
        }
        self.low = roll_scale::reveal_low(root, mode, self.low, rows, key, fold);
        *self = self.clamped_for(bars, rows, root, mode, fold);
    }
}

/// Resolve the visible viewport for the current clip: the stored window when
/// it belongs to this clip, else the opening pitch fit or the first note's
/// octave. Always clamped against the clip's real length so shrunken clips
/// never strand the view outside the music.
fn viewport(s: &Studio, clip: &Arc<Clip>, grid: &rizzdaw_rune::controller::Grid) -> Viewport {
    let id = clip.id();
    let rows = visible_rows(s);
    let mut vp = s
        .notes
        .window
        .filter(|vp| vp.clip == id)
        .unwrap_or_else(|| {
            let first = grid.notes.iter().min_by_key(|n| n.start);
            Viewport {
                clip: id,
                bar: first.map_or(0, |n| n.start / BAR),
                inset: 0,
                low: first.map_or(60, |n| {
                    s.notes
                        .tiers
                        .get()
                        .opening
                        .filter(|p| p.clip == id)
                        .map_or(n.key / 12 * 12, |p| p.low(rows, n.key))
                }),
                zoom: 4,
            }
        })
        .clamped_for(grid.bars, rows, grid.root, grid.scale, s.notes.fold);
    // Grid changes and adjacent recipes may choose a different division.
    vp.inset -= vp.inset % grid.step;
    vp
}

/// Scroll the viewport just enough that the note at `start`/`key` is
/// visible, then store it. Already-visible notes never move the view.
fn reveal_note(s: &mut Studio, clip: &Arc<Clip>, start: i64, key: u8) {
    if let Ok(grid) = Controller::midi_grid(clip) {
        let rows = visible_rows(s);
        let mut vp = viewport(s, clip, &grid);
        vp.reveal_for(
            grid.bars,
            rows,
            start,
            key,
            grid.root,
            grid.scale,
            s.notes.fold,
        );
        s.notes.window = Some(vp);
    }
}

fn group_visible(
    grid: &rizzdaw_rune::controller::Grid,
    group: &[usize],
    vp: Viewport,
    rows: u8,
    fold: bool,
) -> bool {
    let keys = roll_scale::rows(grid.root, grid.scale, vp.low, rows, fold);
    !group.is_empty()
        && group.iter().all(|&index| {
            grid.notes.get(index).is_some_and(|note| {
                keys.contains(&note.key)
                    && (vp.start()..vp.start() + vp.span()).contains(&note.start)
            })
        })
}

fn visible_group(
    s: &Studio,
    clip: &Arc<Clip>,
    grid: &rizzdaw_rune::controller::Grid,
    vp: Viewport,
) -> Option<Vec<usize>> {
    let group = batch::indices(s, clip);
    group_visible(grid, &group, vp, visible_rows(s), s.notes.fold).then_some(group)
}

/// Zoom and resolution changes must not push an already-visible chord out of
/// the roll. Keep the whole group when it fits; otherwise reveal its primary.
fn reveal_group(
    s: &mut Studio,
    clip: &Arc<Clip>,
    grid: &rizzdaw_rune::controller::Grid,
    group: &[usize],
) {
    let rows = visible_rows(s);
    let mut vp = viewport(s, clip, grid);
    let fold = s.notes.fold;
    if group_visible(grid, group, vp, rows, fold) {
        return;
    }
    let notes: Vec<_> = group
        .iter()
        .filter_map(|&index| grid.notes.get(index).copied())
        .collect();
    if notes.len() != group.len() || notes.is_empty() {
        return;
    }
    let min_start = notes.iter().map(|n| n.start).min().unwrap();
    let max_start = notes.iter().map(|n| n.start).max().unwrap();
    let min_key = notes.iter().map(|n| n.key).min().unwrap();
    let max_key = notes.iter().map(|n| n.key).max().unwrap();
    let step = grid.step.max(1);
    // Viewport origins stay grid-aligned, so a raw attack span smaller than
    // the window still may not fit between two aligned grid lines.
    let lower = (max_start - vp.span() + 1).max(0);
    let first = lower + (step - lower.rem_euclid(step)) % step;
    let time_fits = first <= min_start;
    // A folded window spans scale degrees, not consecutive semitones.
    let keys = roll_scale::rows(grid.root, grid.scale, min_key, rows, fold);
    let pitch_fits = notes.iter().all(|note| keys.contains(&note.key));
    if time_fits {
        let mut origin = vp.start();
        if min_start < origin {
            origin = min_start.div_euclid(step) * step;
        } else if max_start >= origin + vp.span() {
            origin = first;
        }
        vp.bar = origin.div_euclid(BAR);
        vp.inset = origin.rem_euclid(BAR);
    }
    if pitch_fits {
        for key in [min_key, max_key] {
            vp.low = roll_scale::reveal_low(grid.root, grid.scale, vp.low, rows, key, fold);
        }
    }
    if !time_fits || !pitch_fits {
        if let Some(primary) = selected_note_index(s, clip)
            && let Some(note) = grid.notes.get(primary)
        {
            vp.reveal_for(
                grid.bars, rows, note.start, note.key, grid.root, grid.scale, fold,
            );
        }
    }
    vp = vp.clamped_for(grid.bars, rows, grid.root, grid.scale, fold);
    if vp != viewport(s, clip, grid) {
        s.notes.window = Some(vp);
    }
}

#[derive(Default)]
pub struct State {
    pointer: RollPointer,
    #[cfg(feature = "workspace-experimental")]
    comparison: comparison::State,
    #[cfg(feature = "workspace-experimental")]
    playhead: performance::Playhead,
    navigation: navigation::Cache,
    window: Option<Viewport>,
    pitch_rows: Option<u8>,
    new_bars: Option<i64>,
    selected: Option<(Weak<Clip>, usize)>,
    batch: batch::Batch,
    new_velocity: Option<u8>,
    // Disclosures are local to the roll. Closing step entry leaves its
    // cursor, voicing, advance and gate intact for the next phrase.
    step_open: bool,
    edits_open: bool,
    grid_open: bool,
    bars_open: bool,
    fine: bool,
    /// Session view state: snap drawn/moved/entered pitches to the clip key.
    lock: bool,
    /// Session view state: show only key-tone rows instead of all 128 pitches.
    fold: bool,
    stroke: Option<Stroke>,
    drag: Option<Drag>,
    create: Option<Create>,
    /// Step-entry cursor: the clip tick the next inserted note lands at.
    /// Keyed by clip so switching clips never carries a foreign position.
    step_cursor: Option<(ClipId, i64)>,
    // The first Insert after Shift+End has stricter overlap guarantees
    // than ordinary entry. Retuning must not bypass them.
    carried: Option<(ClipId, i64, u64)>,
    stamp: Stamp,
    inversion: u8,
    // Session-only offset. The picked root remains intact across octave changes.
    step_octave: i8,
    /// Pitch of the next step-inserted note; `None` is middle C (60).
    step_key: Option<u8>,
    /// Cursor advance in ticks, always one of
    /// [`ADVANCES`]; `None` is an eighth note (480).
    step_duration: Option<i64>,
    gate: Gate,
    /// Roving cursor of the toolbar composite: the key of the control arrows
    /// last moved to. `None` resolves to the first enabled control.
    toolbar_cursor: Option<String>,
    #[cfg(feature = "workspace-experimental")]
    tools: Option<tools::Draft>,
    length: length::Entry,
    tiers: Cell<NotesTiers>,
    /// Sub-notch wheel remainders (keys, bars, zoom lines) so high-resolution
    /// trackpads scroll smoothly while notches keep their chunk.
    wheel_keys: f32,
    wheel_bars: f32,
    wheel_zoom: f32,
    wheel_pitch_zoom: f32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RollTarget {
    Cell(u8, i64),
    Note(usize),
}

#[derive(Default)]
struct RollPointer {
    epoch: u32,
    released: Option<RollTarget>,
}

impl RollPointer {
    // Rune queues a stationary pointer Press after Drag Up. Keyboard and AT
    // invoke directly. A note and its underlying empty cell never share an arm.
    fn accepts_press(&mut self, tx: &Tx, target: RollTarget) -> bool {
        tx.press_point().is_none() || self.released.take() == Some(target)
    }

    // Rune may route the release through a rebuilt handler at the same key.
    // Carry the mount generation in gesture scratch, not the view closure.
    fn accepts(&mut self, d: &mut rune::Drag) -> bool {
        // Only the immediately following Press can consume a release. A
        // drag returning to its origin may have no Press at all.
        self.released = None;
        let stamp = [(self.epoch >> 16) as f32, (self.epoch & 0xffff) as f32];
        if d.phase == rune::Phase::Down {
            d.set_data_xy(stamp);
        }
        d.data_xy() == stamp
    }
}

/// A chooser can take the pointer between Down and Up, including when the
/// roll lives in a second window. A later release must not finish the edit
/// even if the chooser has been cancelled and the same clip is still visible.
pub(crate) fn interrupt_pointer(s: &mut Studio) {
    let notes = &mut s.notes;
    notes.pointer.epoch = notes.pointer.epoch.wrapping_add(1);
    notes.pointer.released = None;
    notes.drag = None;
    notes.create = None;
    notes.stroke = None;
}

/// Retire press-time geometry before the workspace hides or reparents us.
/// No document edit, selection reset, or focus request belongs here.
#[cfg(feature = "workspace-experimental")]
pub(crate) fn interrupt_workspace(s: &mut Studio) {
    interrupt_pointer(s);
    let notes = &mut s.notes;
    notes.tools = None;
    notes.wheel_keys = 0.;
    notes.wheel_bars = 0.;
    notes.wheel_zoom = 0.;
    notes.wheel_pitch_zoom = 0.;
    length::interrupt_workspace(s);
}

struct Drag {
    source: Weak<Clip>,
    index: usize,
    group: Vec<usize>,
    delta: MidiTransform,
}

/// A drag-create on empty cells: press in empty space, sweep right or left to
/// size, release to publish one note. Stays in memory until pointer-up so a
/// cancelled gesture writes nothing; a click that never leaves the click slop
/// is left to the press handler, which adds the same one-step note.
struct Create {
    source: Weak<Clip>,
    /// (first tick, zoom) the gesture's viewport-relative columns belong to.
    view: (i64, i64),
    /// Row the pointer pressed on; marquee bounds follow visible rows.
    key: u8,
    /// Pitch written on release, after any scale-lock placement.
    draw_key: u8,
    column: usize,
    span: (usize, usize),
    // Shift-drag from an empty cell selects attacks rather than drawing.
    marquee_to: Option<u8>,
}

impl Create {
    fn matches(&self, clip: &Arc<Clip>, view: (i64, i64)) -> bool {
        self.view == view && self.source.upgrade().is_some_and(|c| Arc::ptr_eq(&c, clip))
    }
}

struct Stroke {
    source: Weak<Clip>,
    /// (first tick, lowest key, zoom) the painted columns belong to.
    view: (i64, u8, i64),
    last: (usize, u8),
    values: Vec<Option<u8>>,
    #[cfg(feature = "workspace-experimental")]
    trim: Option<performance::Trim>,
}

impl Stroke {
    fn matches(&self, clip: &Arc<Clip>, view: (i64, u8, i64)) -> bool {
        self.view == view && self.source.upgrade().is_some_and(|c| Arc::ptr_eq(&c, clip))
    }

    // A sustain entering from the left can be trimmed with its selection,
    // but has no visible attack for the column brush to paint.
    fn level(&self, index: usize, column: Option<usize>, velocity: u8) -> u8 {
        #[cfg(feature = "workspace-experimental")]
        if let Some(trim) = &self.trim {
            return trim.preview(index, velocity);
        }
        #[cfg(not(feature = "workspace-experimental"))]
        let _ = index;
        column.and_then(|col| self.values[col]).unwrap_or(velocity)
    }
}

// Interpolate skipped columns on quick sweeps, including reverse strokes.
fn paint(values: &mut [Option<u8>], from: (usize, u8), to: (usize, u8)) {
    let (a, b) = if from.0 <= to.0 {
        (from, to)
    } else {
        (to, from)
    };
    if a.0 == b.0 {
        values[to.0] = Some(to.1);
        return;
    }
    let span = b.0 - a.0;
    for (i, slot) in values[a.0..=b.0].iter_mut().enumerate() {
        *slot =
            Some(((usize::from(a.1) * (span - i) + usize::from(b.1) * i + span / 2) / span) as u8);
    }
}

fn current(s: &Studio) -> Option<&Arc<Clip>> {
    s.song.doc().tracks().get(s.track)?.clips().get(s.clip)
}

pub fn import(s: &mut Studio, tx: &mut Tx) {
    let Some(track) = s.song.doc().tracks().get(s.track) else {
        s.notice = "Add a track before importing MIDI".into();
        return;
    };
    let request = MidiFile {
        snapshot: Arc::downgrade(s.song.doc()),
        target: MidiTarget::Append(track.id(), current(s).map(|c| c.id())),
    };
    let opts = FileDialogOptions {
        title: "Append MIDI notes at project tempo".into(),
        ..Default::default()
    }
    .filter("Standard MIDI", &["mid", "midi"]);
    s.choose_midi(tx, opts, request);
}

pub fn export(s: &mut Studio, tx: &mut Tx) {
    let Some(source) = current(s)
        .filter(|c| Controller::midi_grid(c).is_ok_and(|g| !g.notes.is_empty()))
        .cloned()
    else {
        s.notice = "Select a synth pattern with notes to export".into();
        return;
    };
    let request = MidiFile {
        snapshot: Arc::downgrade(s.song.doc()),
        target: MidiTarget::Export(source),
    };
    let opts = FileDialogOptions {
        title: "Export full MIDI pattern to a new file".into(),
        file_name: Some("Pattern.mid".into()),
        ..Default::default()
    }
    .filter("Standard MIDI", &["mid", "midi"]);
    s.choose_midi(tx, opts, request);
}

/// Keep the initiating selection through the native chooser and any typed
/// retries. The shared path ticket also checks revision (including edit/undo).
pub(crate) struct MidiFile {
    snapshot: Weak<rizz_core::Document>,
    target: MidiTarget,
}

enum MidiTarget {
    Append(rizz_core::TrackId, Option<ClipId>),
    Export(Arc<Clip>),
}

impl MidiFile {
    pub(crate) fn exporting(&self) -> bool {
        matches!(self.target, MidiTarget::Export(_))
    }

    pub(crate) fn ready(&self, s: &mut Studio) -> bool {
        if s.record.active() || s.midiin.active() || s.automation.active() {
            s.notice = "Finish the current take before transferring MIDI".into();
            return false;
        }
        if s.song.ctl.undo_stack().in_gesture() || crate::forge::pending(s) {
            s.notice = "Finish the current edit before transferring MIDI".into();
            return false;
        }
        let selected = match &self.target {
            MidiTarget::Append(track, clip) => {
                s.song
                    .doc()
                    .tracks()
                    .get(s.track)
                    .is_some_and(|t| t.id() == *track)
                    && current(s).map(|c| c.id()) == *clip
            }
            MidiTarget::Export(source) => current(s).is_some_and(|c| Arc::ptr_eq(c, source)),
        };
        if !selected || !self.snapshot.ptr_eq(&Arc::downgrade(s.song.doc())) {
            s.notice = "Selection changed · retry MIDI transfer".into();
            return false;
        }
        true
    }

    /// False keeps a typed path available for correction after a failed operation.
    pub(crate) fn apply(&self, s: &mut Studio, tx: &mut Tx, path: &std::path::Path) -> bool {
        match &self.target {
            MidiTarget::Export(source) => match s.song.ctl.export_midi(source, path) {
                Ok(()) => {
                    s.notice = format!("Exported MIDI · {}", path.display());
                    true
                }
                Err(e) => {
                    s.notice = format!("Export MIDI: {e:#}");
                    false
                }
            },
            MidiTarget::Append(track, _) => {
                let mut added = None;
                s.run(|ctl| {
                    added = Some(ctl.import_midi(*track, path)?);
                    Ok(())
                });
                let Some(cid) = added else { return false };
                if let Some(index) = s.song.doc().tracks()[s.track]
                    .clips()
                    .iter()
                    .position(|c| c.id() == cid)
                {
                    s.select_clip(s.track, index);
                    batch::reset_clip(s);
                    s.switch(Page::Notes);
                    let bars = s.song.doc().tracks()[s.track].clips()[index].length().get() / BAR;
                    s.notice = format!(
                        "Imported MIDI notes · {bars} {} of 4/4 at project tempo ({} BPM) · no grid snap",
                        if bars == 1 { "bar" } else { "bars" },
                        s.song.doc().tempo().get()
                    );
                    tx.instant();
                }
                true
            }
        }
    }
}

fn select(s: &mut Studio, index: usize) {
    #[cfg(feature = "workspace-experimental")]
    {
        s.notes.tools = None;
    }
    length::cancel(s);
    s.notes.batch.clear();
    s.notes.selected = current(s).map(|c| (Arc::downgrade(c), index));
}

pub(super) fn dismiss_entry(s: &mut Studio, tx: &mut Tx) -> bool {
    #[cfg(feature = "workspace-experimental")]
    if tx.focus_within("notes-transform-panel") && s.notes.tools.take().is_some() {
        tx.focus("notes-toolbar", true);
        return true;
    }
    length::dismiss(s, tx)
}

// Only follow an index across a successful, order-preserving edit of its
// exact source. Undo, clip replacement and stale callbacks invalidate it.
fn edit(
    s: &mut Studio,
    source: &Arc<Clip>,
    index: Option<usize>,
    command: impl FnOnce(&mut Controller) -> anyhow::Result<()>,
) {
    if current(s).is_none_or(|c| !Arc::ptr_eq(c, source)) {
        return;
    }
    s.run(command);
    let resolved = if s.notice.is_empty() {
        index.and_then(|i| {
            let clip = current(s).filter(|c| c.id() == source.id())?.clone();
            let grid = Controller::midi_grid(&clip).ok()?;
            let note = grid.notes.get(i)?;
            Some((clip, i, note.start, note.key))
        })
    } else {
        None
    };
    if let Some((clip, i, start, key)) = resolved {
        reveal_note(s, &clip, start, key);
        select(s, i);
    }
}

fn neighbors(
    mut order: Vec<(i64, u8, usize)>,
    selected: Option<usize>,
) -> [Option<(i64, u8, usize)>; 2] {
    if order.is_empty() {
        return [None; 2];
    }
    order.sort_unstable();
    let len = order.len();
    let pos = order.iter().position(|&(_, _, i)| Some(i) == selected);
    [
        Some(order[pos.map_or(len - 1, |i| (i + len - 1) % len)]),
        Some(order[pos.map_or(0, |i| (i + 1) % len)]),
    ]
}

fn selected_note_index(s: &Studio, clip: &Arc<Clip>) -> Option<usize> {
    s.notes
        .selected
        .as_ref()
        .and_then(|(source, i)| Arc::ptr_eq(&source.upgrade()?, clip).then_some(*i))
}

// WI-STEPGATE-75: one exact duration for ghosts, carry and publication.
#[derive(Default, Copy, Clone, PartialEq, Eq)]
enum Gate {
    #[default]
    Full,
    ThreeQuarter,
    Half,
}

impl Gate {
    fn fraction(self) -> (i64, i64) {
        match self {
            Self::Full => (1, 1),
            Self::ThreeQuarter => (3, 4),
            Self::Half => (1, 2),
        }
    }

    fn ticks(self, advance: i64) -> Option<i64> {
        let (n, d) = self.fraction();
        (advance > 0 && advance % d == 0).then(|| advance / d * n)
    }
}

fn cycle_gate(s: &mut Studio) {
    let next = match s.notes.gate {
        Gate::Full => Gate::ThreeQuarter,
        Gate::ThreeQuarter => Gate::Half,
        Gate::Half => Gate::Full,
    };
    set_gate(s, next);
}

fn set_gate(s: &mut Studio, gate: Gate) {
    s.notes.gate = gate;
    let advance = s.notes.step_duration.unwrap_or(480);
    s.notice = match s.notes.gate.ticks(advance) {
        Some(ticks) => format!("Gate {ticks} ticks · advance {advance} ticks"),
        None => "Gate needs whole ticks · choose another step or gate".into(),
    };
}

// WI-CHORD-59. The single-note case uses exactly the same preflight as
// the chord, including carry to a slipped destination with limited space.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Stamp {
    #[default]
    Single,
    Major,
    Minor,
    Dominant,
}

impl Stamp {
    fn clamp_inversion(self, inversion: u8) -> u8 {
        inversion.min(self.shape().2.len() as u8 - 1)
    }

    // WI-INVERT-78. Rotate the lowest voices up one octave. Preserve
    // overflow pitches here so stamp_fits rejects the entire voicing.
    fn intervals(self, inversion: u8) -> impl Iterator<Item = u8> {
        let offsets = self.shape().2;
        let (raised, bass) = offsets.split_at(usize::from(self.clamp_inversion(inversion)));
        bass.iter().copied().chain(raised.iter().map(|&i| i + 12))
    }

    fn shape(self) -> (&'static str, &'static str, &'static [u8]) {
        match self {
            Self::Single => ("Off", "single note", &[0]),
            Self::Major => ("Maj", "major triad", &[0, 4, 7]),
            Self::Minor => ("Min", "minor triad", &[0, 3, 7]),
            Self::Dominant => ("7th", "dominant seventh", &[0, 4, 7, 10]),
        }
    }
}

const CHORD_OPTIONS: [(&str, Stamp); 4] = [
    ("notes-pick-single", Stamp::Single),
    ("notes-pick-major", Stamp::Major),
    ("notes-pick-minor", Stamp::Minor),
    ("notes-pick-seventh", Stamp::Dominant),
];
const GATE_OPTIONS: [(&str, Gate); 3] = [
    ("notes-pick-full", Gate::Full),
    ("notes-pick-three-quarter", Gate::ThreeQuarter),
    ("notes-pick-half", Gate::Half),
];

fn cycle_stamp(s: &mut Studio) {
    let next = match s.notes.stamp {
        Stamp::Single => Stamp::Major,
        Stamp::Major => Stamp::Minor,
        Stamp::Minor => Stamp::Dominant,
        Stamp::Dominant => Stamp::Single,
    };
    set_stamp(s, next);
}

fn set_stamp(s: &mut Studio, stamp: Stamp) {
    s.notes.stamp = stamp;
    s.notes.inversion = stamp.clamp_inversion(s.notes.inversion);
    s.notice = format!("Step entry · {}", stamp.shape().1);
    reveal_stamp(s);
}

fn step_root(s: &Studio) -> i16 {
    i16::from(s.notes.step_key.unwrap_or(60)) + 12 * i16::from(s.notes.step_octave)
}

fn step_tones(s: &Studio) -> Vec<u8> {
    // An inversion can sound entirely in range even when its
    // theoretical root is below zero. Never drop or clamp a single voice.
    let root = step_root(s);
    let tones: Vec<u8> = s
        .notes
        .stamp
        .intervals(s.notes.inversion)
        .map(|interval| u8::try_from(root + i16::from(interval)).unwrap_or(u8::MAX))
        .collect();
    if s.notes.lock
        && let Some((key_root, mode)) = clip_key(s)
    {
        return roll_scale::lock_tones(key_root, mode, &tones);
    }
    tones
}

fn octave_target(s: &Studio, direction: i8) -> Option<Vec<u8>> {
    let root = step_root(s) + 12 * i16::from(direction);
    s.notes
        .stamp
        .intervals(s.notes.inversion)
        .map(|interval| {
            u8::try_from(root + i16::from(interval))
                .ok()
                .filter(|&tone| tone <= 127)
        })
        .collect()
}

fn shift_octave(s: &mut Studio, direction: i8) {
    if octave_target(s, direction).is_some() {
        s.notes.step_octave += direction;
        reveal_stamp(s);
        s.notice = format!(
            "Step octave {:+} · P picks up an unshifted pitch",
            s.notes.step_octave
        );
    }
}

fn shift_semitone(s: &mut Studio, up: bool) {
    let root = step_root(s);
    let next = if s.notes.lock
        && let Some((key_root, mode)) = clip_key(s)
    {
        match roll_scale::step_root_in_scale(key_root, mode, root, up) {
            Some(key) => i16::from(key),
            None => return,
        }
    } else if (up && root < 127) || (!up && root > 0) {
        root + if up { 1 } else { -1 }
    } else {
        return;
    };
    // Rebase at a MIDI boundary only when the original key would
    // overflow. A negative virtual root can always climb back to zero.
    let mut octave = s.notes.step_octave;
    let mut key = next - 12 * i16::from(octave);
    while key < 0 && octave > i8::MIN {
        octave -= 1;
        key += 12;
    }
    while key > 127 && octave < i8::MAX {
        octave += 1;
        key -= 12;
    }
    if !(0..=127).contains(&key) {
        return;
    }
    s.notes.step_octave = octave;
    s.notes.step_key = Some(key as u8);
    reveal_stamp(s);
}

fn reveal_stamp(s: &mut Studio) {
    let Some(clip) = current(s) else { return };
    let Ok(grid) = Controller::midi_grid(clip) else {
        return;
    };
    let mut vp = viewport(s, clip, &grid);
    vp.reveal_voicing_for(
        grid.bars,
        visible_rows(s),
        step_tick(s, clip),
        &step_tones(s),
        grid.root,
        grid.scale,
        s.notes.fold,
    );
    s.notes.window = Some(vp);
}

fn cycle_inversion(s: &mut Studio) {
    let stamp = s.notes.stamp;
    if stamp != Stamp::Single {
        let voices = stamp.shape().2.len() as u8;
        s.notes.inversion = (stamp.clamp_inversion(s.notes.inversion) + 1) % voices;
        reveal_stamp(s);
    }
}

// The archived release, played duration and first whole transport tick
// after playback need not agree when the clip is slipped or cut.
fn release_readout(s: &Studio, clip: &Clip, note: MidiNote) -> (String, String) {
    let written = note.start + note.duration;
    let Some(placement) = s.song.ctl.midi_placement(clip) else {
        return (
            "No clock".into(),
            format!("Written release {written} · playback clock unavailable"),
        );
    };
    let Some(frames) = placement.scheduled_frames(note.start, note.duration) else {
        return (
            format!("Off {written} · hidden"),
            format!("Written release {written} · outside the played clip · 0 frames"),
        );
    };
    let short = placement
        .played(note.start, note.duration)
        .is_some_and(|(_, partial)| partial);
    let count = (frames.end - frames.start) as u64;
    let rate = u64::from(s.song.ctl.render_rate());
    let tenths = (count * 10_000 + rate / 2) / rate;
    let ms = format!("{}.{} ms", tenths / 10, tenths % 10);
    let cut = if short { " · cut" } else { "" };
    let tick = placement
        .release_tick(note.start, note.duration)
        .map_or_else(|| "—".into(), |t| t.to_string());
    let face = format!("Off {written}{cut} · {ms} · song {tick}");
    let detail = format!(
        "Written release {written}{cut} · played {count} frames ({ms}) · exclusive end frame {} · next song tick {tick}",
        frames.end
    );
    (face, detail)
}

// Spell nonmembers from their nearest scale degree. A tie is a flat of
// the next degree, including the wrapped tonic above the last interval.
fn degree_label(root: u8, mode: Scale, key: u8) -> Option<String> {
    if mode == Scale::Chromatic {
        return None;
    }
    let steps = scale::Scale::from(mode).intervals();
    let offset = (key % 12 + 12 - root % 12) % 12;
    Some(match steps.binary_search(&offset) {
        Ok(i) => (i + 1).to_string(),
        Err(i) => {
            let upper = steps.get(i).copied().unwrap_or(12);
            if upper - offset <= offset - steps[i - 1] {
                format!("♭{}", i % steps.len() + 1)
            } else {
                format!("♯{i}")
            }
        }
    })
}

/// Default to the first fully playable tick, including sub-tick source slips.
fn step_tick(s: &Studio, clip: &Arc<Clip>) -> i64 {
    let window = s.song.ctl.midi_window(clip);
    s.notes
        .step_cursor
        .filter(|(id, _)| *id == clip.id())
        .map_or(window.start, |(_, tick)| {
            tick.clamp(window.start, window.end)
        })
}

fn choose_note(s: &mut Studio, tx: &mut rune::Tx, index: usize) -> bool {
    let Some((clip, start, key)) = current(s).and_then(|clip| {
        Controller::midi_grid(clip)
            .ok()
            .and_then(|grid| grid.notes.get(index).copied())
            .map(|note| (clip.clone(), note.start, note.key))
    }) else {
        return false;
    };
    reveal_note(s, &clip, start, key);
    select(s, index);
    // Arrow navigation can follow a pointer selection with its ring hidden.
    if !tx.focus_visible() {
        tx.focus("notes-grid", true);
    }
    tx.instant();
    true
}

fn ordered_note(s: &Studio, pitch_order: bool, forward: bool) -> Option<usize> {
    let clip = current(s)?;
    let grid = Controller::midi_grid(clip).ok()?;
    if grid.notes.is_empty() {
        return None;
    }
    let selected = selected_note_index(s, clip);
    let mut order: Vec<(i64, i64, usize)> = grid
        .notes
        .iter()
        .enumerate()
        .map(|(i, note)| {
            if pitch_order {
                (i64::from(note.key), note.start, i)
            } else {
                (note.start, i64::from(note.key), i)
            }
        })
        .collect();
    order.sort_unstable();
    let len = order.len();
    let pos = order.iter().position(|&(_, _, i)| Some(i) == selected);
    let next = if forward {
        pos.map_or(0, |i| (i + 1) % len)
    } else {
        pos.map_or(len - 1, |i| (i + len - 1) % len)
    };
    order.get(next).map(|&(_, _, i)| i)
}

fn edge_note(s: &Studio, last: bool) -> Option<usize> {
    let clip = current(s)?;
    let grid = Controller::midi_grid(clip).ok()?;
    let notes = grid.notes.iter().enumerate();
    if last {
        notes.max_by_key(|(_, note)| (note.start, note.key))
    } else {
        notes.min_by_key(|(_, note)| (note.start, note.key))
    }
    .map(|(i, _)| i)
}

#[derive(Default)]
struct Edges {
    hidden: usize,
    shortened: usize,
    first: Option<usize>,
}

fn edges(s: &Studio, clip: &Clip, notes: &[MidiNote]) -> Edges {
    let mut result = Edges::default();
    if clip.source_offset().get() == 0
        && notes
            .iter()
            .all(|n| n.start + n.duration <= clip.length().get())
    {
        return result;
    }
    let Some(placement) = s.song.ctl.midi_placement(clip) else {
        return result;
    };
    for (i, n) in notes.iter().enumerate() {
        match placement.played(n.start, n.duration) {
            Some((_, false)) => continue,
            Some((_, true)) => result.shortened += 1,
            None => result.hidden += 1,
        }
        if result.first.is_none_or(|old| n.start < notes[old].start) {
            result.first = Some(i);
        }
    }
    result
}

fn show_edge(s: &mut Studio) {
    if s.notes.drag.is_some() || s.notes.create.is_some() || s.notes.stroke.is_some() {
        s.notice = "Finish the note gesture first".into();
        return;
    }
    let Some(clip) = current(s).cloned() else {
        return;
    };
    let Ok(grid) = Controller::midi_grid(&clip) else {
        return;
    };
    let report = edges(s, &clip, &grid.notes);
    if let Some(i) = report.first {
        let n = grid.notes[i];
        reveal_note(s, &clip, n.start, n.key);
        select(s, i);
        s.notice = format!(
            "{} stored · {} play · {} shortened · {} hidden · first edge at source tick {}",
            grid.notes.len(),
            grid.notes.len() - report.hidden,
            report.shortened,
            report.hidden,
            n.start
        );
    } else {
        s.notice = "No trimmed notes in this clip".into();
    }
}

fn activate_note(s: &mut Studio, tx: &mut rune::Tx) -> bool {
    let Some((clip, index)) =
        current(s).and_then(|clip| selected_note_index(s, clip).map(|index| (clip.clone(), index)))
    else {
        return false;
    };
    let Some(note) = Controller::midi_grid(&clip)
        .ok()
        .and_then(|grid| grid.notes.get(index).copied())
    else {
        return false;
    };
    if let Some(tick) = s
        .song
        .ctl
        .midi_placement(&clip)
        .and_then(|placement| placement.seek_tick(note.start, note.duration))
    {
        s.seek(tick);
    } else {
        s.notice = "Note outside the played clip · adjust trim or slip to hear it".into();
    }
    tx.instant();
    true
}

fn note_cell_key(id: ClipId, key: u8, start: i64, base: i64, step: i64) -> String {
    let column = ((start - base).max(0) / step) * step;
    format!("notes-cell-{id}-{key}-{}", base + column)
}

/// Sustain cells are boundaries strictly inside a note, not its attack or
/// release. Floor division keeps the first cell of a clipped hold visible
/// even if the attack is just one tick before this viewport.
fn sustain_columns(relative: i64, duration: i64, step: i64, cols: i64) -> std::ops::Range<usize> {
    let end = relative + duration;
    if relative >= cols * step || end <= 0 {
        return 0..0;
    }
    let first = (relative.div_euclid(step) + 1).max(0);
    let until = ((end - 1) / step + 1).min(cols);
    first as usize..until as usize
}

// Recompute on demand from the current selection and playback clock. A
// restored document after Undo can share the old Clip but have new bounds.
fn compare_rehearsal(s: &Studio) -> anyhow::Result<String> {
    use rizz_core::{ConstantTempoMap, TimeMap};
    anyhow::ensure!(
        s.notes.drag.is_none() && s.notes.create.is_none() && s.notes.stroke.is_none(),
        "Finish the note gesture first"
    );
    let source = current(s).ok_or_else(|| anyhow::anyhow!("Select a MIDI clip first"))?;
    let group = batch::indices(s, source);
    anyhow::ensure!(!group.is_empty(), "Select notes to compare first");
    let span = s.song.ctl.note_span(source, &group)?;
    let doc = s.song.doc();
    let relation = if let Some((a, b)) = doc.loop_range() {
        let map = ConstantTempoMap::new(doc.tempo(), s.song.ctl.render_rate())?;
        let head = span.frames.start - map.ticks_to_samples(a).get();
        let tail = map.ticks_to_samples(b).get() - span.frames.end;
        let state = if doc.loop_enabled() {
            "Loop"
        } else {
            "Loop off"
        };
        if head == 0 && tail == 0 {
            format!("{state} exact")
        } else {
            let edge = |frames: i64| {
                if frames < 0 {
                    format!("miss {}", frames.unsigned_abs())
                } else {
                    format!("spare {frames}")
                }
            };
            format!("{state} · head {} · tail {} frames", edge(head), edge(tail))
        }
    } else {
        "No loop".to_owned()
    };
    Ok(format!(
        "{relation} · {} play · {} hidden · {} shortened",
        span.playing,
        group.len() - span.playing,
        span.shortened
    ))
}

// Reveal the first missed *sounding* edge. A held note spanning the head
// can start inside an archived margin. Use source interpolation only for
// scrolling after the exact frame comparison has picked a winner.
fn reveal_loop_gap(s: &mut Studio) -> anyhow::Result<String> {
    use anyhow::Context;
    use rizz_core::{ConstantTempoMap, TimeMap};
    anyhow::ensure!(
        s.notes.drag.is_none() && s.notes.create.is_none() && s.notes.stroke.is_none(),
        "Finish the note gesture first"
    );
    let source = current(s).context("Select a MIDI clip first")?;
    let group = batch::indices(s, source);
    anyhow::ensure!(!group.is_empty(), "Select notes to compare first");
    let doc = s.song.doc();
    let (a, b) = doc.loop_range().context("Set a rehearsal loop first")?;
    let map = ConstantTempoMap::new(doc.tempo(), s.song.ctl.render_rate())?;
    let window = map.ticks_to_samples(a).get()..map.ticks_to_samples(b).get();
    let placement = s
        .song
        .ctl
        .midi_placement(source)
        .context("Missing playback clock")?;
    let grid = Controller::midi_grid(source)?;
    let mut first = None;
    let mut played = 0;
    for i in group {
        let n = grid
            .notes
            .get(i)
            .context("Selection changed · select the notes again")?;
        let Some(span) = placement.scheduled_frames(n.start, n.duration) else {
            continue;
        };
        played += 1;
        // A start exactly at the exclusive loop end is already outside.
        // A release exactly there, by contrast, is fully covered.
        let edge = if !window.contains(&span.start) {
            (span.start, false, n.key, i)
        } else if span.end > window.end {
            (span.end, true, n.key, i)
        } else {
            continue;
        };
        if first.is_none_or(|prior| edge < prior) {
            first = Some(edge);
        }
    }
    anyhow::ensure!(played != 0, "Selected notes are outside the played clip");
    let Some((frame, release, key, index)) = first else {
        return Ok("Loop covers every played note in the selection".into());
    };
    let n = grid.notes[index];
    let visible = placement
        .visible_source_ticks(n.start..n.start + n.duration)
        .context("Missing source edge")?;
    let (tick, label) = if release {
        (visible.end.ceil() as i64 - 1, "release")
    } else if visible.start > n.start as f64 {
        (visible.start.floor() as i64, "sustain")
    } else {
        (n.start, "attack")
    };
    let mut vp = viewport(s, source, &grid);
    vp.reveal_for(
        grid.bars,
        visible_rows(s),
        tick,
        key,
        grid.root,
        grid.scale,
        s.notes.fold,
    );
    let state = if doc.loop_enabled() {
        "Loop"
    } else {
        "Loop off"
    };
    s.notes.window = Some(vp);
    Ok(format!(
        "{state} misses {} {label} · project frame {frame}",
        pitch(key)
    ))
}

// WI-LOOPEDGE-87, extended to grouped attacks. Use the same outward-rounded
// schedule as Shift+Enter, including any sustain already playing at a slip.
fn loop_selection(s: &mut Studio, extend: bool) {
    if s.notes.drag.is_some() || s.notes.create.is_some() || s.notes.stroke.is_some() {
        s.notice = "Finish the note gesture first".into();
        return;
    }
    let Some(source) = current(s) else { return };
    let group = batch::indices(s, source);
    if group.is_empty() {
        s.notice = "Select notes to loop first".into();
        return;
    }
    let span = match s
        .song
        .ctl
        .ensure_midi_batch_ready()
        .and_then(|()| s.song.ctl.note_span(source, &group))
    {
        Ok(span) => span,
        Err(err) => {
            s.notice = err.to_string();
            return;
        }
    };
    let (start, end, enabled) = if extend {
        let doc = s.song.doc();
        let Some((a, b)) = doc.loop_range() else {
            s.notice = "No stored loop · press L to set one".into();
            return;
        };
        let start = a.get().min(span.ticks.start);
        let end = b.get().max(span.ticks.end);
        if (start, end) == (a.get(), b.get()) {
            s.notice = "Loop already covers the played selection".into();
            return;
        }
        (start, end, doc.loop_enabled())
    } else {
        (span.ticks.start, span.ticks.end, true)
    };
    s.run(|ctl| ctl.set_loop(Some((start, end)), enabled));
    if s.notice.is_empty() {
        let state = if enabled { "Loop" } else { "Loop off" };
        s.notice = format!(
            "{state} ticks {start}–{end} · {}/{} notes played · {} shortened",
            span.playing,
            group.len(),
            span.shortened
        );
    }
}

fn adjust_pass(s: &mut Studio, key: &rune::Key) {
    use rune::Key;
    if s.notes.drag.is_some() || s.notes.create.is_some() || s.notes.stroke.is_some() {
        s.notice = "Finish the note gesture first".into();
        return;
    }
    if let Err(err) = s.song.ctl.ensure_midi_batch_ready() {
        s.notice = err.to_string();
        return;
    }
    s.run(|ctl| match key {
        Key::Up | Key::Down => ctl.scale_loop_pass(*key == Key::Up),
        Key::PageUp | Key::PageDown => ctl.scale_loop_from_end(*key == Key::PageUp),
        Key::Left | Key::Right => ctl.shift_loop_pass(*key == Key::Right),
        _ => Ok(()),
    });
    if s.notice.is_empty()
        && let Some((a, b)) = s.song.doc().loop_range()
    {
        let state = if s.song.doc().loop_enabled() {
            "Loop"
        } else {
            "Loop off"
        };
        s.notice = format!(
            "{state} ticks {}–{} · {} ticks",
            a.get(),
            b.get(),
            b.get() - a.get()
        );
    }
}

// Local to the two editor focus stops, including when docked. Use the same
// edit as the semitone buttons even when the compact tier hides them.
fn note_shortcut(s: &mut Studio, event: &rune::KeyEvent, tx: &mut Tx) -> bool {
    let mods = event.mods;
    if !mods.shift {
        return batch::shortcut(s, event, tx);
    }
    if !tx.text_focused() && !mods.alt && (mods.ctrl || mods.cmd) {
        match event.key {
            rune::Key::Command('v' | 'V') => batch::paste_across(s),
            rune::Key::Command(key @ ('d' | 'D' | 'w' | 'W')) => {
                if let Err(err) = length::loop_copy_entry(s, tx, matches!(key, 'w' | 'W')) {
                    s.notice = err.to_string();
                }
            }
            rune::Key::Command('l' | 'L') => batch::legato(s),
            rune::Key::Command('p' | 'P') => {
                s.notice = compare_rehearsal(s).unwrap_or_else(|e| e.to_string());
            }
            rune::Key::Home => {
                s.notice = reveal_loop_gap(s).unwrap_or_else(|e| e.to_string());
            }
            rune::Key::End => loop_selection(s, true),
            rune::Key::Left | rune::Key::Right | rune::Key::Up | rune::Key::Down => {
                adjust_pass(s, &event.key);
            }
            rune::Key::PageUp | rune::Key::PageDown => {
                s.notice = batch::select_loop(s, event.key == rune::Key::PageUp)
                    .unwrap_or_else(|e| e.to_string());
            }
            rune::Key::Command('b' | 'B') => batch::split(s),
            rune::Key::Command('a' | 'A') => batch::select_placement(s, false),
            rune::Key::Command('t' | 'T') => batch::select_placement(s, true),
            rune::Key::Command('u' | 'U') => batch::gather(s),
            rune::Key::Command('r' | 'R') => length::strum_entry(s, tx),
            rune::Key::Command('i' | 'I') => {
                if !tx.key_repeat() {
                    length::invert_entry(s, tx);
                }
            }
            rune::Key::Command('h' | 'H') => length::accent_entry(s, tx),
            rune::Key::Command('g' | 'G') => length::onset_entry(s, tx),
            rune::Key::Command('m' | 'M') => length::move_entry(s, tx, false),
            rune::Key::Command('f' | 'F') => length::move_entry(s, tx, true),
            _ => return false,
        }
        tx.instant();
        return true;
    }
    // Reserve Alt only for octave transposition, not loop or navigation keys.
    if tx.text_focused()
        || mods.cmd
        || mods.ctrl
        || mods.logo
        || (mods.alt && !matches!(event.key, rune::Key::Up | rune::Key::Down))
    {
        return false;
    }
    if matches!(event.key, rune::Key::PageUp | rune::Key::PageDown) {
        adjust_pass(s, &event.key);
        tx.instant();
        return true;
    }
    if event.key == rune::Key::Enter {
        if let Some(source) = current(s) {
            let group = batch::indices(s, source);
            match s.song.ctl.note_span(source, &group) {
                Ok(span) => {
                    s.seek(span.ticks.start);
                    if s.notice.is_empty() {
                        s.notice = format!(
                            "Cued {}/{} notes · project ticks {}–{} · {} frames",
                            span.playing,
                            group.len(),
                            span.ticks.start,
                            span.ticks.end,
                            span.frames.end - span.frames.start
                        );
                    }
                }
                Err(err) => s.notice = err.to_string(),
            }
        }
        tx.instant();
        return true;
    }
    if event.key == rune::Key::Home {
        show_edge(s);
        tx.instant();
        return true;
    }
    if event.key == rune::Key::End {
        navigation::carry(s);
        tx.instant();
        return true;
    }
    if matches!(event.key, rune::Key::Left | rune::Key::Right)
        && batch::review(s, event.key == rune::Key::Right)
    {
        tx.instant();
        return true;
    }
    let interval = if mods.alt { 12 } else { 1 };
    let semitones = match event.key {
        rune::Key::Up => interval,
        rune::Key::Down => -interval,
        _ => return false,
    };
    let Some(clip) = current(s).cloned() else {
        return false;
    };
    let Some(index) = selected_note_index(s, &clip) else {
        return false;
    };
    tx.instant();
    if s.notes.drag.is_some() || s.notes.create.is_some() || s.notes.stroke.is_some() {
        s.notice = "Finish the note gesture first".into();
        return true;
    }
    if let Ok(grid) = Controller::midi_grid(&clip)
        && let Some(&note) = grid.notes.get(index)
    {
        let group = batch::indices(s, &clip);
        let delta = MidiTransform {
            semitones,
            ..Default::default()
        };
        let delta = match locked_delta(s, &clip, &group, delta) {
            Ok(delta) => delta,
            Err(reason) => {
                s.notice = format!("Scale lock · {reason}");
                return true;
            }
        };
        // Single-note edits keep the existing clamped/no-op preflight. A
        // multi-selection instead goes through the controller so an invalid
        // pitch nudge surfaces its exact atomic refusal instead of failing silently.
        if group.len() > 1
            || batch::enabled(&grid.notes, &group, &s.song.ctl.midi_window(&clip), delta)
        {
            apply_delta(s, &clip, index, note, grid.bars * BAR, delta);
        }
    }
    true
}

// The integrated live keybed owns K. P picks up the primary's performance
// settings without moving the step cursor or changing the selection.
fn pick_step(s: &mut Studio, tx: &mut Tx) -> bool {
    let Some(note) = current(s).and_then(|clip| {
        let index = selected_note_index(s, clip)?;
        Controller::midi_grid(clip).ok()?.notes.get(index).copied()
    }) else {
        return false;
    };
    let key = if s.notes.lock
        && let Some((key_root, mode)) = clip_key(s)
    {
        roll_scale::place(key_root, mode, note.key, true)
    } else {
        note.key
    };
    s.notes.step_key = Some(key);
    s.notes.step_octave = 0;
    s.notes.new_velocity = Some(note.velocity);
    reveal_stamp(s);
    s.notice = format!(
        "Step entry keeps {} · velocity {}",
        pitch(key),
        note.velocity
    );
    tx.instant();
    true
}

// WI-POINTERGATE-94. Prefer full length even when another, longer
// advance can produce the same release. Snap is independent of advance.
fn duration_pickup(written: i64) -> Option<(i64, Gate)> {
    for gate in [Gate::Full, Gate::ThreeQuarter, Gate::Half] {
        for (advance, _) in ADVANCES {
            if gate.ticks(advance) == Some(written) {
                return Some((advance, gate));
            }
        }
    }
    None
}

fn pick_duration(s: &mut Studio) {
    if s.notes.drag.is_some() || s.notes.create.is_some() || s.notes.stroke.is_some() {
        s.notice = "Finish the note gesture first".into();
        return;
    }
    let Some(clip) = current(s) else { return };
    let Some(index) = selected_note_index(s, clip) else {
        s.notice = "Select a note to pick up its duration".into();
        return;
    };
    let Ok(grid) = Controller::midi_grid(clip) else {
        return;
    };
    let Some(note) = grid.notes.get(index) else {
        return;
    };
    let written = note.duration;
    let Some((advance, gate)) = duration_pickup(written) else {
        s.notice = format!("No exact step for {written} ticks · advance and gate unchanged");
        return;
    };
    // A carry promises an immediately playable destination for every voice.
    // A local pickup can be made even at the end of a finished clip.
    if s.notes.carried.is_some_and(|(id, _, _)| id == clip.id())
        && let Err(reason) =
            navigation::stamp_ready(s, clip, &grid, step_tick(s, clip), written, &step_tones(s))
    {
        s.notice = reason.into();
        return;
    }
    s.notes.step_duration = Some(advance);
    s.notes.gate = gate;
    let (n, d) = gate.fraction();
    s.notice = format!("Written {written} ticks · advance {advance} · gate {n}/{d}");
}

// O picks up only the onset. P already owns pitch and velocity here.
fn pick_onset(s: &mut Studio, tx: &mut Tx) -> bool {
    let Some(clip) = current(s).cloned() else {
        return false;
    };
    let Some(i) = selected_note_index(s, &clip) else {
        return false;
    };
    let Ok(grid) = Controller::midi_grid(&clip) else {
        return false;
    };
    let Some(n) = grid.notes.get(i) else {
        return false;
    };
    if !s.song.ctl.midi_window(&clip).contains(&n.start) {
        s.notice = "Attack outside playable ticks · step cursor unchanged".into();
    } else {
        position_step(s, &clip, &grid, n.start);
        s.notice = format!(
            "Step cursor at tick {} · pitch and velocity unchanged",
            n.start
        );
    }
    tx.instant();
    true
}

fn grid_key(s: &mut Studio, event: &rune::KeyEvent, tx: &mut rune::Tx) -> bool {
    if s.project_path.active() || tx.text_focused() {
        return false;
    }
    if note_shortcut(s, event, tx) {
        return true;
    }
    if event.mods.cmd || event.mods.alt || event.mods.ctrl || event.mods.logo || event.mods.shift {
        return false;
    }
    let target = match event.key {
        rune::Key::Left => ordered_note(s, false, false),
        rune::Key::Right => ordered_note(s, false, true),
        rune::Key::Down => ordered_note(s, true, false),
        rune::Key::Up => ordered_note(s, true, true),
        rune::Key::Home => edge_note(s, false),
        rune::Key::End => edge_note(s, true),
        rune::Key::Enter => return activate_note(s, tx),
        rune::Key::Text(ref key) if key == " " => return activate_note(s, tx),
        rune::Key::Text(ref key) if key == "p" => return pick_step(s, tx),
        rune::Key::Text(ref key) if key == "o" => return pick_onset(s, tx),
        rune::Key::Text(ref key) if key == "." => {
            if !tx.key_repeat() && !tx.text_focused() {
                length::staccato_entry(s, tx);
                tx.instant();
            }
            return true;
        }
        rune::Key::Text(ref key) if key == "x" => {
            if !tx.key_repeat() && !tx.text_focused() {
                length::retrograde_entry(s, tx);
                tx.instant();
            }
            return true;
        }
        rune::Key::Text(ref key)
            if cfg!(feature = "workspace-experimental") && (key == "v" || key == "m") =>
        {
            let mode = if key == "v" {
                expression::Mode::Scale
            } else {
                expression::Mode::Ramp
            };
            length::velocity_entry(s, tx, mode);
            tx.instant();
            return true;
        }
        rune::Key::Text(ref key) if key == "q" => {
            pick_duration(s);
            tx.instant();
            return true;
        }
        rune::Key::Text(ref key) if key == "l" => {
            loop_selection(s, false);
            tx.instant();
            return true;
        }
        rune::Key::Text(ref key) if key == "n" => {
            step_rest(s);
            tx.instant();
            return true;
        }
        rune::Key::Text(ref key) if key == "c" || key == "b" => {
            navigation::chain_rest(s, key == "c");
            tx.instant();
            return true;
        }
        // T plays a live key on the combined keyboard. I subdivides
        // the selected note; R keeps its phrase-repeat meaning.
        rune::Key::Text(ref key) if key == "r" || key == "i" => {
            length::pattern_entry(s, tx, key == "i");
            tx.instant();
            return true;
        }
        rune::Key::Text(ref key) if key == "g" => {
            progression::place(s);
            tx.instant();
            return true;
        }
        _ => return false,
    };
    target.is_some_and(|index| choose_note(s, tx, index))
}

fn pitch_class(key: u8) -> &'static str {
    let names = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    names[(key % 12) as usize]
}

fn pitch(key: u8) -> String {
    format!("{}{}", pitch_class(key), (key / 12) as i8 - 1)
}

fn selection_caption(note: &MidiNote, show_beat: bool) -> String {
    let values = format!("{} · Vel {}", pitch(note.key), note.velocity);
    if !show_beat {
        return values;
    }
    let bar = note.start / BAR + 1;
    let beat = note.start % BAR / (BAR / 4) + 1;
    let tick = note.start % (BAR / 4);
    if tick == 0 {
        format!("{values} · {bar}.{beat}")
    } else {
        format!("{values} · {bar}.{beat} +{tick}t")
    }
}

fn clip_key(s: &Studio) -> Option<(u8, Scale)> {
    let clip = current(s)?;
    let grid = Controller::midi_grid(clip).ok()?;
    Some((grid.root, grid.scale))
}

fn toggle_scale_fold(s: &mut Studio) {
    if s.notes.drag.is_some() || s.notes.create.is_some() || s.notes.stroke.is_some() {
        s.notice = "Finish the note gesture first".into();
        return;
    }
    s.notes.fold = !s.notes.fold;
    s.notice = match (s.notes.fold, clip_key(s)) {
        (true, Some((root, mode))) => {
            let mode = format!("{mode:?}");
            format!(
                "Fold to scale on · showing {} {mode} rows only",
                pitch_class(root)
            )
        }
        (false, _) => "Fold to scale off · all pitch rows visible".into(),
        _ => "Fold to scale on".into(),
    };
    if let Some(clip) = current(s).cloned()
        && let Ok(grid) = Controller::midi_grid(&clip)
    {
        let vp = viewport(s, &clip, &grid);
        s.notes.window = Some(vp);
    }
}

fn toggle_scale_lock(s: &mut Studio) {
    if s.notes.drag.is_some() || s.notes.create.is_some() || s.notes.stroke.is_some() {
        s.notice = "Finish the note gesture first".into();
        return;
    }
    s.notes.lock = !s.notes.lock;
    s.notice = match (s.notes.lock, clip_key(s)) {
        (true, Some((root, mode))) => {
            let mode = format!("{mode:?}");
            format!(
                "Scale lock on · {} {mode} · drawn, moved and entered notes snap to the key",
                pitch_class(root)
            )
        }
        (false, _) => "Scale lock off · all pitches editable".into(),
        _ => "Scale lock on".into(),
    };
}

fn cycle_key(s: &mut Studio, source: &Arc<Clip>, root: u8, scale: Scale, tonic: bool) {
    let next = if tonic {
        ((root + 1) % 12, scale)
    } else {
        (
            root,
            match scale {
                Scale::Chromatic => Scale::Major,
                Scale::Major => Scale::Minor,
                Scale::Minor => Scale::Dorian,
                Scale::Dorian => Scale::Pentatonic,
                Scale::Pentatonic => Scale::Chromatic,
            },
        )
    };
    batch::edit_selection(s, source, |ctl, _| ctl.set_midi_key(source, next.0, next.1));
}

// ---------- Toolbar composite ----------
//
// Every toolbar control of the editor is a roving item of the `notes-toolbar`
// composite: never an independent keyboard stop, always present by name in the
// tree. The composite container is the single focus stop; it owns arrow keys
// (roving the virtual cursor) and Enter/Space activation. Pointer pressing an
// item also publishes its key as the cursor, so keyboard and pointer stay in
// sync. `toolbar_model` is the one ordered map shared by construction, the key
// handler and tests — spatial order, top row first, rows left to right.

const GRID_STEPS: [(i64, &str); 6] = [
    (960, "1/4"),
    (480, "1/8"),
    (320, "1/8T"),
    (240, "1/16"),
    (160, "1/16T"),
    (120, "1/32"),
];
const GRID_OPTIONS: &str = "notes-grid-options";
const BAR_OPTIONS: &str = "notes-bar-options";
const STEP_MODE: &str = "notes-step-mode";
const EDIT_MODE: &str = "notes-edit-mode";
// WI-STEPGRID-82. The advance is independent of the six Snap settings.
const ADVANCES: [(i64, &str); 10] = [
    (1440, "1/4D"),
    (960, "1/4"),
    (720, "1/8D"),
    (480, "1/8"),
    (360, "1/16D"),
    (320, "1/8T"),
    (240, "1/16"),
    (180, "1/32D"),
    (160, "1/16T"),
    (120, "1/32"),
];

fn adjacent_advance(current: i64, longer: bool) -> Option<i64> {
    let index = ADVANCES.iter().position(|&(ticks, _)| ticks == current)?;
    let next = if longer {
        index.checked_sub(1)?
    } else {
        index + 1
    };
    ADVANCES.get(next).map(|&(ticks, _)| ticks)
}

fn advance_label(advance: i64, length: Option<i64>) -> String {
    let name = ADVANCES
        .iter()
        .find(|&&(ticks, _)| ticks == advance)
        .map_or_else(|| advance.to_string(), |&(_, label)| label.to_owned());
    match length {
        Some(ticks) => format!("{name} · {ticks}t"),
        None => "Fractional".into(),
    }
}
const NEW_LENGTHS: [(&str, i64); 4] = [
    ("notes-new-bars-1", 1),
    ("notes-new-bars-4", 4),
    ("notes-new-bars-8", 8),
    ("notes-new-bars-16", 16),
];
const PATTERN_DELTAS: [i8; 3] = [0, -1, 1];
const VELOCITY_DELTAS: [i8; 4] = [-10, -1, 1, 10];
const SET_VELOCITY: &str = "notes-set-velocity";
const SHAPES: [(&str, expression::Mode); 2] = [
    ("notes-scale-velocity", expression::Mode::Scale),
    ("notes-ramp-velocity", expression::Mode::Ramp),
];
const SNAP_ACTIONS: [(&str, u8); 2] = [("notes-snap-50", 50), ("notes-snap-100", 100)];
/// (shift, resize, pitch) tuples mirroring the edit-row construction order.
const EDIT_ACTIONS: [(i64, i64, i8); 8] = [
    (-1, 0, 0),
    (1, 0, 0),
    (0, -1, 0),
    (0, 1, 0),
    (0, 0, -1),
    (0, 0, 1),
    (0, 0, -12),
    (0, 0, 12),
];

fn edit_delta((shift, resize, pitch): (i64, i64, i8), step: i64) -> MidiTransform {
    MidiTransform {
        ticks: shift * step,
        length: resize * step,
        semitones: pitch.into(),
        velocity: 0,
    }
}

// Keep the existing single-note edge clamping. A group uses the exact same
// delta on every note, so a short pickup cannot silently change the rhythm.
fn apply_delta(
    s: &mut Studio,
    source: &Arc<Clip>,
    i: usize,
    n: MidiNote,
    end: i64,
    delta: MidiTransform,
) {
    if s.notes.batch.multiple() && s.notes.batch.contains(selected_note_index(s, source), i) {
        let group = batch::indices(s, source);
        batch::transform(s, source, &group, i, delta);
        return;
    }
    edit(s, source, Some(i), |ctl| {
        if delta.velocity != 0 {
            let velocity = (i16::from(n.velocity) + delta.velocity).clamp(1, 127) as u8;
            ctl.set_note_velocity(source, i, velocity)
        } else if delta.length != 0 {
            ctl.resize_note(
                source,
                i,
                (n.duration + delta.length).clamp(1, end - n.start),
            )
        } else {
            let start = (n.start + delta.ticks).clamp(0, end - n.duration);
            let key = (i16::from(n.key) + delta.semitones).clamp(0, 127) as u8;
            ctl.move_note(source, i, start, key)
        }
    });
}

/// Resolve a selected pitch edit against the clip key before touching the
/// document. Locked single steps move by scale degree; every note in the
/// selection must share one semitone delta so the existing transaction stays
/// atomic. Off-scale material is refused rather than rewritten.
fn locked_delta(
    s: &Studio,
    source: &Arc<Clip>,
    group: &[usize],
    delta: MidiTransform,
) -> Result<MidiTransform, &'static str> {
    if !s.notes.lock || delta.semitones == 0 {
        return Ok(delta);
    }
    let grid = Controller::midi_grid(source).map_err(|_| "MIDI clip changed")?;
    let mut common: Option<i16> = None;
    for &index in group {
        let note = grid.notes.get(index).ok_or("Note not found")?;
        let target =
            roll_scale::transpose_locked(grid.root, grid.scale, note.key, delta.semitones)?;
        let step = i16::from(target) - i16::from(note.key);
        match common {
            None => common = Some(step),
            Some(previous) if previous == step => {}
            Some(_) => {
                return Err("selection spans different scale steps · edit one note at a time");
            }
        }
    }
    Ok(MidiTransform {
        semitones: common.unwrap_or(delta.semitones),
        ..delta
    })
}

fn apply_constrained_delta(
    s: &mut Studio,
    source: &Arc<Clip>,
    i: usize,
    n: MidiNote,
    end: i64,
    delta: MidiTransform,
) {
    let group =
        if s.notes.batch.multiple() && s.notes.batch.contains(selected_note_index(s, source), i) {
            batch::indices(s, source)
        } else {
            vec![i]
        };
    match locked_delta(s, source, &group, delta) {
        Ok(delta) => apply_delta(s, source, i, n, end, delta),
        Err(reason) => s.notice = format!("Scale lock · {reason}"),
    }
}

fn pattern_transpose(s: &mut Studio, source: &Arc<Clip>, delta: i8) {
    if delta != 0
        && s.notes.lock
        && let Ok(grid) = Controller::midi_grid(source)
        && let Err(reason) = roll_scale::pattern_transpose_ready(
            grid.root,
            grid.scale,
            grid.notes.iter().map(|note| note.key),
            delta,
        )
    {
        s.notice = format!("Scale lock · {reason}");
        return;
    }
    batch::edit_selection(s, source, |ctl, _| ctl.transpose_midi(source, delta));
}

/// The ordered `(key, enabled)` map of every toolbar control for the current
/// state, or an empty vector when no track is selected. Mirrors the
/// construction sites exactly; the consistency test enforces that. Groups the
/// compact tiers hide are absent here too, so keyboard navigation never roves
/// to an invisible control.
fn toolbar_model(s: &Studio) -> Vec<(String, bool)> {
    let tiers = s.notes.tiers.get();
    let mut items = Vec::new();
    let Some(track) = s.song.doc().tracks().get(s.track) else {
        return items;
    };
    if rizz_engine::freeze::is_frozen(track) {
        return items;
    }
    let pattern =
        current(s).and_then(|clip| Controller::midi_grid(clip).ok().map(|grid| (clip, grid)));
    if !tiers.slim {
        items.push(("notes-import".to_owned(), true));
        if let Some((_, grid)) = &pattern {
            items.push(("notes-export".to_owned(), !grid.notes.is_empty()));
        }
    }
    items.push(("notes-new".to_owned(), true));
    if s.notes.bars_open {
        items.extend(NEW_LENGTHS.map(|(key, _)| (key.to_owned(), true)));
    } else {
        items.push((BAR_OPTIONS.into(), true));
    }
    let Some((clip, grid)) = pattern else {
        return items;
    };
    if tiers.summary && edges(s, clip, &grid.notes).first.is_some() {
        items.push(("notes-edge".to_owned(), true));
    }
    for (key, forward) in [("notes-clip-prev", false), ("notes-clip-next", true)] {
        items.push((key.to_owned(), navigation::available(s, forward)));
    }
    let vp = viewport(s, clip, &grid);
    let rows = visible_rows(s);
    let fold = s.notes.fold;
    let down_low = roll_scale::scroll_low(grid.root, grid.scale, vp.low, rows, fold, -12);
    let up_low = roll_scale::scroll_low(grid.root, grid.scale, vp.low, rows, fold, 12);
    for (key, enabled) in [
        ("notes-prev-bar", vp.start() > 0),
        ("notes-next-bar", vp.bar < (grid.bars - vp.zoom).max(0)),
        ("notes-down", down_low != vp.low),
        ("notes-up", up_low != vp.low),
        ("notes-zoom-out", vp.zoom < 8 && vp.zoom < grid.bars),
        ("notes-zoom-in", vp.zoom > 1),
    ] {
        items.push((key.to_owned(), enabled));
    }
    if !tiers.slim {
        items.push((GRID_OPTIONS.into(), true));
        if s.notes.grid_open {
            for (step, _) in GRID_STEPS {
                items.push((format!("notes-grid-{step}"), true));
            }
        }
    }
    if tiers.note_controls.is_some() {
        for j in 0..2 {
            items.push((format!("notes-choose-{j}"), !grid.notes.is_empty()));
        }
    }
    if !tiers.narrow {
        for delta in PATTERN_DELTAS {
            items.push((format!("notes-pattern-{delta}"), !grid.notes.is_empty()));
        }
    }
    if tiers.pitch_controls.is_some() {
        let rows = visible_rows(s);
        items.push(("notes-pitch-out".to_owned(), rows < row_limit(tiers)));
        items.push(("notes-pitch-in".to_owned(), rows > 12));
    }
    if tiers.key_controls {
        items.push(("notes-scale".to_owned(), true));
        items.push(("notes-scale-root".to_owned(), true));
        if tiers.scale_lock {
            items.push(("notes-scale-lock".to_owned(), true));
        }
        if tiers.scale_fold {
            items.push(("notes-scale-fold".to_owned(), true));
        }
    }
    let selected = selected_note_index(s, clip);
    if tiers.shape && selected.is_some() && s.notes.batch.multiple() {
        items.extend(SHAPES.map(|(key, _)| (key.to_owned(), true)));
    }
    if selected.is_some() {
        items.extend(SNAP_ACTIONS.map(|(key, _)| (key.to_owned(), true)));
        #[cfg(feature = "workspace-experimental")]
        items.push((tools::BUTTON.into(), tools::ready(s)));
        if !tiers.velocity_entry {
            let ready = s.notes.drag.is_none()
                && s.notes.create.is_none()
                && s.notes.stroke.is_none()
                && s.song.ctl.ensure_midi_batch_ready().is_ok();
            items.push((SET_VELOCITY.into(), ready));
        }
    }
    #[cfg(feature = "workspace-experimental")]
    if !tiers.cramped {
        items.push((comparison::BUTTON.into(), true));
    }
    if tiers.can_step {
        items.push((STEP_MODE.into(), true));
    }
    if !tiers.cramped && (selected.is_some() || tiers.edits) {
        items.push((EDIT_MODE.into(), true));
    }
    if tiers.step {
        let key = step_root(s);
        let duration = s.notes.step_duration.unwrap_or(480);
        let tick = step_tick(s, clip);
        items.push(("notes-step-key-down".to_owned(), key > 0));
        items.push(("notes-step-key-up".to_owned(), key < 127));
        items.push((
            "notes-step-dur-down".to_owned(),
            adjacent_advance(duration, false).is_some(),
        ));
        items.push((
            "notes-step-dur-up".to_owned(),
            adjacent_advance(duration, true).is_some(),
        ));
        items.push((
            "notes-step-insert".to_owned(),
            s.notes.gate.ticks(duration).is_some_and(|length| {
                navigation::stamp_ready(s, clip, &grid, tick, length, &step_tones(s)).is_ok()
            }),
        ));
        items.push((
            "notes-step-back".to_owned(),
            tick > s.song.ctl.midi_window(clip).start,
        ));
        items.push(("notes-chord".to_owned(), true));
        if tiers.direct_step {
            items.extend(CHORD_OPTIONS.map(|(key, _)| (key.to_owned(), true)));
        }
        items.push(("notes-step-gate".to_owned(), true));
        if tiers.direct_step {
            items.extend(GATE_OPTIONS.map(|(key, _)| (key.to_owned(), true)));
        }
        if tiers.key_controls && s.notes.stamp != Stamp::Single {
            items.push(("notes-inversion".to_owned(), true));
        }
        if tiers.octave_controls {
            items.push(("notes-octave-down".into(), octave_target(s, -1).is_some()));
            items.push(("notes-octave-up".into(), octave_target(s, 1).is_some()));
            items.push((progression::BUTTON.to_owned(), progression::ready(s)));
        }
    }
    let velocity = s.notes.new_velocity.unwrap_or(96);
    if !tiers.cramped {
        for delta in VELOCITY_DELTAS {
            let v = velocity.saturating_add_signed(delta).clamp(1, 127);
            items.push((format!("notes-new-velocity-{delta}"), v != velocity));
        }
    }
    if tiers.edits
        && let Some(i) = selected
        && let Some(&n) = grid.notes.get(i)
    {
        let group = batch::indices(s, clip);
        let mut window = s.song.ctl.midi_window(clip);
        window.end = window.end.min(grid.bars * BAR);
        if !tiers.narrow {
            items.push(("notes-fine".to_owned(), true));
        }
        let step = if s.notes.fine { 1 } else { grid.step };
        if !tiers.slim {
            for (j, action) in EDIT_ACTIONS.into_iter().enumerate() {
                let delta = edit_delta(action, step);
                let end = grid.bars * BAR;
                let enabled = if group.len() == 1 && delta.length != 0 {
                    let duration = (n.duration + delta.length).clamp(1, end - n.start);
                    duration != n.duration && n.permits_timing(&window, n.start, duration)
                } else {
                    batch::enabled(&grid.notes, &group, &window, delta)
                };
                items.push((format!("notes-edit-{j}"), enabled));
            }
        }
        if tiers.length {
            let editable = grid.length_limit(&group, window.clone()).is_ok();
            items.push(("notes-length".to_owned(), editable));
            if tiers.staccato {
                items.push(("notes-staccato".to_owned(), editable));
            }
            if tiers.invert {
                let invert_ready = s.song.ctl.ensure_midi_batch_ready().is_ok()
                    && Controller::editable_midi_grid(track, clip).is_ok();
                items.push(("notes-invert".to_owned(), invert_ready));
            }
        }
        if tiers.selection_velocity() {
            for delta in VELOCITY_DELTAS {
                let change = MidiTransform {
                    velocity: delta.into(),
                    ..Default::default()
                };
                items.push((
                    format!("notes-velocity-{delta}"),
                    batch::enabled(&grid.notes, &group, &window, change),
                ));
            }
        }
    }
    if tiers.edits {
        items.push(("notes-remove".to_owned(), selected.is_some()));
    }
    items
}

/// Keep a visible cursor on the last step even at the end stop. Repeating
/// Enter there must never silently retarget the first action (Import).
fn toolbar_cursor_index(s: &Studio, items: &[(String, bool)]) -> Option<usize> {
    items
        .iter()
        .position(|(key, enabled)| {
            (*enabled
                || matches!(
                    key.as_str(),
                    "notes-step-insert"
                        | "notes-remove"
                        | "notes-octave-down"
                        | "notes-octave-up"
                        | "notes-step-key-down"
                        | "notes-step-key-up"
                        | "notes-step-back"
                        | "notes-step-dur-up"
                        | "notes-step-dur-down"
                        | "notes-clip-prev"
                        | "notes-clip-next"
                        | "notes-choose-0"
                        | "notes-choose-1"
                        | "notes-length"
                        | "notes-transforms"
                        | SET_VELOCITY
                        | "notes-staccato"
                        | "notes-progression"
                        | "notes-invert"
                ))
                && Some(key) == s.notes.toolbar_cursor.as_ref()
        })
        .or_else(|| items.iter().position(|(_, enabled)| *enabled))
}

/// Key handling of the `notes-toolbar` composite container: Left/Right rove
/// the virtual cursor circularly over enabled controls, Home/End jump to the
/// first/last, Enter or Space activates the cursor control. Modifier chords
/// fall through to shortcuts and focus traversal.
fn toolbar_key(s: &mut Studio, event: &rune::KeyEvent, tx: &mut Tx) -> bool {
    if s.project_path.active() || tx.text_focused() {
        return false;
    }
    if note_shortcut(s, event, tx) {
        return true;
    }
    if event.mods.cmd || event.mods.alt || event.mods.ctrl || event.mods.logo || event.mods.shift {
        return false;
    }
    let items = toolbar_model(s);
    // A resize or lost selection may retire a whole group between key
    // events. Never redirect its activation to the first enabled button.
    if let Some(old) = s.notes.toolbar_cursor.as_deref()
        && !items.iter().any(|(key, _)| key == old)
        && (event.key == rune::Key::Enter
            || matches!(&event.key, rune::Key::Text(key) if key == " "))
    {
        return true;
    }
    let Some(cursor) = toolbar_cursor_index(s, &items) else {
        return false;
    };
    let len = items.len();
    let step = |from: usize, forward: bool| -> usize {
        for offset in 1..=len {
            let next = if forward {
                (from + offset) % len
            } else {
                (from + len - offset % len) % len
            };
            if items[next].1 {
                return next;
            }
        }
        from
    };
    match event.key {
        rune::Key::Up if items.iter().any(|(id, on)| id == SET_VELOCITY && *on) => {
            s.notes.toolbar_cursor = Some(SET_VELOCITY.into());
            tx.focus("notes-toolbar", true);
            tx.instant();
            true
        }
        rune::Key::Down if items.iter().any(|(id, _)| id == "notes-clip-next") => {
            tx.focus("notes-grid", true);
            tx.instant();
            true
        }
        rune::Key::Left | rune::Key::Right => {
            let next = step(cursor, event.key == rune::Key::Right);
            s.notes.toolbar_cursor = Some(items[next].0.clone());
            tx.instant();
            true
        }
        rune::Key::Home => {
            if let Some(first) = items.iter().position(|(_, enabled)| *enabled) {
                s.notes.toolbar_cursor = Some(items[first].0.clone());
                tx.instant();
            }
            true
        }
        rune::Key::End => {
            if let Some(last) = items.iter().rposition(|(_, enabled)| *enabled) {
                s.notes.toolbar_cursor = Some(items[last].0.clone());
                tx.instant();
            }
            true
        }
        rune::Key::Enter => !items[cursor].1 || activate_toolbar(s, tx, &items[cursor].0),
        rune::Key::Text(ref key) if key == " " => {
            !items[cursor].1 || activate_toolbar(s, tx, &items[cursor].0)
        }
        _ => false,
    }
}

/// The one step-insert path shared by the strip button and keyboard
/// activation: write exactly the configured note at the cursor, advance by
/// its duration, and keep the cursor inside the viewport.
fn step_insert(s: &mut Studio) {
    let Some(source) = current(s).cloned() else {
        return;
    };
    let Ok(grid) = Controller::midi_grid(&source) else {
        return;
    };
    let tick = step_tick(s, &source);
    let tones = step_tones(s);
    let advance = s.notes.step_duration.unwrap_or(480);
    let Some(duration) = s.notes.gate.ticks(advance) else {
        s.notice = "Gate needs whole ticks · nothing written".into();
        return;
    };
    if let Err(reason) = navigation::stamp_ready(s, &source, &grid, tick, duration, &tones) {
        s.notice = reason.into();
        return;
    }
    let velocity = s.notes.new_velocity.unwrap_or(96);
    s.run(|ctl| ctl.insert_notes(&source, tick, &tones, duration, velocity));
    if !s.notice.is_empty() {
        return;
    }
    // Store the full advance even if the shortened last note ends at the
    // clip cut. Display and carry use the clamped playable position.
    position_step(s, &source, &grid, tick + advance);
}

// WI-REST-70: an advance without an attack. Like a gated last note,
// keep the full stride for Back but show only the playable distance.
fn step_rest(s: &mut Studio) {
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
    let end = s.song.ctl.midi_window(&source).end.min(grid.bars * BAR);
    let at = step_tick(s, &source);
    if at >= end {
        s.notice = "At clip end · Shift+End to continue".into();
        return;
    }
    let next = at + s.notes.step_duration.unwrap_or(480);
    position_step(s, &source, &grid, next);
    let rest = next.min(end) - at;
    s.notice = if next >= end {
        format!("Rest {rest} ticks · clip end · Shift+End to continue")
    } else {
        format!("Rest {rest} ticks · step at {next}")
    };
}

fn step_back(s: &mut Studio) {
    let Some(source) = current(s).cloned() else {
        return;
    };
    let Ok(grid) = Controller::midi_grid(&source) else {
        return;
    };
    let origin = s.song.ctl.midi_window(&source).start;
    let tick = step_tick(s, &source);
    if tick > origin {
        let duration = s.notes.step_duration.unwrap_or(480);
        let advanced = s
            .notes
            .step_cursor
            .filter(|&(id, at)| id == source.id() && at > tick && at - tick < duration)
            .map_or(tick, |(_, at)| at);
        position_step(s, &source, &grid, (advanced - duration).max(origin));
    }
}

fn position_step(
    s: &mut Studio,
    source: &Arc<Clip>,
    grid: &rizzdaw_rune::controller::Grid,
    cursor: i64,
) {
    s.notes.step_cursor = Some((source.id(), cursor));
    s.notes.carried = None;
    // Retain the raw advance for Back, but reveal only its audible position.
    let cursor = step_tick(s, source);
    let mut vp = viewport(s, source, grid);
    if !(vp.start()..vp.start() + vp.span()).contains(&cursor) {
        vp.bar = (cursor / BAR).clamp(0, (grid.bars - vp.zoom).max(0));
        vp.inset = 0;
        s.notes.window = Some(vp);
    }
}

/// Perform the cursor control's action, replicating its press behavior with
/// context re-derived from current state. Only called for enabled controls.
fn activate_toolbar(s: &mut Studio, tx: &mut Tx, key: &str) -> bool {
    if let Some(&(_, bars)) = NEW_LENGTHS.iter().find(|(id, _)| *id == key) {
        s.notes.new_bars = Some(bars);
        s.notes.bars_open = false;
        s.notes.toolbar_cursor = Some(BAR_OPTIONS.into());
        tx.instant();
        return true;
    }
    match key {
        BAR_OPTIONS => {
            s.notes.bars_open = true;
            s.notes.toolbar_cursor =
                Some(format!("notes-new-bars-{}", s.notes.new_bars.unwrap_or(1)));
            tx.instant();
            true
        }
        GRID_OPTIONS | EDIT_MODE | STEP_MODE => {
            if !tx.key_repeat()
                && s.notes.drag.is_none()
                && s.notes.create.is_none()
                && s.notes.stroke.is_none()
            {
                match key {
                    GRID_OPTIONS => s.notes.grid_open = !s.notes.grid_open,
                    EDIT_MODE => s.notes.edits_open = !s.notes.edits_open,
                    _ => s.notes.step_open = !s.notes.step_open,
                }
                tx.instant();
            }
            true
        }
        "notes-import" => {
            import(s, tx);
            true
        }
        "notes-export" => {
            export(s, tx);
            true
        }
        "notes-new" => {
            let Some(tid) = s.song.doc().tracks().get(s.track).map(|t| t.id()) else {
                return true;
            };
            let bars = s.notes.new_bars.unwrap_or(1);
            let mut added = None;
            s.run(|ctl| {
                added = Some(ctl.append_midi_bars(tid, bars)?);
                Ok(())
            });
            if let Some(id) = added
                && let Some(index) = s
                    .song
                    .doc()
                    .tracks()
                    .get(s.track)
                    .and_then(|t| t.clips().iter().position(|c| c.id() == id))
            {
                s.select_clip(s.track, index);
                batch::reset_clip(s);
                s.notes.new_bars = Some(bars);
                s.notes.toolbar_cursor = Some("notes-new".to_owned());
                tx.instant();
            }
            true
        }
        "notes-remove" => {
            let Some(source) = current(s).cloned() else {
                return true;
            };
            batch::remove(s, &source);
            true
        }
        "notes-fine" => {
            s.notes.fine = !s.notes.fine;
            tx.instant();
            true
        }
        "notes-step-key-down" | "notes-step-key-up" => {
            shift_semitone(s, key == "notes-step-key-up");
            tx.instant();
            true
        }
        "notes-octave-down" | "notes-octave-up" => {
            shift_octave(s, if key == "notes-octave-up" { 1 } else { -1 });
            tx.instant();
            true
        }
        "notes-step-dur-up" | "notes-step-dur-down" => {
            let duration = s.notes.step_duration.unwrap_or(480);
            if let Some(next) = adjacent_advance(duration, key == "notes-step-dur-up") {
                s.notes.step_duration = Some(next);
                tx.instant();
            }
            true
        }
        "notes-edge" => {
            show_edge(s);
            tx.instant();
            true
        }
        "notes-clip-prev" | "notes-clip-next" => {
            navigation::jump(s, key == "notes-clip-next");
            tx.instant();
            true
        }
        "notes-step-insert" => {
            step_insert(s);
            tx.instant();
            true
        }
        option if option.starts_with("notes-pick-") => {
            if let Some((_, stamp)) = CHORD_OPTIONS.into_iter().find(|(id, _)| *id == option) {
                set_stamp(s, stamp);
            } else if let Some((_, gate)) = GATE_OPTIONS.into_iter().find(|(id, _)| *id == option) {
                set_gate(s, gate);
            }
            tx.instant();
            true
        }
        "notes-chord" => {
            cycle_stamp(s);
            tx.instant();
            true
        }
        "notes-progression" => {
            progression::place(s);
            tx.instant();
            true
        }
        "notes-inversion" => {
            cycle_inversion(s);
            tx.instant();
            true
        }
        "notes-step-gate" => {
            cycle_gate(s);
            tx.instant();
            true
        }
        "notes-step-back" => {
            step_back(s);
            tx.instant();
            true
        }
        _ => activate_toolbar_parameterized(s, tx, key),
    }
}

fn activate_toolbar_parameterized(s: &mut Studio, tx: &mut Tx, key: &str) -> bool {
    if key == SET_VELOCITY {
        length::velocity_entry(s, tx, expression::Mode::Set);
        tx.instant();
        return true;
    }
    #[cfg(feature = "workspace-experimental")]
    if key == tools::BUTTON {
        tools::open(s, tx);
        return true;
    }
    #[cfg(feature = "workspace-experimental")]
    if key == comparison::BUTTON {
        length::comparison_entry(s, tx);
        return true;
    }
    if let Some((_, mode)) = SHAPES.into_iter().find(|(name, _)| *name == key) {
        length::velocity_entry(s, tx, mode);
        return true;
    }
    if key == "notes-length" {
        length::open(s, tx);
        return true;
    }
    if key == "notes-staccato" {
        length::staccato_entry(s, tx);
        tx.instant();
        return true;
    }
    if key == "notes-invert" {
        length::invert_entry(s, tx);
        tx.instant();
        return true;
    }
    let Some(clip) = current(s).cloned() else {
        return true;
    };
    let Ok(grid) = Controller::midi_grid(&clip) else {
        return true;
    };
    let selected = selected_note_index(s, &clip);
    if let Some((_, strength)) = SNAP_ACTIONS.iter().find(|(id, _)| *id == key) {
        batch::snap(s, &clip, *strength);
        return true;
    }
    if key == "notes-scale-lock" {
        toggle_scale_lock(s);
        return true;
    }
    if key == "notes-scale-fold" {
        toggle_scale_fold(s);
        return true;
    }
    if matches!(key, "notes-scale" | "notes-scale-root") {
        cycle_key(s, &clip, grid.root, grid.scale, key == "notes-scale-root");
        return true;
    }
    if let Some(rest) = key.strip_prefix("notes-grid-") {
        let Ok(step) = rest.parse::<i64>() else {
            return true;
        };
        batch::edit_selection(s, &clip, |ctl, _| ctl.set_midi_step(&clip, step));
        return true;
    }
    if let Some(rest) = key.strip_prefix("notes-pattern-") {
        let Ok(delta) = rest.parse::<i8>() else {
            return true;
        };
        let source = clip.clone();
        if delta == 0 {
            batch::edit_selection(s, &source, |ctl, _| ctl.quantize_midi(&source));
        } else {
            pattern_transpose(s, &source, delta);
        }
        return true;
    }
    if let Some(rest) = key.strip_prefix("notes-choose-") {
        let Ok(j) = rest.parse::<usize>() else {
            return true;
        };
        let nav = neighbors(
            grid.notes
                .iter()
                .enumerate()
                .map(|(i, n)| (n.start, n.key, i))
                .collect(),
            selected,
        );
        if let Some(Some((start, key, i))) = nav.get(j) {
            reveal_note(s, &clip, *start, *key);
            select(s, *i);
            tx.instant();
        }
        return true;
    }
    if let Some(rest) = key.strip_prefix("notes-new-velocity-") {
        let Ok(delta) = rest.parse::<i8>() else {
            return true;
        };
        let velocity = s.notes.new_velocity.unwrap_or(96);
        s.notes.new_velocity = Some(velocity.saturating_add_signed(delta).clamp(1, 127));
        tx.instant();
        return true;
    }
    if let Some(rest) = key.strip_prefix("notes-edit-") {
        let Ok(j) = rest.parse::<usize>() else {
            return true;
        };
        let Some(&action) = EDIT_ACTIONS.get(j) else {
            return true;
        };
        let Some(i) = selected else {
            return true;
        };
        let Some(&n) = grid.notes.get(i) else {
            return true;
        };
        let step = if s.notes.fine { 1 } else { grid.step };
        apply_constrained_delta(s, &clip, i, n, grid.bars * BAR, edit_delta(action, step));
        return true;
    }
    if let Some(rest) = key.strip_prefix("notes-velocity-") {
        let Ok(delta) = rest.parse::<i8>() else {
            return true;
        };
        let Some(i) = selected else {
            return true;
        };
        let Some(&n) = grid.notes.get(i) else {
            return true;
        };
        apply_delta(
            s,
            &clip,
            i,
            n,
            grid.bars * BAR,
            MidiTransform {
                velocity: delta.into(),
                ..Default::default()
            },
        );
        return true;
    }
    if scroll_viewport(s, key) {
        tx.instant();
    }
    true
}

/// Zoom in octave steps, keeping the pitch under the pointer (fraction
/// measured up from the bottom of the grid) in the same place.
fn zoom_pitch(
    s: &mut Studio,
    mut vp: Viewport,
    grid: &rizzdaw_rune::controller::Grid,
    steps: i32,
    anchor: f32,
) -> bool {
    let rows = visible_rows(s);
    let limit = row_limit(s.notes.tiers.get());
    let next = (i32::from(rows) - 12 * steps.clamp(-3, 3)).clamp(12, i32::from(limit)) as u8;
    if next == rows
        || s.notes.drag.is_some()
        || s.notes.create.is_some()
        || s.notes.stroke.is_some()
    {
        return false;
    }
    vp.low = roll_scale::zoom_low(
        grid.root,
        grid.scale,
        vp.low,
        rows,
        next,
        anchor,
        s.notes.fold,
    );
    s.notes.pitch_rows = Some(next);
    s.notes.window = Some(vp);
    true
}

/// Viewport navigation shared by pointer presses and the keyboard composite:
/// one bar or octave per step, zoom through the canonical powers of two.
/// Every move clamps against the real clip so a shrunken clip never strands
/// the view outside the music. Returns whether the viewport actually moved.
fn scroll_viewport(s: &mut Studio, key: &str) -> bool {
    let Some(clip) = current(s).cloned() else {
        return false;
    };
    let Ok(grid) = Controller::midi_grid(&clip) else {
        return false;
    };
    let vp = viewport(s, &clip, &grid);
    let fold = s.notes.fold;
    let rows = visible_rows(s);
    let mut next = vp;
    match key {
        "notes-prev-bar" => next.bar -= 1,
        "notes-next-bar" => next.bar += 1,
        "notes-down" => {
            next.low = roll_scale::scroll_low(grid.root, grid.scale, vp.low, rows, fold, -12);
        }
        "notes-up" => {
            next.low = roll_scale::scroll_low(grid.root, grid.scale, vp.low, rows, fold, 12);
        }
        "notes-pitch-in" | "notes-pitch-out" => {
            // With no pointer over the grid, keep the selected attack or
            // the first visible attack in view rather than zooming it away.
            let pitches = roll_scale::rows(grid.root, grid.scale, vp.low, rows, fold);
            let visible = |n: &MidiNote| {
                pitches.binary_search(&n.key).is_ok()
                    && (vp.start()..vp.start() + vp.span()).contains(&n.start)
            };
            let anchor = selected_note_index(s, &clip)
                .and_then(|i| grid.notes.get(i))
                .filter(|n| visible(n))
                .or_else(|| grid.notes.iter().find(|n| visible(n)))
                .map_or(0.5, |n| {
                    let row = pitches.binary_search(&n.key).unwrap_or(0) as f32;
                    (row + 0.5) / f32::from(rows)
                });
            let steps = if key == "notes-pitch-in" { 1 } else { -1 };
            let preserve = visible_group(s, &clip, &grid, vp);
            let moved = zoom_pitch(s, vp, &grid, steps, anchor);
            if moved && let Some(group) = preserve {
                reveal_group(s, &clip, &grid, &group);
            }
            return moved;
        }
        "notes-zoom-in" => {
            let i = ZOOMS.iter().position(|&z| z == vp.zoom).unwrap_or(2);
            next.zoom = ZOOMS[i.saturating_sub(1)];
        }
        "notes-zoom-out" => {
            let i = ZOOMS.iter().position(|&z| z == vp.zoom).unwrap_or(2);
            next.zoom = ZOOMS[(i + 1).min(3)];
        }
        _ => return false,
    }
    let preserve = if matches!(key, "notes-zoom-in" | "notes-zoom-out") {
        visible_group(s, &clip, &grid, vp)
    } else {
        None
    };
    let moved = apply_viewport(s, &clip, &grid, next);
    if moved && let Some(group) = preserve {
        reveal_group(s, &clip, &grid, &group);
    }
    moved
}

/// Scrolling changes only the visible slice. Selection and paste anchors
/// belong to the source clip, not its currently mounted cells.
fn apply_viewport(
    s: &mut Studio,
    clip: &Arc<Clip>,
    grid: &rizzdaw_rune::controller::Grid,
    next: Viewport,
) -> bool {
    let rows = visible_rows(s);
    let vp = viewport(s, clip, grid);
    let next = next.clamped_for(grid.bars, rows, grid.root, grid.scale, s.notes.fold);
    if next == vp {
        return false;
    }
    s.notes.window = Some(next);
    true
}

// Keep the Palette control's hit target and pressed state. Only the current
// value or a hidden-attack cue gets a separate filled face within a group.
fn grouped(control: El, p: &Palette, highlighted: bool) -> El {
    if highlighted {
        control
    } else {
        control
            .fill(rune::Color::TRANSPARENT)
            .border(0., rune::Color::TRANSPARENT)
            .hover_fill(p.accent.alpha(0.15))
    }
}

fn control_group(p: &Palette, x: f32, y: f32, width: f32) -> El {
    let u = p.scale;
    el().fill(p.panel)
        .radius(5. * u)
        .size(width * u, 28. * u)
        .absolute(x, y)
}

/// Wire one toolbar control as a roving item: never itself a keyboard stop,
/// publishes its key as the cursor when pressed, and carries the composite's
/// focus ring when it is the active descendant.
fn toolbar_wire(el: El, key: &str, active: bool, accent: rune::Color) -> El {
    // The bar chooser replaces itself; its handler sets the new cursor.
    let replaced = key == BAR_OPTIONS || key.starts_with("notes-new-bars-");
    let owned = key.to_owned();
    let mut el = el.focusable(false).chain_on_press(move |s: &mut Studio| {
        if !replaced {
            s.notes.toolbar_cursor = Some(owned.clone());
        }
    });
    if active {
        el = el.focus_ring_for("notes-toolbar", 2., 1., accent);
    }
    el
}

fn disclosure(
    p: &Palette,
    key: &'static str,
    face: &str,
    help: &str,
    width: f32,
    open: bool,
    cursor: Option<&str>,
) -> El {
    let control = p
        .control(key, face, width, open, |_| {})
        .label(format!(
            "{help}. {}",
            if open { "Expanded" } else { "Collapsed" }
        ))
        .help(help.to_owned())
        .focus_selected(open)
        .on_press(move |s: &mut Studio, tx: &mut Tx| {
            activate_toolbar(s, tx, key);
            tx.focus("notes-toolbar", false);
        });
    toolbar_wire(control, key, cursor == Some(key), p.accent)
}

/// The compact Compose cue uses the empty space above the piano keys.
/// An overview, frozen clip or native editor has no such reserved gutter.
#[cfg(feature = "workspace-experimental")]
pub(crate) fn has_beat_ruler(s: &Studio) -> bool {
    let Some(track) = s.song.doc().tracks().get(s.track) else {
        return false;
    };
    #[cfg(feature = "manifold-experimental")]
    if crate::typing::native_candidate(track) {
        return false;
    }
    s.song.ctl.extensions().newer_schema.is_none()
        && !rizz_engine::freeze::is_frozen(track)
        && current(s).is_some_and(|clip| Controller::editable_midi_grid(track, clip).is_ok())
}

pub fn view(s: &Studio, p: &Palette, w: f32, h: f32) -> El {
    #[cfg(feature = "manifold-experimental")]
    if let Some(part) = super::native_part::notes_view(s, None, p, w, h) {
        return part;
    }
    let u = p.scale;
    // The piano-roll cells form one composite keyboard stop. Toolbar actions
    // remain separate controls; note navigation lives on `notes-grid` below.
    let mut panel = el().key("notes-editor").size(w, h).fill(p.bg);
    let Some(track) = s.song.doc().tracks().get(s.track) else {
        return panel.child(
            p.label("Add a track to create MIDI", 15., 600., p.dim)
                .absolute(22., 24.),
        );
    };
    let tid = track.id();
    let roll = current(s).map(|clip| {
        let recipe = if s.song.ctl.extensions().newer_schema.is_some() {
            Err(anyhow::anyhow!("Newer project schema"))
        } else {
            Controller::editable_midi_grid(track, clip)
        };
        (clip, recipe)
    });
    if let Some((clip, Err(reason))) = &roll
        && let Some(stored) = Controller::midi_overview(clip)
    {
        return overview::view(p, w, h, stored, &reason.to_string());
    }
    let title = format!(
        "{:02}    {}    /    {}",
        s.track + 1,
        track.name(),
        current(s).map_or("No clip", |c| c.name())
    );
    // Reserve the selection area even before selection, so the title stays
    // put. In slim mode Snap sits directly beside the right-anchored append.
    let slim = w < 850. * u;
    let snap_x = w - if slim { 456. } else { 678. } * u;
    let shaped = roll
        .as_ref()
        .and_then(|(_, recipe)| length::velocity_preview(s, &recipe.as_ref().ok()?.notes));
    #[cfg(feature = "workspace-experimental")]
    let comparison = shaped.as_deref().and_then(|levels| {
        let grid = roll.as_ref()?.1.as_ref().ok()?;
        let model = length::scale_preview(s, &grid.notes, levels)?;
        length::scale_caption(&model)
    });
    #[cfg(not(feature = "workspace-experimental"))]
    let comparison: Option<(String, String)> = None;
    let repeat_field = length::field(s, p, length::Slot::Header);
    let velocity_field = length::field(s, p, length::Slot::Velocity);
    let repeating = repeat_field.is_some();
    // When editing a group, give the two shape actions first claim on the
    // title slot. The pinned entry replaces them; Snap never moves.
    let shape = cfg!(feature = "workspace-experimental")
        && !repeating
        && s.notes.batch.multiple()
        && current(s).is_some_and(|c| selected_note_index(s, c).is_some());
    let short_shape = snap_x < 248. * u;
    let shape_span = if !shape {
        0.
    } else if short_shape {
        84.
    } else {
        152.
    } * u;
    let header_slot = if repeating {
        174. * u
    } else {
        160. * u + shape_span
    };
    let summary_x = (w - 1036. * u).max(header_slot);
    // At intermediate widths the clip arrows and Snap fit, but showing
    // the selection summary as well would leave no room for the title.
    let preview = batch::preview_caption(s);
    let show_summary = preview.is_none() && !slim && snap_x - summary_x >= 168. * u;
    let title_end = if preview.is_some() {
        w - if slim { 300. } else { 500. } * u
    } else if show_summary {
        summary_x
    } else {
        snap_x
    };
    let cramped = h < 230. * u;
    let narrow = w < 1050. * u;
    let key_controls = w >= 1280. * u;
    let scale_lock = key_controls && w >= 1338. * u;
    let scale_fold = key_controls && w >= 1396. * u;
    let octave_controls = w >= 1420. * u;
    let can_step = !cramped && w >= 1024. * u;
    let step = can_step && s.notes.step_open;
    let edits = !cramped && s.notes.edits_open;
    let direct_step = step && w >= 1700. * u;
    let step_extra = if direct_step { 280. } else { 0. };
    let selection_x = if !step {
        if can_step { 204. } else { 108. }
    } else if octave_controls {
        // Clear the octave buttons (912..1004) and the progression button
        // (1012..1092) so the selected-note summary never paints beneath it.
        1100. + step_extra
    } else if key_controls && s.notes.stamp != Stamp::Single {
        916.
    } else {
        768.
    } * u;
    let summary_w = (w - 314. * u - selection_x).max(0.);
    let clip_nav = matches!(&roll, Some((_, Ok(_))));
    let (group, harmony) = match &roll {
        Some((clip, Ok(grid)))
            if cfg!(feature = "workspace-experimental") && s.notes.batch.multiple() =>
        {
            let group = batch::indices(s, clip);
            let reading = harmony::read(&grid.notes, &group);
            (group, reading)
        }
        _ => (Vec::new(), None),
    };
    // The step strip leaves almost no selection space at intermediate
    // widths. Use the passive title there; paste and typed previews win.
    let use_title = (cramped || summary_w < 160. * u) && shape && preview.is_none();
    let title_start = if clip_nav { 88. } else { 16. } * u;
    let title_width = (title_end - title_start - shape_span - 8. * u).max(0.);
    let hint_width = title_end - title_start - 92. * u;
    // In the short dock a group can have neither a step strip nor a
    // summary slot. Keep the count with its interval or chord in that case.
    let group_count = use_title && harmony.is_some() && !show_summary && title_width >= 80. * u;
    let headline = if let Some(text) = preview {
        p.label(text.clone(), 12., 650., p.accent)
            .key("notes-paste-preview")
            .truncate()
            .label(format!(
                "{text}. Shift Left or Right to review destinations. {title}"
            ))
    } else if use_title && let Some(reading) = &harmony {
        let detail = format!("{title}. {}", reading.detail);
        p.label(&reading.face, 12., 650., p.accent)
            .key("notes-harmony")
            .truncate()
            .label(detail.clone())
            .help(detail)
    } else if !show_summary && let Some((_, Ok(grid))) = &roll {
        let caption = format!("{} notes · {title}", grid.notes.len());
        p.label(&caption, 12., 650., p.ink)
            .key("notes-compact-count")
            .truncate_middle()
            .help_when_truncated(caption)
    } else {
        p.label(&title, 14., 650., p.ink)
            .key("notes-clip-title")
            .truncate_middle()
            .help_when_truncated(title)
    };
    let mount_title = |panel: El, stacked: bool| {
        if let Some(field) = repeat_field {
            let field = if let Some((_, detail)) = &comparison {
                field.label(detail.clone()).help(detail.clone())
            } else {
                field
            };
            return panel.child(field.absolute(title_start, 14. * u));
        }
        let end = if stacked { snap_x } else { title_end };
        let room = end - title_start - shape_span;
        if shape && room < 40. * u {
            panel
        } else {
            let y = if stacked || group_count { 5. } else { 16. };
            let x = title_start + shape_span;
            let panel = if group_count {
                panel.child(surface::selection_count(
                    p,
                    x,
                    title_width,
                    format!("{} selected", group.len()),
                ))
            } else {
                panel
            };
            panel.child(
                headline
                    .size((room - 8. * u).max(0.), 20. * u)
                    .absolute(x, y * u),
            )
        }
    };
    if rizz_engine::freeze::is_frozen(track) {
        return mount_title(panel, false).child(
            p.label(
                "Frozen track   /   Unfreeze before editing notes",
                14.,
                600.,
                p.dim,
            )
            .absolute(16. * u, 64. * u),
        );
    }
    // Progressive compact tiers, computed before the toolbar model so the
    // model, the key handler and construction always agree on what exists:
    // compressed chrome first, then the bottom control strip and velocity
    // lane yield their space to the rows. Every position derives from the
    // panel bounds, so nothing escapes the panel and the rows keep a
    // positive, usable height at any size.
    let compact = h < 340. * u;
    let opening = roll.as_ref().and_then(|(clip, recipe)| {
        OpeningPitch::for_roll(s, clip.id(), &recipe.as_ref().ok()?.notes)
    });
    // A short dock has no bottom strip or velocity lane. Budget four points
    // per key after the ruler and bottom margin, including both endpoints
    // of an octave. Keep the ordinary twelve-row view for empty rolls.
    let ruler_bottom = 102. * u;
    let short_bottom = h - 8. * u;
    let ruled_rows = ((short_bottom - ruler_bottom) / (4. * u)) as u8;
    let pitch_x = if slim {
        480.
    } else if narrow {
        860.
    } else {
        1060.
    } * u;
    let tiers = NotesTiers {
        summary: show_summary,
        shape,
        // Length spans 690..752; velocity starts at w-344, Remove at w-106.
        length: edits && (w >= 1100. * u || (narrow && w >= 860. * u)),
        // Reserve 84 points after Length and at least 102 for the release.
        staccato: edits && w >= 1360. * u,
        // Reserve 70 points after Staccato while keeping >= 102 for the release.
        invert: edits && w >= 1432. * u,
        cramped,
        narrow,
        slim,
        pitch_controls: (!cramped && w >= pitch_x + 124. * u).then_some(pitch_x),
        note_controls: if cramped {
            (w >= pitch_x + 124. * u).then_some(pitch_x)
        } else {
            (!slim && !s.notes.grid_open).then_some(614. * u)
        },
        velocity_entry: velocity_field.is_some(),
        // The combined pitch controls finish at 1168 logical points.
        key_controls,
        scale_lock,
        scale_fold,
        octave_controls,
        direct_step,
        can_step,
        step,
        edits,
        opening,
        rows: if cramped && opening.is_some() {
            // visible_rows applies the opening fit or the user's zoom within this limit.
            ruled_rows.clamp(12, 24)
        } else if cramped {
            12
        } else if compact {
            24
        } else {
            ROWS
        },
    };
    s.notes.tiers.set(tiers);
    // All toolbar controls are roving items of one composite keyboard stop.
    let items = toolbar_model(s);
    // At 1024 the inline title has only 64 points. Put passive information
    // below it inside the same 48-point band. A live edge action needs the
    // full button height, as do shape controls and pinned entry fields.
    let edge = items.iter().any(|(key, _)| key == "notes-edge");
    let stacked = clip_nav
        && show_summary
        && !edge
        && !shape
        && !repeating
        && summary_x - title_start < 232. * u;
    panel = mount_title(panel, stacked);
    let summary_x = if stacked { title_start } else { summary_x };
    let summary_y = if stacked { 25. } else { 17. } * u;
    let cursor_key = toolbar_cursor_index(s, &items).map(|i| items[i].0.clone());
    let mut toolbar = el()
        .key("notes-toolbar")
        .role("toolbar")
        .label("Note editor toolbar. Left and Right move between controls; Enter activates. Up jumps to selected velocity; Down returns to the roll. Shift Home reveals the first trimmed note.")
        .focusable(true)
        .on_key(toolbar_key)
        .size(w, h)
        .absolute(0., 0.);
    if let Some(key) = &cursor_key {
        toolbar = toolbar.active_descendant(key.clone());
    }
    // Every toolbar control is a tree child of the composite so assistive
    // technology sees the grouping. The container takes no pointer hits
    // itself, so its empty regions fall through to the grid below.
    if clip_nav {
        toolbar = toolbar.child(control_group(p, 8. * u, 10. * u, 68.));
        for (key, icon, label, x, forward) in [
            ("notes-clip-prev", "‹", "Previous editable clip", 8., false),
            ("notes-clip-next", "›", "Next editable clip", 44., true),
        ] {
            let enabled = items.iter().any(|(name, on)| name == key && *on);
            toolbar = toolbar.child(
                toolbar_wire(
                    grouped(
                        p.control(key, icon, 32., false, move |s| navigation::jump(s, forward)),
                        p,
                        false,
                    )
                    .label(label)
                    .disabled(!enabled),
                    key,
                    cursor_key.as_deref() == Some(key),
                    p.accent,
                )
                .absolute(x * u, 10. * u),
            );
        }
    }
    if !tiers.slim {
        toolbar = toolbar.child(
            toolbar_wire(
                grouped(p.control("notes-import", "Import", 60., false, |_| {}), p, false)
                    .label("Import .mid")
                    .help(format!(
                        "Append MIDI notes at project tempo (4/4), without snapping. Up to {} bars including rests and {} notes. File tempo and controllers are ignored.",
                        rizz_engine::music::MAX_PATTERN_BARS, rizz_engine::music::pattern::MAX_NOTES
                    ))
                    .on_press(import),
                "notes-import",
                cursor_key.as_deref() == Some("notes-import"),
                p.accent,
            )
            .absolute(w - 408. * u, 10. * u),
        );
    }
    toolbar = toolbar.child(
        toolbar_wire(
            p.control(
                "notes-new",
                "+ MIDI",
                if slim { 68. } else { 76. },
                false,
                |_| {},
            )
            .help("Append a MIDI clip at the track end using the selected bar count")
            .label(format!(
                "Append a {}-bar MIDI clip at the track end",
                s.notes.new_bars.unwrap_or(1)
            ))
            .on_press(move |s: &mut Studio, tx: &mut Tx| {
                if s.song
                    .doc()
                    .tracks()
                    .get(s.track)
                    .is_some_and(|t| t.id() == tid)
                {
                    activate_toolbar(s, tx, "notes-new");
                }
            }),
            "notes-new",
            cursor_key.as_deref() == Some("notes-new"),
            p.accent,
        )
        .absolute(w - if slim { 214. } else { 276. } * u, 10. * u),
    );
    if !s.notes.bars_open {
        let bars = s.notes.new_bars.unwrap_or(1);
        let unit = if bars == 1 { "bar" } else { "bars" };
        let face = format!("Length  {bars} {unit}  ›");
        let width = if slim { 124. } else { 178. };
        toolbar = toolbar.child(
            disclosure(
                p,
                BAR_OPTIONS,
                &face,
                &format!("New MIDI clip length: {bars} {unit}. Choose 1, 4, 8 or 16 bars"),
                width,
                false,
                cursor_key.as_deref(),
            )
            .absolute(w - (width + 16.) * u, 10. * u),
        );
    } else {
        if !slim {
            panel = panel.child(
                p.label("New bars", 11., 600., p.dim)
                    .key("notes-new-length")
                    .absolute(w - 194. * u, 17. * u),
            );
        }
        toolbar = toolbar.child(control_group(p, w - 140. * u, 10. * u, 124.));
        for (i, (key, bars)) in NEW_LENGTHS.into_iter().enumerate() {
            let active = s.notes.new_bars.unwrap_or(1) == bars;
            toolbar = toolbar.child(
                toolbar_wire(
                    grouped(p.control(key, &bars.to_string(), 28., active, |_| {}), p, active)
                        .help("Length for + MIDI at end only. Existing clips and imports keep their own length.")
                        .label(format!(
                            "New MIDI clip length: {bars} {}",
                            if bars == 1 { "bar" } else { "bars" }
                        ))
                        .focus_selected(active)
                        .on_press(move |s: &mut Studio, tx: &mut Tx| {
                            activate_toolbar(s, tx, key);
                        }),
                    key,
                    cursor_key.as_deref() == Some(key),
                    p.accent,
                )
                .absolute(w - (140. - i as f32 * 32.) * u, 10. * u),
            );
        }
    }
    let Some((clip, recipe)) = roll else {
        return panel.child(toolbar).child(
            p.label(
                "Choose a length in bars, then press + MIDI to append a clip",
                15.,
                600.,
                p.dim,
            )
            .absolute(16. * u, 64. * u),
        );
    };
    let grid = match recipe {
        Ok(grid) => grid,
        Err(e) => {
            return panel.child(toolbar).child(
                p.label(e.to_string(), 15., 600., p.dim)
                    .absolute(16. * u, 64. * u),
            );
        }
    };
    let id = clip.id();
    let vp = viewport(s, clip, &grid);
    let chord_lane = harmony::lane(&grid.notes);
    let chord_view = vp.start()..vp.start() + vp.zoom.min(grid.bars) * BAR;
    let chord_lane_visible = !compact
        && chord_lane
            .iter()
            .any(|entry| chord_view.contains(&entry.tick));
    let chord_height = if chord_lane_visible { 22. * u } else { 0. };
    let (bar, low, zoom) = (vp.bar, vp.low, vp.zoom);
    let root = grid.root;
    let mode = grid.scale;
    let fold = s.notes.fold;
    let rows = visible_rows(s);
    let map = roll_scale::Map::new(root, mode, vp.low, rows, fold);
    let pitches = map.pitches();
    let bottom_key = pitches.first().copied().unwrap_or(low);
    let top_key = pitches.last().copied().unwrap_or(bottom_key);
    let selected = selected_note_index(s, clip);
    let primary_note = selected.and_then(|i| grid.notes.get(i));
    // Keep the dock's beat readout in the header even with Step closed.
    let header_note = primary_note.filter(|_| {
        show_summary
            && !repeating
            && !s.notes.batch.multiple()
            && (cramped || (!step && !narrow) || summary_w < 104. * u)
    });
    let ghosts = if repeating {
        length::preview(s, &grid)
    } else {
        None
    };
    let mut preview_caption = ghosts
        .as_deref()
        .and_then(|notes| length::preview_caption(s, notes));
    if !tiers.slim {
        toolbar = toolbar.child(
            toolbar_wire(
                grouped(
                    p.control("notes-export", "Export", 60., false, |_| {}),
                    p,
                    false,
                )
                .label("Export .mid")
                .help("Export the full MIDI pattern to a new .mid file")
                .on_press(export)
                .disabled(grid.notes.is_empty()),
                "notes-export",
                cursor_key.as_deref() == Some("notes-export"),
                p.accent,
            )
            .absolute(w - 344. * u, 10. * u),
        );
    }
    if show_summary {
        let selection = if selected.is_some() {
            format!(" · {} selected", s.notes.batch.count())
        } else {
            String::new()
        };
        let right = if selected.is_some() {
            snap_x
        } else {
            w - 500. * u
        };
        let available = right - summary_x - 4. * u;
        let count = format!("{} notes{selection}", grid.notes.len());
        let edge_x = if edge && header_note.is_some() {
            (summary_x + 168. * u).min(right - 68. * u)
        } else {
            summary_x
        };
        if let Some(note) = header_note {
            // A trimmed clip keeps a separate, keyboard-reachable action
            // at the right edge, which can leave less than 164 points.
            let width = if edge {
                edge_x - summary_x - 4. * u
            } else {
                available
            };
            // In a two-line title the second line shares the pitch and
            // selection count. Keep both clear of the Snap controls.
            let beside = stacked && width < 300. * u;
            let face_w = if beside {
                (width - 90. * u).max(0.)
            } else {
                width
            };
            let mut face = selection_caption(note, face_w >= 164. * u);
            // Wrap the count before it can displace the exact beat offset.
            // Both lines fit above the navigation row, even with Edges.
            let count_below = !stacked && width < 300. * u;
            if beside {
                panel = panel.child(
                    surface::selection_count(
                        p,
                        summary_x + face_w + 4. * u,
                        86. * u,
                        format!("{}/{} selected", s.notes.batch.count(), grid.notes.len()),
                    )
                    .help(&count),
                );
            } else if count_below {
                let caption = if width >= 164. * u {
                    count.clone()
                } else {
                    format!("{} / {} selected", s.notes.batch.count(), grid.notes.len())
                };
                panel = panel.child(surface::selection_count(p, summary_x, width, caption));
            } else {
                face.push_str(&format!(" · {count}"));
            }
            panel = panel.child(
                p.label(face, 12., 650., p.accent)
                    .key("notes-selection-summary")
                    .help(format!(
                        "{count} · Tick {} · Length {}",
                        note.start, note.duration
                    ))
                    .size(face_w, 18. * u)
                    .truncate()
                    .absolute(summary_x, if count_below { 7. * u } else { summary_y }),
            );
        }
        if edge {
            let available = right - edge_x - 4. * u;
            let report = edges(s, clip, &grid.notes);
            let total = grid.notes.len();
            let played = total - report.hidden;
            let caption = if available >= 310. * u {
                format!(
                    "{played}/{total} play · {} hidden · {} shortened",
                    report.hidden, report.shortened
                )
            } else if available >= 164. * u {
                format!(
                    "{played}/{total} play · {} edges",
                    report.hidden + report.shortened
                )
            } else {
                "Edges".to_owned()
            };
            let source = Arc::downgrade(clip);
            let button = p.control("notes-edge", &caption, available / u, false, move |s| {
                if let Some(original) = source.upgrade()
                    && current(s).is_some_and(|c| Arc::ptr_eq(c, &original)) {
                    show_edge(s);
                }
            }).label(format!("{total} stored{selection}, {played} play, {} hidden, {} shortened. Shift Home reveals the first trim. {primary} Shift T selects trimmed notes, {primary} Shift A selects played notes.",report.hidden,report.shortened, primary = super::commands::PRIMARY));
            toolbar = toolbar.child(
                toolbar_wire(
                    button,
                    "notes-edge",
                    cursor_key.as_deref() == Some("notes-edge"),
                    p.accent,
                )
                .absolute(edge_x, 10. * u),
            );
        } else if hint_width < 90. * u
            && let Some((short, full)) = &comparison
        {
            panel = panel.child(
                p.label(short, 12., 600., p.accent)
                    .key("roll-shape-hint")
                    .label(full.clone())
                    .help(full.clone())
                    .size(available, 18. * u)
                    .truncate()
                    .absolute(summary_x, 17. * u),
            );
        } else if (w < 1400. * u || tiers.cramped)
            && let Some((short, full)) = preview_caption.take()
        {
            // At 1100 pt the lower strip has just 18 pt between step and
            // velocity controls. Use the passive count slot, never the edge action.
            panel = panel.child(
                p.label(short, 12., 600., p.accent)
                    .key("notes-preview-header")
                    .label(full.clone())
                    .help(full)
                    .size(available, 18. * u)
                    .truncate()
                    .absolute(summary_x, 17. * u),
            );
        } else if header_note.is_none() {
            let label = if available >= 330. * u {
                format!(
                    "{} · {count} · {} {} · {} ticks / step",
                    grid.tone,
                    grid.bars,
                    if grid.bars == 1 { "bar" } else { "bars" },
                    grid.step
                )
            } else if selected.is_some() && available < 210. * u {
                format!("{} / {} selected", s.notes.batch.count(), grid.notes.len())
            } else {
                count
            };
            panel = panel.child(
                p.label(label, 12., 600., p.dim)
                    .key("notes-clip-summary")
                    .size(available, 18. * u)
                    .truncate()
                    .absolute(summary_x, summary_y),
            );
        }
    }
    if let Some(primary) = selected {
        if shape {
            let revision = s.song.ctl.document_revision();
            for (j, (key, mode)) in SHAPES.into_iter().enumerate() {
                let source = clip.clone();
                let expected = group.clone();
                let (face, dx, width) = match (short_shape, j) {
                    (true, 0) => ("×%", 0., 32.),
                    (true, _) => ("Ramp", 36., 44.),
                    (false, 0) => ("Vel ×%", 0., 70.),
                    (false, _) => ("Vel ramp", 74., 74.),
                };
                let shortcut = if j == 0 { "V" } else { "M" };
                let help = format!("{} Grid: {shortcut}", mode.hint());
                let button = p
                    .control(key, face, width, false, |_| {})
                    .label(help.clone())
                    .help(help)
                    .on_press(move |s: &mut Studio, tx: &mut Tx| {
                        if s.song.ctl.document_revision() == revision
                            && current(s).is_some_and(|c| Arc::ptr_eq(c, &source))
                            && batch::indices(s, &source) == expected
                        {
                            length::velocity_entry(s, tx, mode);
                            tx.instant();
                        }
                    });
                toolbar = toolbar.child(
                    toolbar_wire(button, key, cursor_key.as_deref() == Some(key), p.accent)
                        .absolute(title_start + dx * u, 10. * u),
                );
            }
        }
        // The first pair always starts at the same position. Keep the
        // selection separate from the file and new-clip actions to its right.
        #[cfg(not(feature = "workspace-experimental"))]
        let widths = if slim { [72., 72.] } else { [82., 82.] };
        #[cfg(feature = "workspace-experimental")]
        let widths = if slim { [62., 42.] } else { [70., 46.] };
        let pair_width = widths[0] + 4. + widths[1];
        toolbar = toolbar.child(control_group(p, snap_x, 10. * u, pair_width));
        #[cfg(feature = "workspace-experimental")]
        {
            let button = tools::button(s, p, clip, primary);
            toolbar = toolbar.child(
                toolbar_wire(
                    button,
                    tools::BUTTON,
                    cursor_key.as_deref() == Some(tools::BUTTON),
                    p.accent,
                )
                .absolute(snap_x + (pair_width + 4.) * u, 10. * u),
            );
        }
        for (j, (key, strength)) in SNAP_ACTIONS.into_iter().enumerate() {
            let source = clip.clone();
            let face = if cfg!(feature = "workspace-experimental") && j == 1 {
                format!("{strength}%")
            } else {
                format!("Snap {strength}%")
            };
            toolbar = toolbar.child(
                toolbar_wire(
                    grouped(
                        p.control(key, &face, widths[j], false, move |s| {
                            if selected_note_index(s, &source) == Some(primary) {
                                batch::snap(s, &source, strength);
                            }
                        }),
                        p,
                        false,
                    )
                    .label(format!(
                        "Snap selected notes {strength}% toward the nearest grid step"
                    ))
                    .help(format!("Snap selected notes {strength}% toward the grid")),
                    key,
                    cursor_key.as_deref() == Some(key),
                    p.accent,
                )
                .absolute(snap_x + j as f32 * (widths[0] + 4.) * u, 10. * u),
            );
        }
        let x = w - if slim { 292. } else { 500. } * u;
        let width = if slim { 72. } else { 84. };
        if let Some(field) = velocity_field {
            panel = panel
                .child(
                    p.label("Vel", 12., 650., p.accent)
                        .absolute(x + 3. * u, 17. * u),
                )
                .child(field.absolute(x + (width - 44.) * u, 13. * u));
        } else {
            let source = clip.clone();
            let expected = batch::indices(s, clip);
            let revision = s.song.ctl.document_revision();
            let value = expression::uniform(&grid.notes, &expected)
                .map_or_else(|| "mixed".into(), |v| v.to_string());
            let enabled = items.iter().any(|(key, on)| key == SET_VELOCITY && *on);
            let button = p
                .control(SET_VELOCITY, &format!("Vel {value}"), width, false, |_| {})
                .label(format!("Set velocity, currently {value}, {} selected", expected.len()))
                .help("Type velocity 1–127 for the selection. Toolbar: Up then Enter. Enter applies, Escape cancels.")
                .fill(p.accent.alpha(0.13))
                .border(1., p.accent.alpha(0.5))
                .disabled(!enabled)
                .on_press(move |s: &mut Studio, tx: &mut Tx| {
                    if enabled
                        && s.song.ctl.document_revision() == revision
                        && current(s).is_some_and(|c| Arc::ptr_eq(c, &source))
                        && selected_note_index(s, &source) == Some(primary)
                        && batch::indices(s, &source) == expected
                    {
                        activate_toolbar(s, tx, SET_VELOCITY);
                    }
                });
            toolbar = toolbar.child(
                toolbar_wire(
                    button,
                    SET_VELOCITY,
                    cursor_key.as_deref() == Some(SET_VELOCITY),
                    p.accent,
                )
                .absolute(x, 10. * u),
            );
        }
    } else if !slim {
        let hint = if grid.notes.is_empty() {
            "Click to draw"
        } else {
            "Select to edit"
        };
        panel = panel.child(
            p.label(hint, 12., 600., p.dim)
                .key("notes-edit-hint")
                .help("Click an attack or use the arrow keys to select a note. Shift-click to add notes.")
                .size(84. * u, 18. * u)
                .absolute(w - 500. * u, 17. * u)
        );
    }
    // Viewport navigation: scrolling moves one bar or octave per press and
    // zoom steps the visible bar count through the canonical powers of two.
    // Pointer presses run the same scroll_viewport path as the keyboard
    // composite, so both inputs always agree on what is enabled.
    // Count attacks, not sustain cells. Route out-of-time notes to the bar
    // controls first, so the octave cues describe just these visible bars.
    let (mut earlier, mut later, mut below, mut above) = (0, 0, 0, 0);
    for n in &grid.notes {
        if n.start < vp.start() {
            earlier += 1;
        } else if n.start >= vp.start() + vp.span() {
            later += 1;
        } else if n.key < bottom_key {
            below += 1;
        } else if n.key > top_key || pitches.binary_search(&n.key).is_err() {
            above += 1;
        }
    }
    let down_low = roll_scale::scroll_low(root, mode, vp.low, rows, fold, -12);
    let up_low = roll_scale::scroll_low(root, mode, vp.low, rows, fold, 12);
    toolbar = toolbar
        .child(control_group(p, 16. * u, 48. * u, 184.))
        .child(control_group(p, 206. * u, 48. * u, 188.))
        .child(control_group(p, 400. * u, 48. * u, 68.));
    for (key, name, width, x, enabled, count, direction) in [
        (
            "notes-prev-bar",
            "‹ Bar",
            58.,
            16.,
            vp.start() > 0,
            earlier,
            "earlier",
        ),
        (
            "notes-next-bar",
            "Bar ›",
            58.,
            142.,
            vp.bar < (grid.bars - vp.zoom).max(0),
            later,
            "later",
        ),
        (
            "notes-down",
            "↓ Oct",
            58.,
            206.,
            down_low != vp.low,
            below,
            "below",
        ),
        (
            "notes-up",
            "↑ Oct",
            58.,
            336.,
            up_low != vp.low,
            above,
            "above",
        ),
        (
            "notes-zoom-out",
            "−",
            32.,
            400.,
            vp.zoom < 8 && vp.zoom < grid.bars,
            0,
            "",
        ),
        ("notes-zoom-in", "+", 32., 436., vp.zoom > 1, 0, ""),
    ] {
        let caption = match count {
            0 => name.to_owned(),
            1..=99 => format!("{name} {count}"),
            _ => format!("{name} 99+"),
        };
        toolbar = toolbar.child(
            toolbar_wire(
                grouped(
                    p.control(key, &caption, width, count > 0, move |s| {
                        if enabled {
                            scroll_viewport(s, key);
                        }
                    }),
                    p,
                    count > 0,
                )
                .label(match key {
                    "notes-zoom-out" => "Zoom out: show more bars".to_owned(),
                    "notes-zoom-in" => "Zoom in: show fewer bars".to_owned(),
                    _ => format!("{name}: {count} hidden note attacks {direction}"),
                })
                .disabled(!enabled),
                key,
                cursor_key.as_deref() == Some(key),
                p.accent,
            )
            .absolute(x * u, 48. * u),
        );
    }
    let last_bar = (bar + zoom + i64::from(vp.inset > 0)).min(grid.bars);
    let time_scale = format!(
        "Viewing source bars {}–{} of {} · 4/4 at {} BPM · {} ticks per beat",
        bar + 1,
        last_bar,
        grid.bars,
        s.song.doc().tempo().get(),
        BAR / 4
    );
    panel = panel
        .child(
            p.label(
                format!("{}–{last_bar}/{}", bar + 1, grid.bars),
                11.,
                650.,
                p.accent,
            )
            .key("notes-bar-range")
            .label(time_scale.clone())
            .help(time_scale)
            .absolute(78. * u, 55. * u),
        )
        .child(
            p.label(
                format!("{}–{}", pitch(bottom_key), pitch(top_key)),
                12.,
                600.,
                p.dim,
            )
            .key("notes-pitch-range")
            .absolute(270. * u, 55. * u),
        );

    if !tiers.slim {
        let open = s.notes.grid_open;
        let division = GRID_STEPS
            .iter()
            .find(|(step, _)| *step == grid.step)
            .map_or_else(|| format!("{}t", grid.step), |(_, name)| name.to_string());
        let face = if open {
            "Grid ‹".into()
        } else {
            format!("Grid  {division}  ›")
        };
        toolbar = toolbar.child(
            disclosure(
                p,
                GRID_OPTIONS,
                &face,
                &format!(
                    "Grid {division}. Choose straight or triplet divisions without moving notes"
                ),
                if open { 56. } else { 116. },
                open,
                cursor_key.as_deref(),
            )
            .absolute(480. * u, 48. * u),
        );
    }
    if !tiers.slim && s.notes.grid_open {
        toolbar = toolbar.child(control_group(p, 542. * u, 48. * u, 308.));
        for (j, (step, name)) in GRID_STEPS.into_iter().enumerate() {
            let source = clip.clone();
            let key = format!("notes-grid-{step}");
            toolbar = toolbar.child(
                toolbar_wire(
                    grouped(p.control(&key, name, 48., grid.step == step, move |s| {
                        batch::edit_selection(s, &source, |ctl, _| {
                            ctl.set_midi_step(&source, step)
                        });
                    }), p, grid.step == step)
                    .focus_selected(grid.step == step)
                    .label(format!("Grid {name}, {step} ticks"))
                    .help("Set the editing grid. Notes keep their timing until you use Snap or Quantize all."),
                    &key,
                    cursor_key.as_deref() == Some(key.as_str()),
                    p.accent,
                )
                .absolute((542. + j as f32 * 52.) * u, 48. * u),
            );
        }
    }
    if !tiers.narrow {
        toolbar = toolbar.child(control_group(p, 854. * u, 48. * u, 194.));
        for (name, delta, x, width) in [
            ("Quantize all", 0, 854., 86.),
            ("All −1", -1, 944., 50.),
            ("All +1", 1, 998., 50.),
        ] {
            let source = clip.clone();
            let key = format!("notes-pattern-{delta}");
            let control = p.control(&key, name, width, false, move |s| {
                if delta == 0 {
                    batch::edit_selection(s, &source, |ctl, _| ctl.quantize_midi(&source));
                } else {
                    pattern_transpose(s, &source, delta);
                }
            });
            let hint = if delta == 0 {
                "Quantize all fully playable attacks to the nearest grid line that fits their duration".to_owned()
            } else {
                format!("Transpose all notes {delta:+} semitone")
            };
            toolbar = toolbar.child(
                toolbar_wire(
                    grouped(control, p, false)
                        .label(hint.clone())
                        .help(hint)
                        .disabled(grid.notes.is_empty()),
                    &key,
                    cursor_key.as_deref() == Some(key.as_str()),
                    p.accent,
                )
                .absolute(x * u, 48. * u),
            );
        }
    }

    if let Some(x) = tiers.pitch_controls {
        toolbar = toolbar.child(control_group(p, x, 48. * u, 108.));
        for (key, name, dx, enabled, hint) in [
            (
                "notes-pitch-out",
                "Keys −",
                0.,
                rows < row_limit(tiers),
                "Show more pitches",
            ),
            (
                "notes-pitch-in",
                "Keys +",
                56.,
                rows > 12,
                "Make pitch rows taller",
            ),
        ] {
            let button = p
                .control(key, name, 52., false, move |s| {
                    if enabled {
                        scroll_viewport(s, key);
                    }
                })
                .label(format!("{hint} · Alt+wheel"))
                .disabled(!enabled);
            toolbar = toolbar.child(
                toolbar_wire(
                    rizzdaw_rune::design::tooltip_keys(
                        grouped(button, p, false),
                        hint,
                        ["Alt", "Wheel"],
                    ),
                    key,
                    cursor_key.as_deref() == Some(key),
                    p.accent,
                )
                .absolute(x + dx * u, 48. * u),
            );
        }
    }

    if tiers.key_controls {
        let (root, scale) = (grid.root, grid.scale);
        let width = if tiers.scale_fold {
            210.
        } else if tiers.scale_lock {
            152.
        } else {
            94.
        };
        toolbar = toolbar.child(control_group(p, 1176. * u, 48. * u, width));
        let face = match scale {
            Scale::Chromatic => "Key off",
            Scale::Major => "Maj",
            Scale::Minor => "Min",
            Scale::Dorian => "Dor",
            Scale::Pentatonic => "Pent",
        };
        for (key, name, x, width, tonic) in [
            ("notes-scale", face, 1176., 54., false),
            ("notes-scale-root", pitch_class(root), 1234., 36., true),
        ] {
            let source = clip.clone();
            let control = p
                .control(key, name, width, false, move |s| {
                    cycle_key(s, &source, root, scale, tonic);
                })
                .label(if tonic {
                    format!("Key center {} · advance one semitone", pitch_class(root))
                } else {
                    format!("Scale {scale:?} · cycle highlights, keep all pitches editable")
                });
            toolbar = toolbar.child(
                toolbar_wire(
                    grouped(control, p, false),
                    key,
                    cursor_key.as_deref() == Some(key),
                    p.accent,
                )
                .absolute(x * u, 48. * u),
            );
        }
        if tiers.scale_lock {
            let locked = s.notes.lock;
            let root_name = pitch_class(root);
            let mode = format!("{scale:?}");
            let help = if locked {
                format!(
                    "Scale lock on · {root_name} {mode} · drawn, moved and entered notes snap to the key"
                )
            } else {
                format!("Lock to scale · snap drawn, moved and entered notes to {root_name} {mode}")
            };
            let control = p
                .control(
                    "notes-scale-lock",
                    if locked { "Locked" } else { "Lock" },
                    54.,
                    locked,
                    toggle_scale_lock,
                )
                .label(help.clone())
                .help(help);
            toolbar = toolbar.child(
                toolbar_wire(
                    grouped(control, p, locked),
                    "notes-scale-lock",
                    cursor_key.as_deref() == Some("notes-scale-lock"),
                    p.accent,
                )
                .absolute(1274. * u, 48. * u),
            );
        }
        if tiers.scale_fold {
            let folded = s.notes.fold;
            let root_name = pitch_class(root);
            let mode = format!("{scale:?}");
            let help = if folded {
                format!("Fold to scale on · showing only {root_name} {mode} rows")
            } else {
                format!("Fold to scale · hide rows outside {root_name} {mode}")
            };
            let control = p
                .control(
                    "notes-scale-fold",
                    if folded { "Folded" } else { "Fold" },
                    54.,
                    folded,
                    toggle_scale_fold,
                )
                .label(help.clone())
                .help(help);
            toolbar = toolbar.child(
                toolbar_wire(
                    grouped(control, p, folded),
                    "notes-scale-fold",
                    cursor_key.as_deref() == Some("notes-scale-fold"),
                    p.accent,
                )
                .absolute(1332. * u, 48. * u),
            );
        }
    }

    // The viewport shows `zoom` bars of `cols` columns each and the visible
    // pitch rows; every position below derives from that visible slice
    // while note identity stays in absolute ticks and keys, so scrolling and
    // zooming never rewrite the music.
    let cols = BAR / grid.step;
    let vis_cols = cols * zoom.min(grid.bars);
    let mut playable = s.song.ctl.midi_window(clip);
    playable.end = playable.end.min(grid.bars * BAR);
    // The nav ends at 76. Only give up the ruler below one usable octave.
    // Work up from the strip's upper row, dropping the lane before the
    // grid would fall below 2pt per key.
    let show_ruler = !cramped || ruled_rows >= 12;
    let base_top = if show_ruler { ruler_bottom } else { 80. * u };
    let top = base_top + chord_height;
    // Expand above the stationary footer. A second click on Edit notes
    // closes it instead of hitting a newly mounted nudge button.
    let strip_top = h - if compact { 38. } else { 43. } * u;
    let controls_top = if edits {
        strip_top - 36. * u
    } else {
        strip_top
    };
    let lane_h = if cfg!(feature = "workspace-experimental") {
        // Keep the brush at the 260pt split minimum, then give it a
        // proportional share without taking the last two points per key.
        let available = controls_top - top - (6. + 2. * f32::from(rows)) * u;
        (h * 0.14).min(available).clamp(30. * u, 80. * u)
    } else if compact {
        30. * u
    } else {
        46. * u
    };
    let lane_y = controls_top - 4. * u - lane_h;
    let lane_visible = !cramped && lane_y - 2. * u - top >= f32::from(rows) * 2. * u;
    let grid_bottom = if cramped {
        short_bottom
    } else if lane_visible {
        lane_y - 2. * u
    } else {
        controls_top - 2. * u
    };
    let row_h = ((grid_bottom - top) / f32::from(rows)).max(2. * u);
    let cell_w = (w - 84. * u) / vis_cols as f32;
    // Dense zoom and compact rows still need positive hit and paint areas.
    let cell_width = cell_w - (cell_w * 0.25).min(2.);
    let cell_height = row_h - (row_h * 0.25).min(2.);
    let left = 68. * u;
    // The last painted tick may occupy the final column's cell gutter.
    let roll_width = cell_w * vis_cols as f32;
    let mut hits = vec![None; rows as usize * vis_cols as usize];
    let mut tails = vec![false; hits.len()];
    let mut attacks = Vec::new();
    let base = vp.start();
    let span = vis_cols * grid.step;
    if chord_lane_visible {
        let visible: Vec<_> = chord_lane
            .iter()
            .filter(|entry| (base..base + span).contains(&entry.tick))
            .collect();
        if !visible.is_empty() {
            let caption = visible
                .iter()
                .map(|entry| entry.caption())
                .collect::<Vec<_>>()
                .join(" · ");
            let detail = visible
                .iter()
                .map(|entry| format!("{} · {}", entry.caption(), entry.detail))
                .collect::<Vec<_>>()
                .join("; ");
            panel = panel.child(
                p.label(&caption, 12., 600., p.accent)
                    .key("notes-chord-lane")
                    .label(format!("Chord lane: {detail}"))
                    .help(format!("Committed MIDI chord lane: {detail}"))
                    .size(roll_width, 18. * u)
                    .truncate()
                    .absolute(left, top - 41. * u),
            );
        }
    }
    let stroke = s
        .notes
        .stroke
        .as_ref()
        .filter(|v| v.matches(clip, (base, low, zoom)) && v.values.len() == vis_cols as usize);
    let at_clip_end = playable.end <= base + span;
    let sounded = s
        .song
        .ctl
        .midi_placement(clip)
        .and_then(|p| p.visible_source_ticks(base..base + span));
    let velocity = s.notes.new_velocity.unwrap_or(96);
    let insertion = s
        .notes
        .batch
        .insertion(clip, s.song.ctl.document_revision());
    if hint_width >= 90. * u
        && let Some(hint) = length::velocity_hint(s, shaped.as_deref())
    {
        let hint = if let Some((short, full)) = comparison {
            let caption = if hint_width >= 290. * u {
                format!("{short} · {hint}")
            } else {
                short
            };
            p.label(caption, 12., 600., p.accent)
                .label(full.clone())
                .help(full)
        } else {
            p.label(hint, 12., 600., p.accent)
        };
        panel = panel.child(
            hint.key("roll-shape-hint")
                .size(hint_width, 18. * u)
                .truncate()
                .absolute(title_start + 86. * u, 16. * u),
        );
    }
    let level = |i: usize| shaped.as_ref().map_or(grid.notes[i].velocity, |v| v[i]);
    let mut preview_cells = vec![false; hits.len()];
    if let Some(drag) = s
        .notes
        .drag
        .as_ref()
        .filter(|drag| drag.source.upgrade().is_some_and(|c| Arc::ptr_eq(&c, clip)))
        .filter(|drag| batch::enabled(&grid.notes, &drag.group, &playable, drag.delta))
    {
        // Intersect each moved sustain with this window before converting
        // to cell indices, including attacks outside the original viewport.
        for &i in &drag.group {
            let n = grid.notes[i];
            let key = i16::from(n.key) + drag.delta.semitones;
            let Ok(key) = u8::try_from(key) else {
                continue;
            };
            let Ok(row) = pitches.binary_search(&key) else {
                continue;
            };
            let start = n.start + drag.delta.ticks - base;
            let end = (start + n.duration + drag.delta.length).min(span);
            let start = start.max(0);
            if end <= start {
                continue;
            }
            let offset = row as i64 * vis_cols;
            let from = offset + start / grid.step;
            let to = offset + (end - 1) / grid.step;
            preview_cells[from as usize..=to as usize].fill(true);
        }
    }
    let create = s
        .notes
        .create
        .as_ref()
        .filter(|c| c.matches(clip, (base, zoom)));
    // The cells remain generous hit targets. Only the projected endpoints
    // below paint notes, including intra-cell repeats and clipped holds.
    let mut bars = Vec::new();
    let mut selected_keys = [false; 128];
    // Give the selection room for a rim and a solid centre without
    // resizing the pointer target or painting over another pitch.
    let note_h = cell_height * 0.6;
    let selected_h = note_h.max((row_h * 0.9).min(7. * u));
    for (index, n) in grid.notes.iter().enumerate() {
        let Ok(row) = pitches.binary_search(&n.key) else {
            continue;
        };
        let row = row as u8;
        let Some(pixels) =
            ruler::note_pixels(n.start..n.start + n.duration, base..base + span, roll_width)
        else {
            continue;
        };
        let top = row_h * f32::from(rows - 1 - row);
        let active = s.notes.batch.contains(selected, index);
        selected_keys[usize::from(n.key)] |= active;
        let relative = n.start - base;
        let column = (0..span)
            .contains(&relative)
            .then_some((relative / grid.step) as usize);
        let value = level(index);
        let value = stroke.map_or(value, |s| s.level(index, column, value));
        let played = sounded
            .as_ref()
            .is_some_and(|r| r.start < (n.start + n.duration) as f64 && r.end > n.start as f64);
        let width = pixels.end - pixels.start;
        let rect = [pixels.start, top + cell_height * 0.2, width, note_h];
        bars.push(surface::Block {
            index,
            rect,
            velocity: value,
            selection: active.then_some(if selected_h > note_h {
                [
                    pixels.start,
                    top + (row_h - selected_h) * 0.5,
                    width,
                    selected_h,
                ]
            } else {
                rect
            }),
            outside: map.outside(n.key),
            played,
            attack: column.is_some(),
        });
        let offset = i64::from(row) * vis_cols;
        if let Some(col) = column {
            attacks.push((index, col, value));
            let hit = &mut hits[offset as usize + col];
            if Some(index) == selected || !hit.is_some_and(|i| s.notes.batch.contains(selected, i))
            {
                *hit = Some(index);
            }
        }
        let sustain = sustain_columns(relative, n.duration, grid.step, vis_cols);
        if !sustain.is_empty() {
            tails[offset as usize + sustain.start..offset as usize + sustain.end].fill(true);
        }
    }
    let active_cell = primary_note
        .filter(|note| pitches.binary_search(&note.key).is_ok())
        .filter(|note| (base..base + span).contains(&note.start))
        .map(|note| note_cell_key(id, note.key, note.start, base, grid.step));
    let selection = match primary_note {
        None => String::new(),
        Some(_) if s.notes.batch.multiple() => {
            let count = s.notes.batch.count();
            match &harmony {
                Some(reading) => format!(" {count} selected: {}.", reading.face),
                None => format!(" {count} selected."),
            }
        }
        Some(note) => format!(
            " Selected {} at tick {}, velocity {}.",
            pitch(note.key),
            note.start,
            note.velocity
        ),
    };
    let mut note_grid = el()
        .key("notes-grid")
        .role("grid")
        .label(format!(
            "Piano roll for {}. {} {}, {} {}. {} {mode:?}, {} to {}.{selection}",
            clip.name(),
            grid.notes.len(),
            if grid.notes.len() == 1 { "note" } else { "notes" },
            grid.bars,
            if grid.bars == 1 { "bar" } else { "bars" },
            pitch_class(root),
            pitch(bottom_key),
            pitch(top_key),
        ))
        .help(format!(
            concat!(
                "{}Arrows select, Enter seeks. Shift+Tab to the toolbar, then Up and Enter to set selected velocity. Shift+Enter cues the first sounding note of the selection and reports its range. L sets the rehearsal loop to the played selection. {primary}+Shift+Left or Right moves the loop one pass earlier or later. {primary}+Shift+W previews a copy one stored loop earlier in this clip, {primary}+Shift+D one loop later. Enter applies, Escape cancels. {primary}+Shift+P compares with the stored loop. {primary}+Shift+Home reveals its first missed edge without seeking. {primary}+Shift+End extends the loop to cover the selection without toggling playback. {primary}+Shift+Page Up selects attacks in the loop, Page Down with the same modifiers includes held notes. ",
                "P picks up the primary note's pitch and velocity for step entry. O picks up its onset. Q picks up its written duration as an exact advance and gate. N rests one step. B or C finds the previous or next free step for the full gated voicing. Shift+End continues at an adjacent clip. I subdivides one note into ratchet strikes. R repeats the selected phrase by count and beat interval. G places the diatonic 1-5-6-4 chord progression using the current inversion, advance and gate. ",
                "{primary}+Shift+M previews moving the first attack to the step cursor. {primary}+Shift+F aligns the last release instead. Enter applies, Escape cancels. ",
                "Period previews staccato. Type a percentage of each playable length, Enter applies, Escape cancels. {primary}+Shift+I previews pitch inversion about a pivot. X previews retrograde between two source ticks, excluding the end. {primary}+Shift+R strums simultaneous notes by signed ticks in pitch order, preserving releases. ",
                "{primary}+Shift+H accents every nth selected attack, counting chords once. {}",
                "{primary}+Shift+Up doubles the loop from its start, {primary}+Shift+Down halves an even tick span. Shift+Page Up or Page Down doubles or halves the loop while keeping its end fixed. Shift+Up/Down transposes the selection one semitone. Shift+Alt+Up/Down moves selected notes one octave. {primary}+Shift+L joins each selected note to the next attack of its pitch. {primary}+Shift+B splits selected sustains at the step cursor. ",
                "Shift-click toggles notes; Shift-drag empty cells selects a rectangle. {primary}+Shift+U selects all attacks at the primary note's onset. {primary}+Shift+G selects attacks between two source ticks, excluding the end. ",
                "{primary}+A selects all, {primary}+Shift+A selects played notes, {primary}+Shift+T selects trimmed notes. Shortened notes belong to both. {primary}+C copies, {primary}+X cuts, {primary}+V pastes, {primary}+Shift+V pastes across adjacent clips from a Shift-clicked empty cell. {primary}+D duplicates. Delete removes selection."
            ),
            harmony.as_ref().map_or_else(String::new, |r| format!("{} ", r.detail)),
            if cfg!(feature = "workspace-experimental") { "V scales selected velocities by percent. M draws a velocity ramp by source tick. " } else { "" },
            primary = super::commands::PRIMARY
        ))
        .row_count(rows as usize)
        .column_count(vis_cols as usize)
        .focusable(true)
        .focus_ring(2., -2., p.ink)
        .on_key(grid_key)
        // Ctrl wheel zooms time, Alt wheel zooms pitch, plain wheel scrolls
        // keys, Shift or horizontal wheel scrolls bars.
        // Horizontal scrolling stays bar-granular — the grid's bar lines
        // never drift out of column alignment — while keys pan smoothly.
        .on_wheel(move |s: &mut Studio, ev, tx| {
            if ev.cancelled {
                return false;
            }
            // Captured gestures use the press-time rows and columns. Don't
            // remap the coordinates mid-stroke or bank wheel deltas for later.
            if cfg!(feature = "workspace-experimental")
                && (s.notes.drag.is_some() || s.notes.create.is_some() || s.notes.stroke.is_some())
            {
                return true;
            }
            let Some(clip) = current(s).cloned() else {
                return false;
            };
            let Ok(grid) = Controller::midi_grid(&clip) else {
                return false;
            };
            let vp = viewport(s, &clip, &grid);
            let mut next = vp;
            if (ev.mods.ctrl || ev.mods.cmd) && ev.dy != 0. {
                s.notes.wheel_zoom += ev.ticks.unwrap_or(ev.dy / 40.);
                let steps = (s.notes.wheel_zoom / 3.).trunc() as i32;
                if steps == 0 {
                    return true;
                }
                s.notes.wheel_zoom -= steps as f32 * 3.;
                let i = ZOOMS.iter().position(|&z| z == vp.zoom).unwrap_or(2) as i32;
                next.zoom = ZOOMS[(i - steps).clamp(0, 3) as usize];
                #[cfg(feature = "workspace-experimental")]
                next.anchor_zoom(vp.zoom, grid.bars, grid.step, ev.x / (cell_w * vis_cols as f32));
            } else if ev.mods.alt && !ev.mods.shift && ev.dy != 0. {
                s.notes.wheel_pitch_zoom += ev.ticks.unwrap_or(ev.dy / 120.);
                let steps = s.notes.wheel_pitch_zoom.trunc() as i32;
                s.notes.wheel_pitch_zoom -= steps as f32;
                let anchor = 1. - ev.y / (row_h * f32::from(rows));
                let preserve = visible_group(s, &clip, &grid, vp);
                if zoom_pitch(s, vp, &grid, steps, anchor) {
                    if let Some(group) = preserve {
                        reveal_group(s, &clip, &grid, &group);
                    }
                    tx.instant();
                }
                return true;
            } else if ev.mods.shift || ev.dx.abs() > ev.dy.abs() {
                let delta = if ev.dx != 0. { ev.dx } else { ev.dy };
                // Rune reports OS-scaled content points on both axes. Its
                // raw ticks are vertical only (zero on WM_MOUSEHWHEEL), so
                // take the direction from the routed delta for a notch.
                let bars = if ev.notch && delta != 0. {
                    delta.signum() as i64
                } else {
                    s.notes.wheel_bars += delta / (cell_w * cols as f32);
                    let bars = s.notes.wheel_bars.trunc() as i64;
                    s.notes.wheel_bars -= bars as f32;
                    bars
                };
                next.bar -= bars;
            } else {
                s.notes.wheel_keys += ev.ticks.unwrap_or(ev.dy / row_h);
                let keys = s.notes.wheel_keys.trunc() as i64;
                if keys == 0 {
                    return true;
                }
                s.notes.wheel_keys -= keys as f32;
                next.low = roll_scale::shift_rows_low(
                    grid.root, grid.scale, next.low, rows, fold, keys,
                );
            }
            let preserve = if (ev.mods.ctrl || ev.mods.cmd) && ev.dy != 0. {
                visible_group(s, &clip, &grid, vp)
            } else {
                None
            };
            if apply_viewport(s, &clip, &grid, next) {
                if let Some(group) = preserve {
                    reveal_group(s, &clip, &grid, &group);
                }
                tx.instant();
            }
            true
        })
        .size(cell_w * vis_cols as f32, row_h * f32::from(rows))
        .absolute(left, top);
    // Opening the page is an explicit handoff. The contextual dock can
    // mount merely because the arrangement selection changed. Never claim
    // that focus, or refocus after a resize, note edit or toolbar action.
    if s.page == Page::Notes {
        note_grid = note_grid.on_mount(|s: &mut Studio, tx| {
            if !tx.text_focused()
                && !s.project_path.active()
                && !s.commands.is_open()
                && s.prompt.is_none()
                && !s.link.open
                && !s.dock.modal()
                && !s.menus.is_open()
                && s.tour.is_none()
            {
                tx.focus("notes-grid", true);
            }
        });
    }
    if let Some(key) = active_cell {
        note_grid = note_grid.active_descendant(key);
    }
    // Beat rulers read absolute bar.beat across the whole viewport. Zoomed
    // out past the width a beat label needs, only bar starts are labelled —
    // the bar lines below keep the subdivision readable without overlap.
    let beat_w = cell_w * (cols / 4) as f32;
    let ruler = ruler::Ruler::new(grid.bars as u64, beat_w, u, true);
    let roll_height = row_h * f32::from(rows);
    let divisions = surface::Divisions {
        base,
        step: grid.step,
        count: vis_cols,
        cell_w,
    };
    let (with_keys, mut bands) = surface::rows(
        panel,
        p,
        map,
        &pitches,
        &selected_keys,
        [top, row_h, roll_width],
    );
    panel = with_keys;
    // Keep the playback ribbon outside the hit grid. It describes sample
    // coverage; a partially sounding cell can still reject a new attack.
    if let Some(range) = &sounded
        && (range.start > base as f64 || range.end < (base + span) as f64)
    {
        let pixel = |t: f64| ((t - base as f64) / grid.step as f64) as f32 * cell_w;
        let width = vis_cols as f32 * cell_w;
        let y = top - 3. * u;
        panel = panel.child(
            el().key("roll-trim-rail")
                .size(width, 2. * u)
                .fill(p.dim.alpha(0.38))
                .absolute(left, y),
        );
        if range.end > range.start {
            let x = pixel(range.start).min((width - u).max(0.));
            let end = pixel(range.end).max(x + u).min(width);
            panel = panel.child(
                el().key("roll-played-span")
                    .size(end - x, 2. * u)
                    .fill(p.accent)
                    .absolute(left + x, y),
            );
        }
    }
    for col in 0..vis_cols {
        let x = left + cell_w * col as f32;
        let tick = base + col * grid.step;
        let in_bar = (tick % BAR) / grid.step;
        let bar_start = in_bar == 0;
        let beat = in_bar % (cols / 4) == 0;
        let writable = playable.contains(&tick) && tick < grid.bars * BAR;
        let short_step = writable && tick + grid.step > playable.end;
        let coverage = sounded.as_ref().map_or(0., |range| {
            let start = range.start.max(tick as f64);
            let end = range.end.min((tick + grid.step) as f64);
            ((end - start) / grid.step as f64).clamp(0., 1.) as f32
        });
        let column_rect = [col as f32 * cell_w, 0., cell_w, roll_height];
        if coverage < 1. {
            bands = bands.rect(column_rect, p.bg.alpha(0.78 * (1. - coverage)));
        }
        if insertion == Some(tick) {
            bands = bands.rect(column_rect, surface::selection().alpha(0.18));
        }
        if show_ruler
            && beat
            && ruler.fits((tick / (BAR / 4)) as u64, (vis_cols - col) as f32 * cell_w)
        {
            panel = panel.child(
                p.label(
                    format!("{}.{}", tick / BAR + 1, 1 + in_bar / (cols / 4)),
                    12.,
                    if bar_start { 700. } else { 550. },
                    if bar_start { p.accent } else { p.dim },
                )
                .key(format!("notes-ruler-{tick}"))
                .size(ruler.width, 18. * u)
                .truncate()
                .absolute(x + ruler.inset, top - 22. * u),
            );
        }
        for row in 0..rows {
            let Some(&key) = pitches.get(usize::from(row)) else {
                continue;
            };
            let y = top + row_h * f32::from(rows - 1 - row);
            let slot = (i64::from(row) * vis_cols + col) as usize;
            let hit = hits[slot];
            let active = hit.is_some_and(|i| s.notes.batch.contains(selected, i));
            let preview = preview_cells[slot]
                || create.is_some_and(|c| {
                    let row = if let Some(last) = c.marquee_to {
                        (c.key.min(last)..=c.key.max(last)).contains(&key)
                    } else {
                        key == c.draw_key
                    };
                    (writable || c.marquee_to.is_some())
                        && row
                        && (c.span.0..=c.span.1).contains(&(col as usize))
                });
            if preview {
                let marquee = create.is_some_and(|c| c.marquee_to.is_some());
                let tint = if marquee {
                    surface::selection().alpha(0.24)
                } else {
                    p.accent.alpha(0.42)
                };
                bands = bands.rect([x - left, y - top, cell_w, row_h], tint);
            }
            let action: std::borrow::Cow<'_, str> = if let Some(i) = hit {
                let note = grid.notes[i];
                let outside = if map.outside(note.key) {
                    " · outside key"
                } else {
                    ""
                };
                format!("Attack tick {} · {} ticks · velocity {}{outside} · Select or move · Shift-click to toggle · Shift-drag to resize", note.start, note.duration, note.velocity).into()
            } else if !writable {
                "Outside the playable clip · adjust the clip trim to add a note here".into()
            } else {
                "Add note · Shift-click to place paste · Shift-drag to select".into()
            };
            let mut cell = el()
                .key(format!("notes-cell-{id}-{key}-{tick}"))
                .size(cell_width, cell_height)
                .hover_fill(if active {
                    surface::selection().alpha(0.32)
                } else if hit.is_some() || (writable && tails[slot]) {
                    p.accent.alpha(0.25)
                } else if writable {
                    p.accent.alpha(0.12)
                } else {
                    rune::Color::TRANSPARENT
                })
                .role("gridcell")
                .focusable(false)
                .focus_selected(active)
                .row_index(usize::from(row) + 1)
                .column_index(col as usize + 1)
                .label(format!(
                    "{} · cell tick {tick}{} · {action}",
                    pitch(key),
                    if coverage == 0. {
                        " · outside playback"
                    } else if coverage < 1. {
                        " · partial playback"
                    } else {
                        ""
                    }
                ));
            if let Some(i) = hit {
                cell = targets::bind(cell, clip, &grid, i, vp, cell_w, row_h, map);
            } else {
                let target = RollTarget::Cell(key, tick);
                let count = grid.notes.len();
                let source = clip.clone();
                cell = cell.on_press(move |s: &mut Studio, tx: &mut rune::Tx| {
                    if s.project_path.active()
                        || !s.notes.pointer.accepts_press(tx, target)
                        || current(s).is_none_or(|c| !Arc::ptr_eq(c, &source))
                    {
                        return;
                    }
                    s.notes.window = Some(vp);
                    if tx.mods().shift {
                        batch::anchor(s, &source, tick);
                    } else {
                        let placed = map.place(s.notes.lock, key);
                        edit(s, &source, Some(count), |ctl| {
                            ctl.add_note(&source, tick, placed, velocity)
                        });
                        if short_step && s.notice.is_empty() {
                            s.notice = "Note trimmed at the clip end".into();
                        }
                    }
                    tx.instant();
                });
                let source = clip.clone();
                let step = grid.step;
                let length = (grid.bars * BAR).min(playable.end);
                let first_tick = playable.start;
                cell = cell.on_drag(move |s: &mut Studio, d, tx| {
                    if !s.notes.pointer.accepts(d) {
                        return;
                    }
                    tx.instant();
                    if d.cancelled()
                        || s.project_path.active()
                        || current(s).is_none_or(|c| !Arc::ptr_eq(c, &source))
                    {
                        s.notes.create = None;
                        return;
                    }
                    if d.phase == rune::Phase::Down {
                        s.notes.create = Some(Create {
                            source: Arc::downgrade(&source),
                            view: (base, zoom),
                            key,
                            draw_key: map.place(s.notes.lock, key),
                            column: col as usize,
                            span: (col as usize, col as usize),
                            marquee_to: d.press_mods().shift.then_some(key),
                        });
                    }
                    let Some(mut sketch) = s
                        .notes
                        .create
                        .take()
                        .filter(|c| c.matches(&source, (base, zoom)) && c.key == key)
                    else {
                        return;
                    };
                    let end =
                        (col + (d.dx / cell_w).round() as i64).clamp(0, vis_cols - 1) as usize;
                    sketch.span = (sketch.column.min(end), sketch.column.max(end));
                    if let Some(last) = &mut sketch.marquee_to {
                        let step = (-d.dy / row_h).round() as i32;
                        *last = map.step_key(key, step);
                    }
                    if d.phase == rune::Phase::Up {
                        // A press that never left the click slop belongs to
                        // on_press, which adds the same one-step note.
                        if d.dx.abs() <= 4. && d.dy.abs() <= 4. {
                            s.notes.pointer.released = Some(target);
                        } else {
                            let start = base + sketch.span.0 as i64 * step;
                            if let Some(last) = sketch.marquee_to {
                                let end = base + (sketch.span.1 as i64 + 1) * step;
                                s.notes.window = Some(vp);
                                batch::marquee(s, &source, start..end, key, last);
                                tx.focus("notes-grid", false);
                                return;
                            }
                            let requested = (sketch.span.1 - sketch.span.0 + 1) as i64 * step;
                            let duration = requested.min(length - start);
                            if start < first_tick || duration <= 0 {
                                s.notice = "Nothing written · draw starts outside the clip".into();
                                return;
                            }
                            // Publish the final duration once. Adding a short note and
                            // resizing it could leave a partial write if resize failed.
                            edit(s, &source, Some(count), |ctl| {
                                ctl.insert_note(&source, start, sketch.draw_key, duration, velocity)
                            });
                            let crossed = col as f32 * cell_w + d.x >= roll_width;
                            if s.notice.is_empty() && (duration < requested || crossed) {
                                s.notice = if duration < requested || at_clip_end {
                                    "Note trimmed at the clip end"
                                } else {
                                    "Note stops at the visible edge · scroll right for later bars"
                                }
                                .into();
                            }
                        }
                    } else {
                        s.notes.create = Some(sketch);
                    }
                });
            }
            note_grid = note_grid.child(cell.absolute(x - left, y - top));
        }
    }
    let background = divisions.lines(bands, p, roll_height);
    panel = panel.child(
        rune::canvas(background.view_box(roll_width, roll_height))
            .key("roll-grid-lines")
            .size(roll_width, roll_height)
            .absolute(left, top)
            .a11y_hidden(),
    );
    // Paint and pointer input share exact endpoints and stacking order.
    // A fresh attack sits above an older sustain even in an unsorted recipe.
    // Equal starts prefer the primary selection, then the last written note.
    bars.sort_unstable_by_key(|block| {
        let i = block.index;
        (grid.notes[i].start, Some(i) == selected, i)
    });
    let mut timing = rune::Shape::new();
    let mut primary_bounds = None;
    let revision = s.song.ctl.document_revision();
    for block in &bars {
        timing = block.paint(timing, p);
        let i = block.index;
        if Some(i) == selected {
            primary_bounds = block.selection;
        }
        let [x, y, width, height] = block.rect;
        let bar = el()
            .key(format!("notes-bar-{id}-{revision}-{i}"))
            .size(width, height)
            .absolute(x, y);
        // on_press defaults to a button. Keep keyboard navigation and AT on
        // the existing grid cells rather than introducing duplicate stops.
        note_grid = note_grid.child(
            targets::bind(bar, clip, &grid, i, vp, cell_w, row_h, map)
                .role("group")
                .focusable(false)
                .a11y_hidden(),
        );
    }
    note_grid = note_grid.child(
        rune::canvas(timing.view_box(roll_width, roll_height))
            .key("notes-timing")
            .size(roll_width, roll_height)
            .a11y_hidden()
            .absolute(0., 0.),
    );
    // The grid cell remains the accessible active descendant. Its snapped
    // column can start before the attack and end long before the release.
    if let Some([x, y, w, h]) = primary_bounds {
        note_grid = note_grid.child(
            el().key("roll-note-selection")
                .size(w, h)
                .absolute(x, y)
                .focus_ring_for("notes-grid", u, 0., p.ink)
                .a11y_hidden(),
        );
    }
    // Read from the topmost attack down. Never print a value across a
    // retrigger, a neighbouring row, or a dimmed, unplayed note.
    let mut next = [roll_width; 128];
    for block in bars.iter().rev() {
        let key = grid.notes[block.index].key;
        let [x, y, w, h] = block.rect;
        let end = &mut next[usize::from(key)];
        let available = w.min(*end - x);
        *end = x;
        if !block.played || !block.attack || h < 12. * u || available < 28. * u {
            continue;
        }
        let text = if available >= 62. * u {
            format!("{}  {}", pitch(key), block.velocity)
        } else {
            block.velocity.to_string()
        };
        note_grid = note_grid.child(
            p.label(text, 10., 700., p.bg)
                .key(format!("roll-note-label-{}", block.index))
                .size(available - 6. * u, 12. * u)
                .truncate()
                .a11y_hidden()
                .absolute(x + 3. * u, y + (h - 12. * u) * 0.5),
        );
    }
    // The comparison is paint only. It never contributes hit cells, note
    // indices, velocities, pitch bounds or clipboard entries.
    #[cfg(feature = "workspace-experimental")]
    if !cramped {
        let (button, overlay) = comparison::view(
            s,
            p,
            clip,
            vp,
            span,
            cell_w * vis_cols as f32,
            row_h,
            &pitches,
        );
        toolbar = toolbar.child(
            toolbar_wire(
                button,
                comparison::BUTTON,
                cursor_key.as_deref() == Some(comparison::BUTTON),
                p.accent,
            )
            .absolute(5. * u, top - 23. * u),
        );
        if let Some(layer) = overlay {
            note_grid = note_grid.child(layer.absolute(0., 0.));
        }
    }
    // The step-entry cursor: a vertical marker at the exact insertion tick
    // plus a ghost of the note Insert would write — pitch row, duration
    // width — so the visible stop at the clip end is apparent before the
    // control even disables.
    let cursor = step_tick(s, clip);
    let tones = if step { step_tones(s) } else { Vec::new() };
    let step_duration = s.notes.step_duration.unwrap_or(480);
    let gated = s.notes.gate.ticks(step_duration);
    let fits = step
        && gated.is_some_and(|length| {
            navigation::stamp_ready(s, clip, &grid, cursor, length, &tones).is_ok()
        });
    // The end is inclusive here: the stopped cursor sits exactly on the clip
    // end, and hiding the marker there would erase the visible stop.
    if repeating {
        if let Some(copies) = ghosts {
            for (i, n) in copies.iter().enumerate() {
                let Ok(row) = pitches.binary_search(&n.key) else {
                    continue;
                };
                let row = row as u8;
                let first = base.max(n.start);
                let end = (base + span).min(n.start + n.duration);
                if first >= end {
                    continue;
                }
                let pixel = |tick: i64| (tick - base) as f32 / grid.step as f32 * cell_w;
                let x = pixel(first).min(pixel(base + span) - 1.);
                let width = (pixel(end) - x - 1.).max(1.);
                let y = row_h * f32::from(rows - 1 - row);
                note_grid = note_grid.child(
                    el().key(format!("roll-repeat-ghost-{i}"))
                        .size(width, (row_h - 2.).max(2.))
                        .fill(surface::selection().alpha(0.18))
                        .border(1., surface::selection().alpha(0.75))
                        .absolute(x, y + 1.),
                );
            }
        }
    } else if step && (base..=base + span).contains(&cursor) {
        let cx =
            ((cursor - base) as f32 / grid.step as f32 * cell_w).min(vis_cols as f32 * cell_w - 2.);
        let height = row_h * f32::from(rows);
        note_grid = note_grid.child(
            el().key("notes-step-cursor")
                .size(1.5, height)
                .fill(p.accent.alpha(0.55))
                .absolute(cx, 0.),
        );
        // The ghost only ever promises a write that fits: past the clip end
        // the bare cursor line remains as the visible stop.
        if fits && (!cfg!(feature = "workspace-experimental") || cursor < base + span) {
            for (index, &tone) in tones.iter().enumerate() {
                let Ok(row) = pitches.binary_search(&tone) else {
                    continue;
                };
                let row = row as u8;
                let gw =
                    (gated.unwrap_or_default() as f32 / grid.step as f32 * cell_w - 2.).max(2.);
                #[cfg(feature = "workspace-experimental")]
                let gw = gw.min(vis_cols as f32 * cell_w - cx - 1.);
                let gy = row_h * f32::from(rows - 1 - row);
                let key = if index == 0 {
                    "notes-step-ghost".to_owned()
                } else {
                    format!("notes-step-ghost-{tone}")
                };
                note_grid = note_grid.child(
                    el().key(key)
                        .size(gw, (row_h - 2.).max(2.))
                        .fill(p.accent.alpha(0.10))
                        .border(1., p.accent.alpha(0.55))
                        .absolute(cx + 1., gy + 1.),
                );
            }
        }
    }
    panel = panel.child(note_grid);
    // Pointer-only feedback for a gesture originating in the right margin.
    // Never redirect to the final note, even if a drag ends inside the roll.
    let source = Arc::downgrade(clip);
    let outside = move |s: &mut Studio, tx: &mut Tx| {
        if source
            .upgrade()
            .is_some_and(|c| current(s).is_some_and(|now| Arc::ptr_eq(now, &c)))
        {
            s.notice = if at_clip_end {
                "Nothing written · past the clip end. Choose a cell or the next clip."
            } else {
                "Nothing written · outside the visible grid. Scroll right for later bars."
            }
            .into();
            tx.focus("notes-grid", false);
            tx.instant();
        }
    };
    panel = panel.child(
        el().key("roll-right-margin")
            .role("group")
            .label("Outside the piano roll")
            .size(w - left - roll_width, row_h * f32::from(rows))
            .absolute(left + roll_width, top)
            .hover_fill(p.dim.alpha(0.15))
            .on_drag(move |s: &mut Studio, d, tx| {
                if !s.notes.pointer.accepts(d) {
                    return;
                }
                // A drag can exceed click slop and finish back at its
                // origin. One release path covers that as well as clicks.
                if d.phase == rune::Phase::Up && !d.cancelled() {
                    outside(s, tx);
                }
            })
            .focusable(false),
    );
    // Paint every visible attack in a column together, including chords.
    // The preview lives only in Studio; publish once at pointer-up. The lane
    // yields its space to the rows first at low heights.
    let source = clip.clone();
    let lane_w = cell_w * vis_cols as f32;
    if lane_visible {
        let mut shape = rune::Shape::new().rect([0., 0., lane_w, lane_h], p.panel);
        for level in [32., 64., 96.] {
            if level == 64. || lane_h >= 56. * u {
                let y = lane_h * (1. - level / 127.);
                shape = shape.rect([0., y, lane_w, u], p.grid.alpha(0.48));
            }
        }
        shape = divisions.lines(shape, p, lane_h);
        if let Some(stroke) = stroke {
            for (col, value) in stroke.values.iter().enumerate() {
                if value.is_some() {
                    shape = shape.rect(
                        [col as f32 * cell_w, 0., cell_w, lane_h],
                        p.accent.alpha(0.12),
                    );
                }
            }
        }
        #[cfg(not(feature = "workspace-experimental"))]
        for &(i, col, value) in &attacks {
            let height = (lane_h * f32::from(value) / 127.).max(2.);
            let inset = (cell_width * 0.15).min(2.);
            let x = col as f32 * cell_w + inset;
            let width = cell_width - 2. * inset;
            shape = surface::stem(
                shape,
                p,
                [x, lane_h - height, width, height],
                value,
                s.notes.batch.contains(selected, i),
            );
        }
        #[cfg(feature = "workspace-experimental")]
        {
            shape = performance::stems(shape, p, [cell_w, cell_width, lane_h], &mut attacks, |i| {
                s.notes.batch.contains(selected, i)
            });
            panel = performance::readout(panel, p, lane_y, lane_h, stroke, selected.map(level));
        }
        #[cfg(not(feature = "workspace-experimental"))]
        {
            panel = panel
                .child(
                    p.label("Drag", 12., 550., p.dim)
                        .absolute(16. * u, lane_y + if compact { 0. } else { 6. * u }),
                )
                .child(
                    p.label("Vel", 12., 650., p.accent)
                        .absolute(16. * u, lane_y + if compact { 14. * u } else { 23. * u }),
                );
        }
        let lane = el().key("notes-velocity-lane").size(lane_w, lane_h);
        let lane = if cfg!(feature = "workspace-experimental") {
            let hint = "Drag to paint visible attacks by column. Shift-drag vertically to adjust the entire selection, including offscreen notes.";
            lane.label(format!("Velocity. {hint}")).help(hint)
        } else {
            lane.label("Drag to paint velocities for visible notes by column")
        };
        let plot = rune::canvas(shape.view_box(lane_w, lane_h))
            .key("roll-velocity-plot")
            .size(lane_w, lane_h)
            .a11y_hidden();
        panel = panel.child(
            lane.child(plot)
                .on_drag(move |s: &mut Studio, d, tx| {
                    if !s.notes.pointer.accepts(d) {
                        return;
                    }
                    tx.instant();
                    if d.cancelled()
                        || s.project_path.active()
                        || current(s).is_none_or(|c| !Arc::ptr_eq(c, &source))
                    {
                        s.notes.stroke = None;
                        return;
                    }
                    let col = ((d.x / cell_w) as usize).min(vis_cols as usize - 1);
                    let v = ((1. - d.y / lane_h) * 127.).round().clamp(1., 127.) as u8;
                    let point = (col, v);
                    if d.phase == rune::Phase::Down {
                        #[cfg(feature = "workspace-experimental")]
                        let trim = if d.press_mods().shift {
                            let group = batch::indices(s, &source);
                            if group.is_empty() {
                                s.notice = "Select notes before adjusting their velocities".into();
                                return;
                            }
                            Some(performance::Trim::new(group))
                        } else {
                            None
                        };
                        #[cfg(feature = "workspace-experimental")]
                        tx.focus("notes-grid", false);
                        s.notes.stroke = Some(Stroke {
                            source: Arc::downgrade(&source),
                            view: (base, low, zoom),
                            last: point,
                            values: vec![None; vis_cols as usize],
                            #[cfg(feature = "workspace-experimental")]
                            trim,
                        });
                    }
                    let Some(mut stroke) = s
                        .notes
                        .stroke
                        .take()
                        .filter(|v| v.matches(&source, (base, low, zoom)))
                    else {
                        return;
                    };
                    #[cfg(feature = "workspace-experimental")]
                    if let Some(trim) = &mut stroke.trim {
                        trim.update(d.dy, lane_h);
                        if d.phase == rune::Phase::Up {
                            trim.commit(s, &source);
                        } else {
                            s.notes.stroke = Some(stroke);
                        }
                        return;
                    }
                    paint(&mut stroke.values, stroke.last, point);
                    stroke.last = point;
                    if d.phase == rune::Phase::Up {
                        let changes: Vec<_> = attacks
                            .iter()
                            .filter_map(|&(i, col, _)| stroke.values[col].map(|v| (i, v)))
                            .collect();
                        if !changes.is_empty() {
                            batch::edit_selection(s, &source, |ctl, _| {
                                ctl.set_note_velocities(&source, &changes)
                            });
                        }
                    } else {
                        s.notes.stroke = Some(stroke);
                    }
                })
                .absolute(left, lane_y),
        );
    }
    #[cfg(feature = "workspace-experimental")]
    {
        let bottom = if lane_visible {
            lane_y + lane_h
        } else {
            grid_bottom
        };
        let bounds = [left, top, lane_w, bottom - top];
        panel = performance::guides(
            panel,
            s,
            p,
            clip,
            bounds,
            base..base + span,
            grid.bars * BAR,
        );
    }
    if let Some(x) = tiers.note_controls {
        let top = 48. * u;
        let width = if cramped { 52. } else { 66. };
        toolbar = toolbar.child(control_group(p, x, top, width * 2. + 4.));
        for j in 0..2 {
            let source = clip.clone();
            let key = format!("notes-choose-{j}");
            let action = key.clone();
            toolbar = toolbar.child(
                toolbar_wire(
                    grouped(
                        p.control(
                            &key,
                            if j == 0 { "‹ Note" } else { "Note ›" },
                            width,
                            false,
                            |_| {},
                        ),
                        p,
                        false,
                    )
                    .label(if j == 0 {
                        "Select previous note"
                    } else {
                        "Select next note"
                    })
                    .help(if j == 0 {
                        "Previous attack · Left on the roll"
                    } else {
                        "Next attack · Right on the roll"
                    })
                    .disabled(grid.notes.is_empty())
                    .on_press(move |s: &mut Studio, tx: &mut Tx| {
                        if current(s).is_some_and(|c| Arc::ptr_eq(c, &source)) {
                            activate_toolbar(s, tx, &action);
                            // Keep the composite ready for the next keyboard edit.
                            tx.focus("notes-toolbar", false);
                        }
                    }),
                    &key,
                    cursor_key.as_deref() == Some(key.as_str()),
                    p.accent,
                )
                .absolute(x + j as f32 * (width + 4.) * u, top),
            );
        }
    }
    if can_step {
        toolbar = toolbar.child(
            disclosure(
                p,
                STEP_MODE,
                "Step entry",
                "Step entry: pitch, duration, chords and gate. On the grid: P picks pitch, Q duration, O onset, N rests",
                88.,
                step,
                cursor_key.as_deref(),
            )
            .absolute(16. * u, strip_top),
        );
    }
    if !cramped && (selected.is_some() || edits) {
        toolbar = toolbar.child(
            disclosure(
                p,
                EDIT_MODE,
                "Edit notes",
                "Edit selected notes. Shift-drag a note to resize, Shift+Up or Down to transpose, Delete to remove",
                86.,
                edits,
                cursor_key.as_deref(),
            )
            .absolute(if can_step { 110. } else { 16. } * u, strip_top),
        );
    }
    if step {
        let step_key = step_root(s);
        for (j, (suffix, face)) in [("down", "\u{2212}"), ("up", "+")].into_iter().enumerate() {
            let key = format!("notes-step-key-{suffix}");
            let enabled = if j == 0 { step_key > 0 } else { step_key < 127 };
            toolbar = toolbar.child(
                toolbar_wire(
                    p.control(&key, face, 28., false, move |s| shift_semitone(s, j == 1))
                        .label(format!(
                            "Step pitch {}",
                            if j == 0 {
                                "down one semitone"
                            } else {
                                "up one semitone"
                            }
                        ))
                        .disabled(!enabled),
                    &key,
                    cursor_key.as_deref() == Some(key.as_str()),
                    p.accent,
                )
                .absolute((204. + j as f32 * 62.) * u, strip_top),
            );
        }
        panel = panel.child(
            p.label(
                format!(
                    "{}{}",
                    pitch_class(step_key.rem_euclid(12) as u8),
                    step_key.div_euclid(12) - 1
                ),
                12.,
                700.,
                p.ink,
            )
            .absolute(238. * u, strip_top + 6. * u),
        );
        for (j, suffix) in ["down", "up"].into_iter().enumerate() {
            let key = format!("notes-step-dur-{suffix}");
            let next = adjacent_advance(step_duration, j == 1);
            let enabled = next.is_some();
            let length = next.unwrap_or(step_duration);
            toolbar = toolbar.child(
                toolbar_wire(
                    p.control(
                        &key,
                        if j == 0 { "\u{2212}" } else { "+" },
                        28.,
                        false,
                        move |s| {
                            s.notes.step_duration = Some(length);
                        },
                    )
                    .label(format!(
                        "Step duration {} to {length} ticks",
                        if j == 0 { "shorten" } else { "lengthen" }
                    ))
                    .disabled(!enabled),
                    &key,
                    cursor_key.as_deref() == Some(key.as_str()),
                    p.accent,
                )
                .absolute((300. + j as f32 * 112.) * u, strip_top),
            );
        }
        panel = panel.child(
            p.label(advance_label(step_duration,gated), 11., 600., p.dim)
                .key("roll-advance-readout")
                .help(format!("Advance {step_duration} ticks. D = dotted, T = triplet. The second value is the sounding length after the gate."))
                .w(76.*u)
                .truncate_fade()
                .absolute(334. * u, strip_top + 6. * u),
        );
        toolbar = toolbar.child(
            toolbar_wire(
                p.control("notes-step-insert", "Insert", 64., false, step_insert)
                    .label(format!("Insert {} at the step cursor and advance. At clip end, Shift+End continues in an adjacent MIDI clip.",s.notes.stamp.shape().1))
                    .disabled(!fits),
                "notes-step-insert",
                cursor_key.as_deref() == Some("notes-step-insert"),
                p.accent,
            )
            .absolute(446. * u, strip_top),
        );
        toolbar = toolbar.child(
            toolbar_wire(
                p.control("notes-step-back", "Back", 52., false, step_back)
                    .label(
                        "Move the step cursor back by the chosen duration without deleting notes",
                    )
                    .disabled(cursor <= playable.start),
                "notes-step-back",
                cursor_key.as_deref() == Some("notes-step-back"),
                p.accent,
            )
            .absolute(516. * u, strip_top),
        );
        let (face, name, _) = s.notes.stamp.shape();
        let inversion = s.notes.stamp.clamp_inversion(s.notes.inversion);
        let chord_face = if inversion == 0 {
            face.to_owned()
        } else {
            format!("{face} {inversion}")
        };
        toolbar = toolbar.child(
            toolbar_wire(
                p.control(
                    "notes-chord",
                    if direct_step { "Chord" } else { &chord_face },
                    50.,
                    !direct_step && s.notes.stamp != Stamp::Single,
                    cycle_stamp,
                )
                .label(format!(
                    "Chord: {name}, inversion {inversion}. Cycle single note, major, minor and dominant seventh. Keep the inversion when available."
                )),
                "notes-chord",
                cursor_key.as_deref() == Some("notes-chord"),
                p.accent,
            )
            .absolute(574. * u, strip_top),
        );
        if direct_step {
            for (i, (key, stamp)) in CHORD_OPTIONS.into_iter().enumerate() {
                let (face, name, _) = stamp.shape();
                let active = stamp == s.notes.stamp;
                toolbar = toolbar.child(
                    toolbar_wire(
                        p.control(key, face, 36., active, move |s| set_stamp(s, stamp))
                            .label(format!(
                                "Chord: {name}{}",
                                if active { ", selected" } else { "" }
                            )),
                        key,
                        cursor_key.as_deref() == Some(key),
                        p.accent,
                    )
                    .absolute((628. + 39. * i as f32) * u, strip_top),
                );
            }
            for (i, (key, gate)) in GATE_OPTIONS.into_iter().enumerate() {
                let (n, d) = gate.fraction();
                let active = gate == s.notes.gate;
                let length = gate.ticks(step_duration).map_or_else(
                    || "requires whole ticks".to_owned(),
                    |ticks| format!("{ticks} ticks"),
                );
                toolbar = toolbar.child(
                    toolbar_wire(
                        p.control(key, &format!("{n}/{d}"), 37., active, move |s| {
                            set_gate(s, gate)
                        })
                        .label(format!(
                            "Gate {n}/{d}: {length}{}",
                            if active { ", selected" } else { "" }
                        ))
                        .help(length),
                        key,
                        cursor_key.as_deref() == Some(key),
                        p.accent,
                    )
                    .absolute((832. + 40. * i as f32) * u, strip_top),
                );
            }
        }
        let (num, den) = s.notes.gate.fraction();
        let gate_face = format!("{num}/{den}");
        let gate = p.control(
            "notes-step-gate",
            if direct_step { "Gate" } else { &gate_face },
            40.,
            !direct_step && s.notes.gate != Gate::Full,
            cycle_gate,
        );
        toolbar = toolbar.child(
            toolbar_wire(
                gate.label(format!("Gate {num}/{den} of the {step_duration} tick advance. Cycle full, three-quarter and half. O picks up the selected note onset.")),
                "notes-step-gate",
                cursor_key.as_deref() == Some("notes-step-gate"),
                p.accent,
            )
            .absolute(if direct_step { 788. } else { 630. } * u, strip_top),
        );
        if tiers.key_controls && s.notes.stamp != Stamp::Single {
            let names = if tones.iter().any(|&key| key > 127) {
                if step_key < 0 {
                    "Raise root"
                } else {
                    "Lower root"
                }
                .to_owned()
            } else {
                tones
                    .iter()
                    .copied()
                    .map(pitch)
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            let position = match inversion {
                0 => "Root",
                1 => "First",
                2 => "Second",
                _ => "Third",
            };
            let choices = if s.notes.stamp == Stamp::Dominant {
                "root, first, second and third inversion"
            } else {
                "root, first and second inversion"
            };
            toolbar = toolbar.child(
                toolbar_wire(
                    p.control(
                        "notes-inversion",
                        &names,
                        140.,
                        inversion != 0,
                        cycle_inversion,
                    )
                    .label(format!("{position} voicing: {names}. Cycle {choices}")),
                    "notes-inversion",
                    cursor_key.as_deref() == Some("notes-inversion"),
                    p.accent,
                )
                .absolute((768. + step_extra) * u, strip_top),
            );
        }
        if tiers.octave_controls {
            for (j, (key, face, direction)) in [
                ("notes-octave-down", "−8va", -1),
                ("notes-octave-up", "+8va", 1),
            ]
            .into_iter()
            .enumerate()
            {
                let target = octave_target(s, direction);
                let label = target.as_ref().map_or_else(
                    || "Pitch outside MIDI range".to_owned(),
                    |notes| {
                        notes
                            .iter()
                            .copied()
                            .map(pitch)
                            .collect::<Vec<_>>()
                            .join(" ")
                    },
                );
                toolbar = toolbar.child(
                    toolbar_wire(
                        p.control(key, face, 44., false, move |s| shift_octave(s, direction))
                            .label(format!("Shift step octave {direction:+}: {label}"))
                            .help(label)
                            .disabled(target.is_none()),
                        key,
                        cursor_key.as_deref() == Some(key),
                        p.accent,
                    )
                    .absolute((912. + step_extra + 48. * j as f32) * u, strip_top),
                );
            }
        }
        if tiers.octave_controls {
            let enabled = progression::ready(s);
            toolbar = toolbar.child(
                toolbar_wire(
                    p.control(progression::BUTTON, "1-5-6-4", 80., false, |s| {
                        progression::place(s);
                    })
                    .label(
                        "Place diatonic 1-5-6-4 progression at the step cursor using the current inversion, advance and gate. One undo.",
                    )
                    .help(
                        "Uses the clip key and the current step advance, gate and velocity. Refuses at the clip end without partial writes. Grid shortcut G.",
                    )
                    .disabled(!enabled),
                    progression::BUTTON,
                    cursor_key.as_deref() == Some(progression::BUTTON),
                    p.accent,
                )
                .absolute((1012. + step_extra) * u, strip_top),
            );
        }
        let bar = cursor / BAR + 1;
        let beat = (cursor % BAR) / (BAR / 4) + 1;
        panel = panel.child(
            p.label(
                if fits {
                    format!("at {bar}.{beat}")
                } else if gated.is_none() {
                    "gate fraction".to_owned()
                } else if playable.is_empty() {
                    "no full tick".to_owned()
                } else if tones.iter().any(|&key| key > 127) {
                    if step_key < 0 {
                        "raise root"
                    } else {
                        "lower root"
                    }
                    .to_owned()
                } else if grid.notes.len() + tones.len() > 4096 {
                    "pattern full".to_owned()
                } else if cursor == playable.end {
                    "clip end ⇧End".to_owned()
                } else {
                    "shorten step".to_owned()
                },
                12.,
                600.,
                if fits { p.dim } else { p.accent },
            )
            .size((w - 990. * u).min(90. * u), 18. * u)
            .truncate()
            .absolute((676. + step_extra) * u, strip_top + 6. * u),
        );
    }
    if !cramped {
        panel = panel.child(
            p.label(format!("New vel {velocity}"), 12., 600., p.dim)
                .absolute(w - 306. * u, strip_top + 6. * u),
        );
        toolbar = toolbar.child(control_group(p, w - 220. * u, strip_top, 204.));
        for (j, delta) in VELOCITY_DELTAS.into_iter().enumerate() {
            let v = velocity.saturating_add_signed(delta).clamp(1, 127);
            let key = format!("notes-new-velocity-{delta}");
            toolbar = toolbar.child(
                toolbar_wire(
                    grouped(
                        p.control(&key, &format!("{delta:+}"), 48., false, move |s| {
                            s.notes.new_velocity = Some(v);
                        }),
                        p,
                        false,
                    )
                    .label(format!("New note velocity {delta:+}"))
                    .disabled(v == velocity),
                    &key,
                    cursor_key.as_deref() == Some(key.as_str()),
                    p.accent,
                )
                .absolute(w - (220. - j as f32 * 52.) * u, strip_top),
            );
        }
    }
    let y = controls_top;
    if let Some(i) = selected
        && let Some(&n) = grid.notes.get(i)
        && !cramped
    {
        let (release, detail) = release_readout(s, clip, n);
        let release_x = if tiers.invert {
            916.
        } else if tiers.staccato {
            844.
        } else {
            760.
        } * u;
        let release_w = w - release_x - 414. * u;
        if !step && header_note.is_some() {
            panel = panel.child(
                p.label(
                    format!("Length {}t  ·  {release}", n.duration),
                    12.,
                    600.,
                    p.dim,
                )
                .key("roll-release")
                .label(detail.clone())
                .help(detail.clone())
                .size(summary_w, 18. * u)
                .truncate()
                .absolute(selection_x, strip_top + 6. * u),
            );
        } else if edits && release_w >= 102. * u && !repeating {
            panel = panel.child(
                p.label(release, 11., 600., p.dim)
                    .key("roll-release")
                    .label(detail.clone())
                    .help(detail.clone())
                    .size(release_w, 18. * u)
                    .truncate()
                    .absolute(release_x, y + 6. * u),
            );
        }
        let summary = if !use_title
            && preview_caption.is_none()
            && let Some(reading) = &harmony
        {
            p.label(
                format!("{} · {} selected", reading.face, group.len()),
                13.,
                650.,
                p.accent,
            )
            .key("notes-harmony")
            .label(reading.detail.clone())
            .help(format!("{} {detail}", reading.detail))
        } else {
            p.label(
                if let Some((short, full)) = &preview_caption {
                    if summary_w < 240. * u {
                        short.clone()
                    } else {
                        full.clone()
                    }
                } else if summary_w < 240. * u && s.notes.batch.multiple() {
                    format!("{} selected", s.notes.batch.count())
                } else if summary_w < 164. * u {
                    selection_caption(&n, false)
                } else if summary_w < 240. * u {
                    format!("{} · {}t · v{}", pitch(n.key), n.start, n.velocity)
                } else if tiers.slim && s.notes.batch.multiple() {
                    format!("{} notes selected", s.notes.batch.count())
                } else if tiers.slim {
                    format!("{} · Tick {} · Vel {}", pitch(n.key), n.start, n.velocity)
                } else if s.notes.batch.multiple() {
                    format!(
                        "{} selected · {}+Shift+L Legato",
                        s.notes.batch.count(),
                        super::commands::PRIMARY
                    )
                } else {
                    format!(
                        "#{}    ·    {}    ·    Tick {}    ·    Length {}    ·    Velocity {}",
                        i + 1,
                        pitch(n.key),
                        n.start,
                        n.duration,
                        n.velocity
                    )
                },
                13.,
                650.,
                p.accent,
            )
            .key("notes-selection-summary")
            .help(preview_caption.map_or(detail, |(_, full)| full))
        };
        if header_note.is_none() {
            panel = panel.child(
                summary
                    .size(summary_w, 18. * u)
                    .truncate()
                    .absolute(selection_x, strip_top + 6. * u),
            );
        }
    } else if !cramped && !step && !edits {
        let x = if can_step { 116. } else { 16. } * u;
        panel = panel.child(
            p.label(
                "Drag to draw   ·   Shift-drag to select or resize   ·   Drag Vel to paint",
                12.,
                550.,
                p.dim,
            )
            .size((w - 314. * u - x).max(0.), 18. * u)
            .truncate()
            .absolute(x, strip_top + 6. * u),
        );
    }
    if edits
        && let Some(i) = selected
        && let Some(&n) = grid.notes.get(i)
    {
        let end = grid.bars * BAR;
        let enabled = |key: &str| items.iter().any(|(name, on)| name == key && *on);
        let step = if s.notes.fine { 1 } else { grid.step };
        if !tiers.narrow {
            toolbar = toolbar.child(
                toolbar_wire(
                    p.control("notes-fine", "1 tick", 60., s.notes.fine, |s| {
                        s.notes.fine = !s.notes.fine
                    }),
                    "notes-fine",
                    cursor_key.as_deref() == Some("notes-fine"),
                    p.accent,
                )
                .absolute(16. * u, y),
            );
        }
        if !tiers.slim {
            for (j, name) in [
                "Move ‹",
                "Move ›",
                "Length −",
                "Length +",
                "Pitch −1",
                "Pitch +1",
                "Oct −",
                "Oct +",
            ]
            .into_iter()
            .enumerate()
            {
                let source = clip.clone();
                let change = edit_delta(EDIT_ACTIONS[j], step);
                let edit_key = format!("notes-edit-{j}");
                let enabled = enabled(&edit_key);
                let x = (82. + j as f32 * 76.) * u;
                if j % 2 == 0 {
                    toolbar = toolbar.child(control_group(p, x, y, 148.));
                }
                toolbar = toolbar.child(
                    toolbar_wire(
                        grouped(
                            p.control(&edit_key, name, 72., false, move |s| {
                                if enabled && selected_note_index(s, &source) == Some(i) {
                                    apply_constrained_delta(s, &source, i, n, end, change);
                                }
                            }),
                            p,
                            false,
                        )
                        .disabled(!enabled),
                        &edit_key,
                        cursor_key.as_deref() == Some(edit_key.as_str()),
                        p.accent,
                    )
                    .absolute(x, y),
                );
            }
        }
        if tiers.length {
            let active = cursor_key.as_deref() == Some("notes-length");
            let count = s.notes.batch.count();
            let caption = if count > 1 {
                "Set ticks".into()
            } else {
                format!("={}", n.duration)
            };
            toolbar = toolbar.child(
                toolbar_wire(
                    p.control("notes-length", &caption, 62., false, |_| {})
                        .label(format!("Exact length in ticks for {count} selected"))
                        .help("Set one length in ticks. For proportional staccato press period (.) on the grid.")
                        .disabled(!enabled("notes-length"))
                        .on_press(length::open),
                    "notes-length",
                    active,
                    p.accent,
                )
                .absolute(690. * u, y),
            );
            if let Some(field) = length::field(s, p, length::Slot::Length) {
                panel = panel.child(field.absolute(690. * u, y));
            }
        }
        if tiers.staccato {
            let key = "notes-staccato";
            let source = clip.clone();
            // The harmony projection only collects multi-note workspace
            // groups. Staccato also accepts a single note and classic Notes.
            let expected = batch::indices(s, clip);
            let revision = s.song.ctl.document_revision();
            let help = "Staccato · shorten selected notes by gate percentage. Grid: period (.) previews 50%.";
            let button = p
                .control(key, "Staccato", 78., false, |_| {})
                .label(help)
                .help(help)
                .disabled(!enabled(key))
                .on_press(move |s: &mut Studio, tx: &mut Tx| {
                    if s.song.ctl.document_revision() == revision
                        && current(s).is_some_and(|c| Arc::ptr_eq(c, &source))
                        && batch::indices(s, &source) == expected
                    {
                        length::staccato_entry(s, tx);
                        tx.instant();
                    }
                });
            toolbar = toolbar.child(
                toolbar_wire(button, key, cursor_key.as_deref() == Some(key), p.accent)
                    .absolute(760. * u, y),
            );
        }
        if tiers.invert {
            let key = "notes-invert";
            let source = clip.clone();
            let expected = batch::indices(s, clip);
            let revision = s.song.ctl.document_revision();
            let help = format!(
                "Invert · reflect selected pitches about a pivot. Grid: {}+Shift+I.",
                super::commands::PRIMARY
            );
            let button = p
                .control(key, "Invert", 62., false, |_| {})
                .label(help.clone())
                .help(help)
                .disabled(!enabled(key))
                .on_press(move |s: &mut Studio, tx: &mut Tx| {
                    if s.song.ctl.document_revision() == revision
                        && current(s).is_some_and(|c| Arc::ptr_eq(c, &source))
                        && batch::indices(s, &source) == expected
                    {
                        length::invert_entry(s, tx);
                        tx.instant();
                    }
                });
            toolbar = toolbar.child(
                toolbar_wire(button, key, cursor_key.as_deref() == Some(key), p.accent)
                    .absolute(846. * u, y),
            );
        }
        if tiers.selection_velocity() {
            if tiers.slim && lane_visible {
                panel = panel.child(
                    p.label("Shift-drag Vel to adjust selection", 12., 600., p.dim)
                        .size((w - 370. * u).max(0.), 18. * u)
                        .truncate()
                        .absolute(16. * u, y + 6. * u),
                );
            } else if w >= 1164. * u {
                panel = panel.child(
                    p.label("Velocity", 12., 600., p.dim)
                        .absolute(w - 406. * u, y + 6. * u),
                );
            }
            toolbar = toolbar.child(control_group(p, w - 344. * u, y, 218.));
            for (j, delta) in VELOCITY_DELTAS.into_iter().enumerate() {
                let change = MidiTransform {
                    velocity: delta.into(),
                    ..Default::default()
                };
                let source = clip.clone();
                let vel_key = format!("notes-velocity-{delta}");
                let enabled = enabled(&vel_key);
                toolbar = toolbar.child(
                    toolbar_wire(
                        grouped(
                            p.control(&vel_key, &format!("{delta:+}"), 50., false, move |s| {
                                if enabled && selected_note_index(s, &source) == Some(i) {
                                    apply_constrained_delta(s, &source, i, n, end, change);
                                }
                            }),
                            p,
                            false,
                        )
                        .label(format!("Selected velocity {delta:+}"))
                        .disabled(!enabled),
                        &vel_key,
                        cursor_key.as_deref() == Some(vel_key.as_str()),
                        p.accent,
                    )
                    .absolute(w - (344. - j as f32 * 56.) * u, y),
                );
            }
        }
    } else if edits {
        panel = panel.child(
            p.label(
                super::commands::shortcut(if tiers.slim { "Shift-click notes to select · Ctrl+C / V / D" } else {
                    "Shift-click notes to select   ·   Shift-drag empty cells to select or a note to resize   ·   Ctrl+C / V / D   ·   Drag Vel to paint"
                }),
                12.,
                550.,
                p.dim,
            )
            .size((w - 130. * u).max(0.), 18. * u)
            .truncate()
            .absolute(16. * u, y + 6. * u),
        );
    }
    // Keep the pressed key mounted across deletion, even for the last note.
    let source = clip.clone();
    if edits {
        toolbar = toolbar.child(
            toolbar_wire(
                p.control("notes-remove", "Remove", 90., false, move |s| {
                    if selected.is_some() && current(s).is_some_and(|c| Arc::ptr_eq(c, &source)) {
                        batch::remove(s, &source);
                    }
                })
                .disabled(selected.is_none()),
                "notes-remove",
                cursor_key.as_deref() == Some("notes-remove"),
                p.accent,
            )
            .absolute(w - 106. * u, y),
        );
    }
    // The composite wraps the panel rather than nesting inside it, keeping
    // the toolbar controls true tree descendants without re-flowing the
    // editor layout. Ordering is load-bearing in both directions: the
    // composite is the first-painted sibling so hit registration, which
    // follows paint order and prefers the last registration at a point,
    // walks every interactive element of the editor before the composite's
    // focusable (and therefore hit-opaque) empty regions; and because the
    // first-painted toolbar would render invisibly beneath the panel's
    // opaque fill, the background moves to the composite itself - its fill
    // paints beneath all children - while the panel's own fill is
    // overridden transparent in this flow. The early-return flows above
    // keep the panel fill: they nest the toolbar inside the panel, where
    // the fill already paints beneath it.
    let editor = el()
        .size(w, h)
        .fill(p.bg)
        .child(toolbar)
        .child(panel.fill(rune::Color::TRANSPARENT));
    #[cfg(feature = "workspace-experimental")]
    if let Some(tools) = tools::view(s, p, &grid, w, h) {
        return editor.child(tools);
    }
    editor
}

#[cfg(test)]
mod tests {
    use super::*;

    mod navigation_tests {
        include!("notes/navigation_tests.rs");
    }

    mod progression_tests {
        include!("notes/progression_tests.rs");
    }

    #[test]
    fn fast_reverse_strokes_interpolate_and_allow_vertical_correction() {
        let mut values = [None; 5];
        paint(&mut values, (3, 127), (1, 1));
        assert_eq!(values, [None, Some(1), Some(64), Some(127), None]);
        paint(&mut values, (1, 1), (1, 99));
        assert_eq!(values[1], Some(99));
    }

    #[test]
    fn note_choice_cycles_by_time_then_pitch_including_identical_attacks() {
        let notes = vec![(3840, 60, 0), (73, 70, 1), (73, 60, 2), (73, 60, 3)];
        assert_eq!(
            neighbors(notes.clone(), None),
            [Some((3840, 60, 0)), Some((73, 60, 2))]
        );
        assert_eq!(
            neighbors(notes, Some(3)),
            [Some((73, 60, 2)), Some((73, 70, 1))]
        );
        assert_eq!(neighbors(vec![], None), [None, None]);
    }

    use rune::{Cx, Env, Runtime};
    use std::path::Path;

    pub(super) fn studio_runtime() -> anyhow::Result<Runtime<Studio>> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/night-market/Night Market.rizz.json");
        let song = crate::Score::load(&path, true)?;
        Ok(Runtime::new(
            Studio::new(song),
            |s, _: &mut Cx<Studio>| {
                let p = Palette::new(s.style, 1100., 620., 1.);
                view(s, &p, 1100., 620.)
            },
            (1100., 620.),
            Env::new(true, 1.),
        ))
    }

    pub(super) fn cell_key(s: &Studio, key: u8, tick: i64) -> String {
        let id = s.song.doc().tracks()[s.track].clips()[s.clip].id();
        format!("notes-cell-{id}-{key}-{tick}")
    }

    fn grid_len(s: &Studio) -> usize {
        Controller::midi_grid(&s.song.doc().tracks()[s.track].clips()[s.clip])
            .expect("midi clip")
            .notes
            .len()
    }

    // Night Market opens on track 01. Compact headers include the live
    // count, so read it after the fixture's cell click.
    pub(super) fn expected_title(s: &Studio, compact: bool) -> String {
        let clip = current(s).expect("selected MIDI clip");
        let title = format!("01    Lanterns    /    {}", clip.name());
        if compact {
            format!("{} notes · {title}", grid_len(s))
        } else {
            title
        }
    }

    fn note_shape(s: &Studio, key: u8, start: i64) -> Option<(i64, i64)> {
        let grid = Controller::midi_grid(&s.song.doc().tracks()[s.track].clips()[s.clip])
            .expect("midi clip");
        grid.notes
            .iter()
            .find(|n| n.key == key && n.start == start)
            .map(|n| (n.duration, grid.step))
    }

    fn focused_key(rt: &Runtime<Studio>) -> Option<String> {
        let tree = rt.accessibility_tree();
        tree.nodes
            .iter()
            .find(|(id, _)| *id == tree.focus)
            .and_then(|(_, node)| node.author_id().map(str::to_owned))
    }

    pub(super) fn key(rt: &mut Runtime<Studio>, key: rune::Key) {
        let event = rune::KeyEvent::from(key);
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
    }

    #[test]
    fn responsive_roll_title_clears_actions_and_preserves_grid_focus() -> anyhow::Result<()> {
        // Full page and docked editor bodies at 1024×576 and 1440×900.
        for (w, h) in [(1024., 425.), (1024., 168.), (1440., 749.), (1440., 264.)] {
            let mut rt = studio_runtime_sized(w, h)?;
            rt.state.switch(Page::Notes);
            rt.window_focus(true);
            rt.frame(0.);
            rt.frame(0.016);
            let grid = rt.presented("notes-grid").unwrap().0;
            let title = rt.presented("notes-clip-title").unwrap().0;
            assert!(title[2] >= 220., "{w}×{h}: {title:?}");
            let expected = expected_title(&rt.state, false);
            assert!(rt.elements().iter().any(|e| {
                e.key.as_deref() == Some("notes-clip-title")
                    && e.text.as_deref() == Some(expected.as_str())
            }));
            for selected in [false, true] {
                if selected {
                    key(&mut rt, rune::Key::Right);
                    rt.settle_all();
                    rt.frame(0.016);
                }
                assert_eq!(rt.presented_focus_key(), Some("notes-grid"));
                let rect = |id: &str| {
                    rt.presented(id)
                        .unwrap_or_else(|| panic!("{w}×{h}: {id}"))
                        .0
                };
                assert_eq!(rect("notes-grid"), grid);
                assert_eq!(rect("notes-clip-title"), title);
                let next = rect("notes-clip-next");
                let limit = rect(if selected {
                    "notes-snap-50"
                } else {
                    "notes-import"
                })[0];
                let summary = rect(if selected && (h < 230. || w == 1440.) {
                    "notes-selection-summary"
                } else {
                    "notes-clip-summary"
                });
                for [x, y, width, height] in [title, summary] {
                    assert!(x >= next[0] + next[2] && x + width <= limit);
                    assert!(y >= 0. && y + height <= rect("notes-up")[1]);
                }
                if w == 1024. {
                    assert!(title[1] + title[3] <= summary[1]);
                } else {
                    assert!(title[0] + title[2] <= summary[0]);
                }
            }
        }
        Ok(())
    }

    #[test]
    fn mounted_roll_names_the_music_and_exposes_shortcuts_separately() -> anyhow::Result<()> {
        for (w, h, range) in [(640., 133., "C4 to B4"), (1100., 620., "C4 to B6")] {
            let mut rt = studio_runtime_sized(w, h)?;
            rt.state.switch(Page::Notes);
            let before = rt.state.song.doc().clone();
            rt.frame(0.);
            rt.frame(0.016);
            rt.update(|_, tx| assert!(tx.focus_within("notes-grid") && tx.focus_visible()));
            let tree = rt.accessibility_tree();
            let (_, grid) = tree.nodes.iter().find(|(id, _)| *id == tree.focus).unwrap();
            assert_eq!(grid.author_id(), Some("notes-grid"));
            let name = grid.label().unwrap();
            assert_eq!(
                name,
                format!("Piano roll for Lantern call. 19 notes, 4 bars. F# Minor, {range}.")
            );
            assert!(name.split_whitespace().count() <= 20, "{name}");
            let help = grid.description().expect("piano roll shortcuts");
            for action in [
                "Arrows select",
                "Shift+Enter",
                "Period previews staccato",
                "Delete removes selection",
            ] {
                assert!(help.contains(action) && !name.contains(action), "{action}");
            }
            assert_eq!(
                help.contains("V scales selected velocities"),
                cfg!(feature = "workspace-experimental")
            );

            key(&mut rt, rune::Key::Right);
            let tree = rt.accessibility_tree();
            let (_, grid) = tree.nodes.iter().find(|(id, _)| *id == tree.focus).unwrap();
            assert_eq!(grid.author_id(), Some("notes-grid"));
            assert!(grid.label().unwrap().contains("Selected E4 at tick 240"));
            let cell = cell_key(&rt.state, 64, 240);
            assert!(tree.nodes.iter().any(|(id, node)| {
                Some(*id) == grid.active_descendant() && node.author_id() == Some(cell.as_str())
            }));
            assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        }
        Ok(())
    }

    #[test]
    fn note_grid_is_one_keyboard_stop_and_arrows_move_between_notes() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        rt.frame(0.0);
        let first = cell_key(&rt.state, 64, 240);
        let cell = rt
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some(first.as_str()))
            .expect("piano-roll cell");
        assert_eq!(cell.role, "gridcell");
        assert!(!cell.focusable, "cells are not independent tab stops");
        assert!(
            rt.elements()
                .into_iter()
                .any(|element| element.key.as_deref() == Some("notes-grid") && element.focusable)
        );

        rt.click(&first);
        rt.frame(0.016);
        assert_eq!(focused_key(&rt).as_deref(), Some("notes-grid"));
        let selected_start = |rt: &Runtime<Studio>| {
            let clip = &rt.state.song.doc().tracks()[rt.state.track].clips()[rt.state.clip];
            let grid = Controller::midi_grid(clip).expect("midi clip");
            rt.state
                .notes
                .selected
                .as_ref()
                .and_then(|(_, i)| grid.notes.get(*i))
                .map(|note| note.start)
        };
        assert_eq!(selected_start(&rt), Some(240));

        key(&mut rt, rune::Key::Right);
        assert_eq!(selected_start(&rt), Some(720));
        rt.update(|_, tx| assert!(tx.focus_visible()));
        key(&mut rt, rune::Key::Left);
        assert_eq!(selected_start(&rt), Some(240));
        key(&mut rt, rune::Key::Enter);
        assert_eq!(focused_key(&rt).as_deref(), Some("notes-grid"));
        Ok(())
    }

    #[test]
    fn right_click_erases_only_the_note_under_the_pointer() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        rt.frame(0.0);
        // Lantern call's C4 row is empty at the start of bar 1.
        let before = grid_len(&rt.state);
        let cell = cell_key(&rt.state, 60, 0);
        rt.click(&cell);
        rt.frame(0.016);
        assert_eq!(grid_len(&rt.state), before + 1, "click adds");
        let (x, y) = rt.find(&cell).expect("cell");
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        rt.frame(0.016);
        assert_eq!(grid_len(&rt.state), before, "right-click erases the note");
        assert_eq!(
            rt.state.notice, "",
            "erase is a clean edit: {}",
            rt.state.notice
        );
        assert!(rt.state.song.ctl.undo()?, "erase undoes");
        assert_eq!(grid_len(&rt.state), before + 1);
        Ok(())
    }

    #[test]
    fn delete_key_removes_the_selected_note() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        rt.frame(0.0);
        let before = grid_len(&rt.state);
        let cell = cell_key(&rt.state, 60, 0);
        rt.click(&cell);
        rt.frame(0.016);
        assert_eq!(grid_len(&rt.state), before + 1);
        assert!(rt.state.notes.selected.is_some(), "a new note is selected");
        rt.key(rune::KeyEvent::from(rune::Key::Delete));
        rt.key_up(rune::KeyEvent::from(rune::Key::Delete));
        rt.frame(0.016);
        assert_eq!(grid_len(&rt.state), before);
        // With nothing selected the key falls through for other handlers.
        rt.state.notes.selected = None;
        rt.frame(0.016);
        let len = grid_len(&rt.state);
        rt.key(rune::KeyEvent::from(rune::Key::Delete));
        rt.frame(0.016);
        assert_eq!(grid_len(&rt.state), len, "no selection, no delete");
        Ok(())
    }

    #[test]
    fn note_batch_shift_copy_anchor_duplicate_and_undo() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        rt.frame(0.);
        let before = current(&rt.state).unwrap().clone();
        let n = grid_len(&rt.state);
        let shift = |rt: &mut Runtime<Studio>, shift| {
            rt.physical_input(rune::PhysicalInput::Modifiers(rune::Mods {
                shift,
                ..Default::default()
            }));
            rt.frame(0.016);
        };
        rt.click(&cell_key(&rt.state, 64, 240));
        shift(&mut rt, true);
        rt.click(&cell_key(&rt.state, 66, 720));
        shift(&mut rt, false);
        assert_eq!(rt.state.notes.batch.count(), 2);
        key(&mut rt, rune::Key::Command('c'));
        shift(&mut rt, true);
        rt.click(&cell_key(&rt.state, 60, 1440));
        shift(&mut rt, false);
        assert!(Arc::ptr_eq(&before, current(&rt.state).unwrap()));
        key(&mut rt, rune::Key::Command('v'));
        let pasted = current(&rt.state).unwrap().clone();
        let grid = Controller::midi_grid(&pasted)?;
        assert_eq!(grid.notes.len(), n + 2, "{}", rt.state.notice);
        let actual = grid.notes[n..]
            .iter()
            .map(|note| (note.start, note.key, note.duration, note.velocity))
            .collect::<Vec<_>>();
        assert_eq!(actual, [(1440, 64, 360, 87), (1920, 66, 194, 96)]);
        key(&mut rt, rune::Key::Command('d'));
        let grid = Controller::midi_grid(current(&rt.state).unwrap())?;
        assert_eq!(grid.notes.len(), n + 4);
        assert_eq!(
            (grid.notes[n + 2].start, grid.notes[n + 3].start),
            (2160, 2640)
        );
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&pasted, current(&rt.state).unwrap()));
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&before, current(&rt.state).unwrap()));
        Ok(())
    }

    #[test]
    fn note_batch_reverse_marquee_selects_attacks_without_drawing() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        rt.frame(0.);
        let before = current(&rt.state).unwrap().clone();
        let n = grid_len(&rt.state);
        let start = rt.find(&cell_key(&rt.state, 67, 960)).unwrap();
        let end = rt.find(&cell_key(&rt.state, 63, 0)).unwrap();
        rt.physical_input(rune::PhysicalInput::Modifiers(rune::Mods {
            shift: true,
            ..Default::default()
        }));
        rt.pointer_down(start.0, start.1);
        rt.frame(0.016);
        rt.pointer_move(end.0, end.1);
        rt.frame(0.016);
        rt.pointer_up(end.0, end.1);
        rt.frame(0.016);
        rt.physical_input(rune::PhysicalInput::Modifiers(rune::Mods::default()));
        rt.frame(0.016);
        assert!(Arc::ptr_eq(&before, current(&rt.state).unwrap()));
        assert_eq!(rt.state.notes.batch.count(), 2);
        key(&mut rt, rune::Key::Command('x'));
        assert_eq!(grid_len(&rt.state), n - 2);
        assert!(note_shape(&rt.state, 73, 960).is_some());
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&before, current(&rt.state).unwrap()));
        Ok(())
    }

    #[test]
    fn drag_create_sizes_one_note_as_one_undo_step() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        rt.frame(0.0);
        let before = grid_len(&rt.state);
        let start_key = cell_key(&rt.state, 60, 0);
        let end_key = cell_key(&rt.state, 60, 720);
        let start = rt.find(&start_key).expect("start cell");
        let end = rt.find(&end_key).expect("end cell");
        rt.pointer_down(start.0, start.1);
        rt.frame(0.016);
        assert_eq!(
            grid_len(&rt.state),
            before,
            "the sweep previews in memory before any edit"
        );
        rt.pointer_move((start.0 + end.0) / 2., start.1);
        rt.frame(0.016);
        rt.pointer_move(end.0, end.1);
        rt.frame(0.016);
        rt.pointer_up(end.0, end.1);
        rt.frame(0.016);
        assert_eq!(
            grid_len(&rt.state),
            before + 1,
            "exactly one note, never a duplicate"
        );
        let (duration, step) = note_shape(&rt.state, 60, 0).expect("note");
        assert_eq!(duration, 4 * step, "four columns sized by the sweep");
        assert!(rt.state.song.ctl.undo()?, "one undo for the whole create");
        assert_eq!(grid_len(&rt.state), before);
        Ok(())
    }

    #[test]
    fn roll_margin_reports_empty_gestures_and_crossing_writes_once() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        rt.frame(0.);
        rt.click(&cell_key(&rt.state, 64, 240));
        rt.frame(0.016);
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        let (mx, _) = rt.find("roll-right-margin").unwrap();
        let (x, y) = rt.find(&cell_key(&rt.state, 60, 14880)).unwrap();
        let drag = |rt: &mut Runtime<Studio>, from, via, to| {
            rt.state.notice.clear();
            rt.pointer_down(from, y);
            rt.frame(0.016);
            rt.pointer_move(via, y);
            rt.frame(0.016);
            rt.pointer_move(to, y);
            rt.frame(0.016);
            rt.pointer_up(to, y);
            rt.frame(0.016);
        };
        for (from, via, to) in [
            (mx, mx, mx),
            (mx - 4., mx, mx + 4.),
            (mx, x, x),
            (mx, x, mx),
        ] {
            drag(&mut rt, from, via, to);
            assert!(
                rt.state.notice.contains("Nothing written"),
                "{}",
                rt.state.notice
            );
            assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
            assert_eq!(
                selected_note_index(&rt.state, current(&rt.state).unwrap()),
                Some(0)
            );
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        }
        drag(&mut rt, x, mx, mx);
        assert_eq!(note_shape(&rt.state, 60, 14880), Some((480, 240)));
        assert!(rt.state.notice.contains("trimmed"));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        rt.update(|s, _| assert!(s.song.ctl.undo().unwrap()));
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.frame(0.016);
        rt.click(&cell_key(&rt.state, 60, 15120));
        rt.frame(0.016);
        assert_eq!(note_shape(&rt.state, 60, 15120), Some((240, 240)));
        Ok(())
    }

    #[test]
    fn drawn_notes_respect_the_placed_end_and_report_refusal_or_trim() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        rt.frame(0.);
        let source = current(&rt.state).unwrap().clone();
        rt.state.song.ctl.trim_clip(
            source.id(),
            rizz_core::edit::TrimEdge::End,
            600 - source.length().get(),
        )?;
        rt.frame(0.016);
        let original = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        let cell = |tick| rt.find(&cell_key(&rt.state, 60, tick)).unwrap();
        let (first, outside, last) = (cell(0), cell(720), cell(960));
        rt.click(&cell_key(&rt.state, 60, 720));
        rt.frame(0.016);
        assert!(rt.state.notice.contains("outside the clip"));
        for start in [outside, first] {
            rt.state.notice.clear();
            rt.pointer_down(start.0, start.1);
            rt.frame(0.016);
            rt.pointer_move(last.0, last.1);
            rt.frame(0.016);
            rt.pointer_up(last.0, last.1);
            rt.frame(0.016);
            if start == outside {
                assert!(rt.state.notice.contains("outside the clip"));
                assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
                assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
            }
        }
        assert!(rt.state.notice.contains("trimmed"));
        assert_eq!(note_shape(&rt.state, 60, 0), Some((600, 240)));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn click_without_a_sweep_adds_a_single_step_note() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        rt.frame(0.0);
        let before = grid_len(&rt.state);
        rt.click(&cell_key(&rt.state, 60, 0));
        rt.frame(0.016);
        assert_eq!(grid_len(&rt.state), before + 1);
        let (duration, step) = note_shape(&rt.state, 60, 0).expect("note");
        assert_eq!(duration, step);
        Ok(())
    }

    #[test]
    fn toolbar_is_one_keyboard_stop_and_items_stay_named() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        rt.frame(0.0);
        let elements = rt.elements();
        // Exactly the composite container is focusable — every named toolbar
        // control stays in the tree but is never an independent stop.
        assert!(
            elements
                .iter()
                .any(|e| e.key.as_deref() == Some("notes-toolbar") && e.focusable),
            "the composite container is the one toolbar stop"
        );
        for key in [
            "notes-import",
            "notes-new",
            "notes-export",
            "notes-prev-bar",
            GRID_OPTIONS,
            "notes-pattern-0",
            "notes-choose-0",
            STEP_MODE,
            BAR_OPTIONS,
        ] {
            let item = elements
                .iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("{key} stays present by name"));
            assert!(!item.focusable, "{key} is not an independent tab stop");
        }
        // Button roles identify controls; notes-* also names passive roll
        // targets. Look across the whole editor to catch escaped buttons.
        let composite = elements
            .iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some("notes-toolbar"))
            .expect("composite present");
        assert_eq!(composite.role, "toolbar");
        let prefix = format!("{}/", composite.path);
        let mut tree = Vec::new();
        for item in elements.iter().filter(|e| !e.exiting) {
            let inside = item.path.starts_with(&prefix);
            assert!(
                !inside || !item.focusable,
                "extra toolbar stop: {}",
                item.path
            );
            if item.role == "button" {
                let key = item.key.clone().expect("every button needs a stable key");
                assert!(inside, "{key} escaped the toolbar: {}", item.path);
                tree.push(key);
            }
        }
        // Compare sorted lists rather than sets so duplicates also fail.
        let mut model: Vec<_> = toolbar_model(&rt.state)
            .into_iter()
            .map(|(key, _)| key)
            .collect();
        model.sort();
        tree.sort();
        assert_eq!(model, tree, "model and tree agree on the toolbar controls");
        Ok(())
    }

    #[test]
    fn named_ruler_ticks_are_passive_bar_beat_labels_in_the_editor() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        rt.frame(0.);
        let elements = rt.elements();
        let editor = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("notes-editor"))
            .unwrap();
        let prefix = format!("{}/", editor.path);
        let mut ruler = Vec::new();
        for item in elements.iter().filter(|e| !e.exiting) {
            let Some(tick) = item
                .key
                .as_deref()
                .and_then(|key| key.strip_prefix("notes-ruler-"))
            else {
                continue;
            };
            assert!(item.path.starts_with(&prefix), "{}", item.path);
            assert!(!item.focusable);
            assert_eq!(item.role, "text");
            ruler.push((
                tick.parse::<i64>()?,
                item.text.clone().expect("beat caption"),
            ));
        }
        ruler.sort();
        // The initial four-bar Night Market viewport fits every beat at 1100 px.
        let expected: Vec<_> = (0..16)
            .map(|beat| (beat * 960_i64, format!("{}.{}", beat / 4 + 1, beat % 4 + 1)))
            .collect();
        assert_eq!(ruler, expected);
        Ok(())
    }

    #[test]
    fn toolbar_arrows_rove_and_enter_activates() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        rt.frame(0.0);
        rt.update(|_, tx| tx.focus("notes-toolbar", true));
        rt.frame(0.016);
        assert_eq!(focused_key(&rt).as_deref(), Some("notes-toolbar"));
        // The initial cursor is the first enabled control.
        assert_eq!(
            rt.state
                .notes
                .toolbar_cursor
                .as_deref()
                .or(Some("notes-import")),
            Some("notes-import")
        );
        // Right roves to the next enabled control in spatial order.
        key(&mut rt, rune::Key::Right);
        assert_eq!(
            rt.state.notes.toolbar_cursor.as_deref(),
            Some("notes-export"),
            "Right moves one step through the spatial order"
        );
        key(&mut rt, rune::Key::Right);
        assert_eq!(rt.state.notes.toolbar_cursor.as_deref(), Some("notes-new"));
        key(&mut rt, rune::Key::Left);
        assert_eq!(
            rt.state.notes.toolbar_cursor.as_deref(),
            Some("notes-export"),
            "Left moves back"
        );
        // Focus stays on the composite container the whole time.
        assert_eq!(focused_key(&rt).as_deref(), Some("notes-toolbar"));
        // Open the divisions before roving to the 1/16 control.
        rt.state.notes.toolbar_cursor = Some(GRID_OPTIONS.into());
        key(&mut rt, rune::Key::Enter);
        assert!(rt.find("notes-grid-240").is_some());
        rt.state.notes.toolbar_cursor = Some("notes-grid-240".to_owned());
        rt.frame(0.016);
        key(&mut rt, rune::Key::Enter);
        let clip = &rt.state.song.doc().tracks()[rt.state.track].clips()[rt.state.clip];
        let grid = Controller::midi_grid(clip).expect("midi clip");
        assert_eq!(grid.step, 240, "Enter performs the control's action");
        Ok(())
    }

    #[test]
    fn click_then_arrows_and_enter_stay_in_sync() -> anyhow::Result<()> {
        // Linux review 7814108354: after clicking a Notes control, Right then
        // Enter must reach the intended control exactly once.
        let mut rt = studio_runtime()?;
        rt.frame(0.0);
        // The fixture clip fits the default four-bar viewport exactly, so
        // bar scrolling only exists once the view is zoomed in.
        rt.click("notes-zoom-in");
        rt.frame(0.016);
        let before = rt.state.notes.window;
        rt.click("notes-next-bar");
        rt.frame(0.016);
        assert_eq!(
            rt.state.notes.toolbar_cursor.as_deref(),
            Some("notes-next-bar"),
            "the click publishes the cursor"
        );
        assert_ne!(rt.state.notes.window, before, "the click activates once");
        let after_click = rt.state.notes.window;
        // Keyboard takes over from the clicked position: Right roves exactly
        // one step past it, Enter activates that control exactly once.
        rt.update(|_, tx| tx.focus("notes-toolbar", true));
        rt.frame(0.016);
        key(&mut rt, rune::Key::Right);
        assert_eq!(
            rt.state.notes.toolbar_cursor.as_deref(),
            Some("notes-down"),
            "Right continues from the clicked control, not the start"
        );
        key(&mut rt, rune::Key::Enter);
        let window = rt.state.notes.window.expect("window set");
        let clicked = after_click.expect("window set by click");
        assert_eq!(
            window.bar, clicked.bar,
            "same bar: Enter did not re-fire the click"
        );
        assert_eq!(
            window.low + 12,
            clicked.low,
            "one Enter activation moves the octave down exactly once"
        );
        Ok(())
    }

    #[test]
    fn toolbar_cursor_follows_pointer_presses() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        rt.frame(0.0);
        rt.click(GRID_OPTIONS);
        rt.frame(0.016);
        rt.click("notes-grid-120");
        rt.frame(0.016);
        assert_eq!(
            rt.state.notes.toolbar_cursor.as_deref(),
            Some("notes-grid-120"),
            "pressing an item publishes it as the keyboard cursor"
        );
        let clip = &rt.state.song.doc().tracks()[rt.state.track].clips()[rt.state.clip];
        let grid = Controller::midi_grid(clip).expect("midi clip");
        assert_eq!(grid.step, 120, "pointer behavior is unchanged");
        Ok(())
    }

    #[test]
    fn the_whole_editor_costs_exactly_two_keyboard_stops() -> anyhow::Result<()> {
        let mut rt = studio_runtime()?;
        rt.frame(0.0);
        let total = rt.elements().into_iter().filter(|e| e.focusable).count();
        assert_eq!(
            total, 2,
            "the notes editor is exactly two keyboard stops: the toolbar composite and the piano-roll grid"
        );
        Ok(())
    }

    pub(super) fn studio_runtime_sized(w: f32, h: f32) -> anyhow::Result<Runtime<Studio>> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/night-market/Night Market.rizz.json");
        let song = crate::Score::load(&path, true)?;
        Ok(Runtime::new(
            Studio::new(song),
            |s, cx: &mut Cx<Studio>| {
                let (w, h) = cx.window_size();
                let p = Palette::new(s.style, w, h, 1.);
                view(s, &p, w, h)
            },
            (w, h),
            Env::new(true, 1.),
        ))
    }

    #[test]
    fn new_clip_length_chooser_appends_only_on_activation() -> anyhow::Result<()> {
        // Appending creates fallback audio beside the project. Use a fresh
        // empty track rather than writing into the shared example fixture.
        let folder =
            std::env::temp_dir().join(format!("rune-notes-length-{}", rizz_core::ProjectId::new()));
        std::fs::create_dir(&folder)?;
        let path = folder.join("Song.rizz");
        Controller::create(&path)?;
        let mut s = Studio::new(crate::Score::load(&path, true)?);
        s.switch(Page::Notes);
        let mut rt = Runtime::new(s, crate::view, (1100., 620.), Env::new(true, 1.));
        rt.frame(0.);
        let mut start = 0;
        for (index, bars) in [1, 4, 8, 16].into_iter().enumerate() {
            let before = rt.state.song.doc().clone();
            if bars == 4 {
                // From append, open the chooser, move from 1 to 4, choose
                // it and return to append. Choosing never edits the clip.
                rt.update(|_, tx| tx.focus("notes-toolbar", true));
                rt.frame(0.016);
                key(&mut rt, rune::Key::Right);
                key(&mut rt, rune::Key::Enter);
                assert_eq!(
                    rt.state.notes.toolbar_cursor.as_deref(),
                    Some("notes-new-bars-1")
                );
                key(&mut rt, rune::Key::Right);
                key(&mut rt, rune::Key::Enter);
                assert_eq!(rt.state.notes.toolbar_cursor.as_deref(), Some(BAR_OPTIONS));
                key(&mut rt, rune::Key::Left);
                assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
                key(&mut rt, rune::Key::Enter);
            } else {
                if bars != 1 {
                    rt.click(BAR_OPTIONS);
                    rt.frame(0.016);
                    rt.click(&format!("notes-new-bars-{bars}"));
                    rt.frame(0.016);
                    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
                }
                rt.click("notes-new");
                rt.frame(0.016);
            }
            assert_eq!(
                rt.state.song.doc().tracks()[0].clips().len(),
                index + 1,
                "{}",
                rt.state.notice
            );
            let clip = current(&rt.state).unwrap();
            let grid = Controller::midi_grid(clip)?;
            assert_eq!(grid.bars, bars);
            assert!(grid.notes.is_empty());
            assert_eq!(clip.start().get(), start);
            start += bars * 3840;
            assert_eq!(clip.end().get(), start);
        }
        assert!(rt.state.song.ctl.undo()?);
        assert_eq!(rt.state.song.doc().tracks()[0].clips().len(), 3);
        drop(rt);
        std::fs::remove_dir_all(folder)?;
        Ok(())
    }

    #[test]
    fn compact_roll_cues_count_hidden_attacks_in_the_scrolled_bars() -> anyhow::Result<()> {
        let mut rt = studio_runtime_sized(640., 133.)?;
        rt.frame(0.);
        let before = rt.state.song.doc().clone();
        let visible = |rt: &Runtime<Studio>, text: &str| {
            rt.elements()
                .iter()
                .any(|e| !e.exiting && e.text.as_deref() == Some(text))
        };
        for _ in 0..2 {
            rt.click("notes-zoom-in");
            rt.frame(0.016);
        }
        // In bar one only the C#5 attack is above C4–B4. Its sustain
        // crosses several cells but must contribute exactly once.
        assert!(visible(&rt, "C4"));
        assert!(visible(&rt, "↑ Oct 1"));
        rt.click("notes-up");
        rt.frame(0.016);
        assert!(visible(&rt, "C5"));
        assert!(visible(&rt, "↓ Oct 5"));
        assert!(rt.find(&cell_key(&rt.state, 73, 960)).is_some());
        rt.click("notes-next-bar");
        rt.frame(0.016);
        assert!(visible(&rt, "‹ Bar 6"));
        assert!(visible(&rt, "↓ Oct 3"));
        rt.click("notes-down");
        rt.frame(0.016);
        assert!(visible(&rt, "↓ Oct"));
        assert!(rt.find(&cell_key(&rt.state, 68, 3840)).is_some());
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn viewport_scrolls_zooms_through_sixteen_bars_preserving_gestures() -> anyhow::Result<()> {
        use midly::{
            Format, Header, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind,
        };
        // A sixteen-bar clip through the real import path, with anchor notes
        // placed so every viewport position has a distinct oracle. SMF ticks
        // map 1:1 at the project PPQ.
        let folder =
            std::env::temp_dir().join(format!("rune-notes-roll-{}", rizz_core::ProjectId::new()));
        std::fs::create_dir(&folder)?;
        let path = folder.join("Song.rizz");
        crate::Controller::create(&path)?;
        let mut s = Studio::new(crate::score::Score::load(&path, true)?);
        let track = s.song.doc().tracks()[0].id();
        let mut events: Vec<(i64, u8, u8, bool)> = Vec::new();
        for (key, start, duration) in [
            (60u8, 0i64, 240i64),      // bar 1 first column: anchor + stroke target
            (62, BAR, 240),            // bar 2 first column: stroke target
            (96, 240, 240),            // bar 1, three octaves up: vertical scroll target
            (64, 12 * BAR, 240),       // bar 13 boundary: cross-bar drag target
            (60, 15 * BAR + 240, 240), // bar 16: end-of-clip verification
        ] {
            events.push((start, key, 100, true));
            events.push((start + duration, key, 0, false));
        }
        events.sort_by_key(|e| e.0);
        let mut smf = Smf::new(Header::new(
            Format::SingleTrack,
            Timing::Metrical((PPQ as u16).into()),
        ));
        let mut prev = 0;
        let mut track_events: Vec<TrackEvent> = events
            .iter()
            .map(|&(tick, key, vel, on)| {
                let delta = ((tick - prev) as u32).into();
                prev = tick;
                TrackEvent {
                    delta,
                    kind: TrackEventKind::Midi {
                        channel: 0.into(),
                        message: if on {
                            MidiMessage::NoteOn {
                                key: key.into(),
                                vel: vel.into(),
                            }
                        } else {
                            MidiMessage::NoteOff {
                                key: key.into(),
                                vel: 0.into(),
                            }
                        },
                    },
                }
            })
            .collect();
        track_events.push(TrackEvent {
            delta: 0u32.into(),
            kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
        });
        smf.tracks.push(track_events);
        let midi = folder.join("sixteen.mid");
        let mut bytes = vec![];
        smf.write_std(&mut bytes)?;
        std::fs::write(&midi, &bytes)?;
        let imported = s.song.ctl.import_midi(track, &midi)?;
        let index = s.song.doc().tracks()[0]
            .clips()
            .iter()
            .position(|c| c.id() == imported)
            .expect("imported clip");
        s.select_clip(0, index);
        s.switch(Page::Notes);
        let mut rt = Runtime::new(s, crate::view, (1100., 620.), Env::new(true, 1.));
        rt.frame(0.0);
        rt.frame(0.016);
        let cell = |key: u8, tick: i64| format!("notes-cell-{imported}-{key}-{tick}");
        let window = |rt: &Runtime<Studio>| {
            let clip = rt.state.song.doc().tracks()[0].clips()[index].clone();
            let g = Controller::midi_grid(&clip).expect("midi clip");
            viewport(&rt.state, &clip, &g)
        };
        let grid = |rt: &Runtime<Studio>| {
            Controller::midi_grid(&rt.state.song.doc().tracks()[0].clips()[index])
                .expect("midi clip")
        };
        assert_eq!(grid(&rt).bars, 16, "the import builds a sixteen-bar clip");

        // Canonical opening viewport: four bars and three octaves anchored
        // on the first note. Everything outside the slice is absent.
        let vp = window(&rt);
        assert_eq!((vp.bar, vp.zoom, vp.low), (0, 4, 60), "opening viewport");
        assert!(rt.find(&cell(60, 0)).is_some(), "bar-1 note visible");
        assert!(
            rt.find(&cell(96, 240)).is_none(),
            "three octaves up is outside"
        );
        assert!(rt.find(&cell(64, 12 * BAR)).is_none(), "bar 13 is outside");
        assert_eq!(grid(&rt).notes.len(), 5);

        // Vertical scrolling moves one octave per press without snapping:
        // the high note enters exactly after one octave scroll while the
        // lowest rows leave the slice.
        let rows = visible_rows(&rt.state);
        let mut presses = 0;
        let mut last = window(&rt).low;
        while rt.find(&cell(96, 240)).is_none() && presses < 4 {
            rt.click("notes-up");
            rt.frame(0.016);
            presses += 1;
            let low = window(&rt).low;
            assert_eq!(low, last + 12, "one octave per press");
            last = low;
        }
        assert!(
            rt.find(&cell(96, 240)).is_some() && last + rows > 96,
            "high note scrolled in after {presses} octave presses"
        );
        assert!(rt.find(&cell(60, 0)).is_none(), "lowest row scrolled out");
        for _ in 0..presses {
            rt.click("notes-down");
            rt.frame(0.016);
        }
        assert_eq!(window(&rt).low, 60);
        assert!(rt.find(&cell(60, 0)).is_some(), "scrolling back restores");

        // Zoom steps the visible bars through the canonical powers of two
        // and the grid's column count follows exactly.
        let cells = |rt: &Runtime<Studio>| {
            rt.elements()
                .into_iter()
                .filter(|e| {
                    !e.exiting
                        && e.key
                            .as_deref()
                            .is_some_and(|k| k.starts_with("notes-cell-"))
                })
                .count()
        };
        let rows = visible_rows(&rt.state) as usize;
        let wide = cells(&rt);
        assert_eq!(wide, rows * 64, "four bars at sixteen columns each");
        rt.click("notes-zoom-in");
        rt.frame(0.016);
        assert_eq!(window(&rt).zoom, 2);
        assert_eq!(cells(&rt), rows * 32, "zoom-in halves the columns");
        assert!(rt.find(&cell(64, 12 * BAR)).is_none());
        rt.click("notes-zoom-in");
        rt.click("notes-zoom-out");
        rt.click("notes-zoom-out");
        rt.frame(0.016);
        assert_eq!(window(&rt).zoom, 4, "zoom round-trips through the steps");

        // The wheel contract mirrors the arrangement: Ctrl wheel zooms in
        // place, plain wheel scrolls keys.
        let grid_rect = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("notes-grid"))
            .expect("grid")
            .rect;
        let (gx, gy) = (
            grid_rect[0] + grid_rect[2] / 2.,
            grid_rect[1] + grid_rect[3] / 2.,
        );
        rt.wheel_event(rune::WheelEvent::new(0., 120.).at(gx, gy).mods(rune::Mods {
            ctrl: true,
            ..Default::default()
        }));
        rt.frame(0.016);
        assert_eq!(window(&rt).zoom, 2, "Ctrl wheel zooms in one step");
        rt.wheel_event(
            rune::WheelEvent::new(0., -120.)
                .at(gx, gy)
                .mods(rune::Mods {
                    ctrl: true,
                    ..Default::default()
                }),
        );
        rt.frame(0.016);
        assert_eq!(window(&rt).zoom, 4, "Ctrl wheel back zooms out");
        rt.wheel_event(rune::WheelEvent::new(0., -120.).at(gx, gy));
        rt.frame(0.016);
        assert!(
            window(&rt).low < 60,
            "plain wheel scrolls keys smoothly: low {}",
            window(&rt).low
        );
        rt.wheel_event(rune::WheelEvent::new(0., 120.).at(gx, gy));
        rt.frame(0.016);
        assert_eq!(window(&rt).low, 60, "wheel scrolling reverses exactly");

        // Bar scrolling moves exactly one bar per press and clamps at the
        // end of the clip: bar 12 is the last position showing bar 16.
        for _ in 0..12 {
            rt.click("notes-next-bar");
            rt.frame(0.016);
        }
        assert_eq!(window(&rt).bar, 12, "twelve presses scroll twelve bars");
        assert!(
            rt.find(&cell(60, 15 * BAR + 240)).is_some(),
            "bar 16 visible at the clamped end position"
        );
        let end_cells = cells(&rt);
        rt.click("notes-next-bar");
        rt.frame(0.016);
        assert_eq!(
            (window(&rt).bar, cells(&rt)),
            (12, end_cells),
            "the end of the clip clamps scrolling"
        );

        // Cross-bar move: drag the bar-13 note twenty columns right, across
        // the bar 14 line. The move stays snapped to the grid step.
        let from = rt.find(&cell(64, 12 * BAR)).expect("drag source cell");
        let to = rt
            .find(&cell(64, 12 * BAR + 20 * 240))
            .expect("drag target cell");
        rt.pointer_down(from.0, from.1);
        rt.frame(0.016);
        rt.pointer_move((from.0 + to.0) / 2., from.1);
        rt.frame(0.016);
        rt.pointer_move(to.0, to.1);
        rt.frame(0.016);
        rt.pointer_up(to.0, to.1);
        rt.frame(0.016);
        let moved = grid(&rt)
            .notes
            .iter()
            .find(|n| n.key == 64)
            .copied()
            .expect("the dragged note");
        assert_eq!(
            (moved.start, moved.duration),
            (12 * BAR + 20 * 240, 240),
            "the move crosses the bar line exactly on the grid"
        );
        assert!(rt.state.song.ctl.undo()?, "the move is one undoable edit");
        assert_eq!(
            grid(&rt)
                .notes
                .iter()
                .find(|n| n.key == 64)
                .map(|n| n.start),
            Some(12 * BAR),
            "undo restores the pre-drag position"
        );

        // Keyboard navigation reveals offscreen notes: Home selects the
        // first note and the viewport scrolls back to bar 1 on its own.
        rt.click(&cell(64, 12 * BAR));
        rt.frame(0.016);
        key(&mut rt, rune::Key::Home);
        rt.frame(0.016);
        assert_eq!(
            window(&rt).bar,
            0,
            "Home reveals the first note at bar 1 without a manual scroll"
        );
        // End reveals the last note, jumping the viewport to the final bars.
        key(&mut rt, rune::Key::End);
        rt.frame(0.016);
        let end_vp = window(&rt);
        assert!(
            end_vp.bar + end_vp.zoom >= 16 && end_vp.bar > 0,
            "End reveals bar 16: {end_vp:?}"
        );
        assert!(rt.find(&cell(60, 15 * BAR + 240)).is_some());

        // Velocity strokes paint across bar lines: one sweep over the bar
        // 1/2 boundary retargets the attacks of both bars in one edit.
        key(&mut rt, rune::Key::Home);
        rt.frame(0.016);
        let lane = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("notes-velocity-lane"))
            .expect("velocity lane")
            .rect;
        let vis_cols = 64f32;
        let cw = lane[2] / vis_cols;
        let mid_y = lane[1] + lane[3] * 0.5;
        rt.pointer_down(lane[0] + cw * 0.5, mid_y);
        rt.frame(0.016);
        rt.pointer_move(lane[0] + cw * 8.5, mid_y);
        rt.frame(0.016);
        rt.pointer_move(lane[0] + cw * 17.5, mid_y);
        rt.frame(0.016);
        rt.pointer_up(lane[0] + cw * 17.5, mid_y);
        rt.frame(0.016);
        let velocities: Vec<Option<u8>> = [60u8, 62]
            .iter()
            .map(|k| {
                grid(&rt)
                    .notes
                    .iter()
                    .find(|n| n.key == *k)
                    .map(|n| n.velocity)
            })
            .collect();
        assert!(
            velocities[0] == velocities[1] && velocities[0] != Some(100),
            "one stroke paints both sides of the bar line: {velocities:?}"
        );
        assert!(rt.state.song.ctl.undo()?, "the stroke is one undoable edit");
        assert_eq!(
            grid(&rt)
                .notes
                .iter()
                .find(|n| n.key == 60)
                .map(|n| n.velocity),
            Some(100),
            "undo restores the imported velocity"
        );
        Ok(())
    }

    #[test]
    fn compact_heights_keep_positive_rows_and_on_panel_controls() -> anyhow::Result<()> {
        // The dock cap leaves about 209 points at a 910x512 work area and 133
        // at the 640x400 floor: rows must stay positive and every visible
        // control on the panel, whatever the size.
        for (w, h) in [
            (1050., 460.),
            (910., 209.),
            (850., 209.),
            (640., 230.),
            (640., 133.),
        ] {
            let mut rt = studio_runtime_sized(w, h)?;
            rt.frame(0.0);
            // Select a real attack: clicking the first empty cell would draw a note.
            rt.click(&cell_key(&rt.state, 64, 240));
            rt.frame(0.016);
            assert!(rt.find("notes-snap-100").is_some(), "{w}x{h}");
            let elements = rt.elements();
            let grid = elements
                .iter()
                .find(|e| e.key.as_deref() == Some("notes-grid"))
                .expect("grid present");
            assert!(
                grid.rect[3] > 0.,
                "{w}x{h}: piano-roll rows keep a positive height, got {}",
                grid.rect[3]
            );
            assert!(
                elements
                    .iter()
                    .filter(|e| e.role == "gridcell")
                    .all(|e| e.rect[2] > 0. && e.rect[3] > 0.)
            );
            if let Some(lane) = elements
                .iter()
                .find(|e| e.key.as_deref() == Some("notes-velocity-lane"))
            {
                let new_velocity = elements
                    .iter()
                    .find(|e| e.key.as_deref() == Some("notes-new-velocity-1"))
                    .unwrap();
                assert!(
                    lane.rect[1] + lane.rect[3] <= new_velocity.rect[1] + 0.5,
                    "velocity lane covers the toolbar at {w}x{h}"
                );
            }
            for e in elements
                .iter()
                .filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("notes-")))
                .filter(|e| e.role == "button")
            {
                let [x, y, ew, eh] = e.rect;
                assert!(
                    x >= -1. && x + ew <= w + 1. && y >= -1. && y + eh <= h + 1.,
                    "{w}x{h}: {:?} stays on the panel, rect {x},{y} {ew}x{eh}",
                    e.key
                );
            }
            // No two visible toolbar buttons overlap each other.
            let mut buttons: Vec<_> = elements
                .iter()
                .filter(|e| e.role == "button")
                .filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("notes-")))
                .map(|e| (e.key.clone().unwrap(), e.rect))
                .collect();
            buttons.sort_by(|a, b| a.0.cmp(&b.0));
            for i in 0..buttons.len() {
                for j in i + 1..buttons.len() {
                    let (ka, [ax, ay, aw, ah]) = (&buttons[i].0, buttons[i].1);
                    let (kb, [bx, by, bw, bh]) = (&buttons[j].0, buttons[j].1);
                    let overlap = ax.min(ax + aw).max(bx.min(bx + bw));
                    let x_overlap = (ax + aw).min(bx + bw) - ax.max(bx);
                    let y_overlap = (ay + ah).min(by + bh) - ay.max(by);
                    let _ = overlap;
                    assert!(
                        x_overlap <= 0.5 || y_overlap <= 0.5,
                        "{w}x{h}: {ka} and {kb} do not overlap"
                    );
                }
            }
        }
        Ok(())
    }

    fn step_runtime() -> anyhow::Result<Runtime<Studio>> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/night-market/Night Market.rizz.json");
        let song = crate::Score::load(&path, true)?;
        let mut studio = Studio::new(song);
        studio.notes.step_open = true;
        Ok(Runtime::new(
            studio,
            |s, _: &mut Cx<Studio>| {
                let p = Palette::new(s.style, 1920., 1080., 1.);
                view(s, &p, 1920., 1080.)
            },
            (1920., 1080.),
            Env::new(true, 1.),
        ))
    }

    #[test]
    fn direct_step_options_rove_without_writing_and_compact_still_cycles() -> anyhow::Result<()> {
        // At 1920×1080 the automatic UI scale leaves only 1529 logical points.
        // Exercise the direct controls above their 1700-point breakpoint.
        let mut rt = studio_runtime_sized(2560., 1080.)?;
        rt.frame(0.);
        rt.click(STEP_MODE);
        rt.frame(0.016);
        assert!(rt.state.notes.tiers.get().direct_step);
        let before = rt.state.song.doc().clone();
        rt.click("notes-pick-minor");
        rt.frame(0.016);
        rt.click("notes-pick-half");
        rt.frame(0.016);
        assert!(rt.state.notes.stamp == Stamp::Minor);
        assert_eq!(rt.state.notes.gate.ticks(480), Some(240));
        rt.update(|_, tx| tx.focus("notes-toolbar", true));
        rt.frame(0.016);
        key(&mut rt, rune::Key::Left);
        key(&mut rt, rune::Key::Enter);
        assert_eq!(rt.state.notes.gate.ticks(480), Some(360));
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        let mut right = 0.;
        for id in [
            "notes-chord",
            "notes-pick-single",
            "notes-pick-major",
            "notes-pick-minor",
            "notes-pick-seventh",
            "notes-step-gate",
            "notes-pick-full",
            "notes-pick-three-quarter",
            "notes-pick-half",
            "notes-inversion",
            "notes-octave-down",
            "notes-octave-up",
            progression::BUTTON,
            "notes-new-velocity--10",
        ] {
            let rect = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(id) && !e.exiting)
                .unwrap()
                .rect;
            assert!(rect[0] >= right, "overlap at {id}");
            right = rect[0] + rect[2];
        }
        let mut compact = studio_runtime_sized(1200., 620.)?;
        compact.frame(0.);
        compact.click(STEP_MODE);
        compact.frame(0.016);
        assert!(compact.find("notes-pick-minor").is_none());
        compact.click("notes-chord");
        compact.frame(0.016);
        compact.click("notes-step-gate");
        compact.frame(0.016);
        assert!(compact.state.notes.stamp == Stamp::Major);
        assert!(compact.state.notes.gate == Gate::ThreeQuarter);
        Ok(())
    }

    fn step_grid(s: &Studio) -> rizzdaw_rune::controller::Grid {
        Controller::midi_grid(&s.song.doc().tracks()[s.track].clips()[s.clip]).expect("midi clip")
    }

    #[test]
    fn trimmed_ruler_uses_source_coordinates_and_does_not_block_selection() -> anyhow::Result<()> {
        for (width, height) in [(850., 480.), (1100., 620.), (1920., 1080.), (2560., 1440.)] {
            let mut rt = studio_runtime_sized(width, height)?;
            let id = current(&rt.state).unwrap().id();
            rt.frame(0.);
            assert!(rt.find("roll-trim-rail").is_none());
            // A direct controller edit after the first frame doesn't dirty
            // Rune's retained view. Publish both changes in one UI update.
            rt.update(|s, _| {
                s.song
                    .ctl
                    .trim_clip(id, rizz_core::edit::TrimEdge::End, -7680)
                    .unwrap();
                s.song.ctl.slip_clip(id, 3840).unwrap();
            });
            let original = rt.state.song.doc().clone();
            rt.frame(0.016);
            let rect = |key: &str| {
                rt.elements()
                    .into_iter()
                    .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                    .unwrap_or_else(|| panic!("missing {key} at {width}x{height}"))
                    .rect
            };
            let [left, y, w, h] = rect("roll-trim-rail");
            let [x, top, played, _] = rect("roll-played-span");
            assert!((x - left - w / 4.).abs() < 1.1 && (played - w / 2.).abs() < 1.1);
            assert_eq!(top, y);
            assert!(top + h <= rect("notes-grid")[1] + 1.);
            rt.click(&cell_key(&rt.state, 64, 240));
            rt.frame(0.016);
            assert_eq!(
                selected_note_index(&rt.state, current(&rt.state).unwrap()),
                Some(0)
            );
            assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
        }
        Ok(())
    }

    #[test]
    fn select_placement_preserves_archives_and_exposes_hidden_primary() -> anyhow::Result<()> {
        let mut rt = step_runtime()?;
        let clip = current(&rt.state).unwrap().clone();
        let notes = step_grid(&rt.state).notes;
        let choose = |rt: &mut Runtime<Studio>, command| {
            rt.update(|_, tx| tx.focus("notes-grid", true));
            rt.frame(0.016);
            let event = rune::KeyEvent {
                key: rune::Key::Command(command),
                mods: rune::Mods {
                    ctrl: true,
                    cmd: true,
                    shift: true,
                    ..Default::default()
                },
            };
            rt.key(event.clone());
            rt.key_up(event);
            rt.frame(0.016);
            batch::indices(&rt.state, current(&rt.state).unwrap())
        };
        rt.frame(0.);
        assert_eq!(choose(&mut rt, 'a').len(), notes.len());
        assert!(choose(&mut rt, 't').is_empty());
        rt.state.song.ctl.trim_clip(
            clip.id(),
            rizz_core::edit::TrimEdge::End,
            913 - clip.length().get(),
        )?;
        let trimmed = rt.state.song.doc().clone();
        assert_eq!(choose(&mut rt, 'a'), [0, 1]);
        assert_eq!(choose(&mut rt, 't'), (1..notes.len()).collect::<Vec<_>>());
        assert!(rt.state.notice.contains("1 shortened"));
        assert!(Arc::ptr_eq(&trimmed, rt.state.song.doc()));
        // Slip the entire first note out. The shortened second note is no
        // longer the first edge, and Enter must not seek to the hidden one.
        rt.state.song.ctl.slip_clip(clip.id(), 800)?;
        let slipped = rt.state.song.doc().clone();
        assert_eq!(choose(&mut rt, 'a'), [1, 2, 3]);
        let edges = choose(&mut rt, 't');
        assert_eq!(
            edges,
            (0..notes.len()).filter(|&i| i != 2).collect::<Vec<_>>()
        );
        assert_eq!(
            selected_note_index(&rt.state, current(&rt.state).unwrap()),
            Some(0)
        );
        key(&mut rt, rune::Key::Enter);
        assert!(rt.state.notice.contains("outside the played clip"));
        assert!(Arc::ptr_eq(&slipped, rt.state.song.doc()));
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&trimmed, rt.state.song.doc()));
        assert_eq!(step_grid(&rt.state).notes, notes);
        Ok(())
    }

    #[test]
    fn roll_release_follows_the_played_sample_window_and_preserves_the_recipe() -> anyhow::Result<()>
    {
        let mut rt = step_runtime()?;
        let clip = current(&rt.state).unwrap().clone();
        let grid = step_grid(&rt.state);
        let note = grid.notes[0];
        assert_eq!(
            release_readout(&rt.state, &clip, note).0,
            "Off 600 · 187.5 ms · song 15960"
        );
        rt.state
            .song
            .ctl
            .trim_clip(clip.id(), rizz_core::edit::TrimEdge::End, -480)?;
        rt.state.song.ctl.slip_clip(clip.id(), 360)?;
        let slipped = current(&rt.state).unwrap().clone();
        let before = rt.state.song.doc().clone();
        let (face, detail) = release_readout(&rt.state, &slipped, note);
        assert_eq!(face, "Off 600 · cut · 125.0 ms · song 15600");
        assert!(detail.contains("6000 frames") && detail.contains("end frame 390000"));
        let hidden = MidiNote {
            duration: 120,
            ..note
        };
        assert_eq!(
            release_readout(&rt.state, &slipped, hidden).0,
            "Off 360 · hidden"
        );
        rt.frame(0.);
        rt.click("notes-edge");
        rt.frame(0.016);
        rt.click(EDIT_MODE);
        rt.settle_all();
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("roll-release")
                    && e.text.as_deref() == Some(face.as_str()))
        );
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(step_grid(&rt.state).notes, grid.notes);
        Ok(())
    }

    #[test]
    fn roll_degrees_wrap_the_tonic_and_keep_pitches_distinct() {
        assert_eq!(degree_label(0, Scale::Chromatic, 60), None);
        assert_eq!(degree_label(6, Scale::Minor, 65).as_deref(), Some("♭1"));
        assert_eq!(degree_label(6, Scale::Minor, 66).as_deref(), Some("1"));
        assert_eq!(
            degree_label(0, Scale::Pentatonic, 65).as_deref(),
            Some("♯3")
        );
        for root in 0..12 {
            for mode in [Scale::Major, Scale::Minor, Scale::Dorian, Scale::Pentatonic] {
                let labels: std::collections::BTreeSet<_> = (0..12)
                    .filter_map(|key| degree_label(root, mode, key))
                    .collect();
                assert_eq!(labels.len(), 12);
            }
        }
    }

    #[test]
    fn trimmed_note_readout_reveals_first_conflict_without_an_edit() -> anyhow::Result<()> {
        let mut rt = step_runtime()?;
        let clip = current(&rt.state).unwrap().clone();
        let original = step_grid(&rt.state).notes;
        // 240..600 plays fully. 720..914 loses its final tick. Everything
        // else begins at or after tick 960 and remains archived.
        rt.state.song.ctl.trim_clip(
            clip.id(),
            rizz_core::edit::TrimEdge::End,
            913 - clip.length().get(),
        )?;
        rt.frame(0.);
        let after = rt.state.song.doc().clone();
        let source = current(&rt.state).unwrap();
        let report = edges(&rt.state, source, &original);
        assert_eq!(
            (report.first, report.shortened, report.hidden),
            (Some(1), 1, original.len() - 2)
        );
        assert!(rt.find("notes-edge").is_some());
        rt.click("notes-edge");
        rt.frame(0.016);
        assert_eq!(
            selected_note_index(&rt.state, current(&rt.state).unwrap()),
            Some(1)
        );
        assert!(
            rt.state.notice.contains("2 play · 1 shortened"),
            "{}",
            rt.state.notice
        );
        assert!(Arc::ptr_eq(&after, rt.state.song.doc()));
        assert!(rt.state.song.ctl.undo()?);
        rt.frame(0.016);
        assert_eq!(step_grid(&rt.state).notes, original);
        assert!(
            !toolbar_model(&rt.state)
                .iter()
                .any(|(key, _)| key == "notes-edge")
        );
        Ok(())
    }

    #[test]
    fn note_count_readout_tracks_selection_delete_and_undo() -> anyhow::Result<()> {
        let mut rt = step_runtime()?;
        rt.frame(0.);
        let total = step_grid(&rt.state).notes.len();
        let readout = |rt: &Runtime<Studio>| {
            rt.elements()
                .into_iter()
                .filter(|e| !e.exiting)
                .filter_map(|e| e.text)
                .find(|text| text.contains("notes") && text.contains("ticks / step"))
                .expect("wide note count and step readout")
        };
        assert!(readout(&rt).contains(&format!("{total} notes")));
        assert!(!readout(&rt).contains("selected"));
        rt.click(&cell_key(&rt.state, 64, 240));
        rt.frame(0.016);
        assert!(readout(&rt).contains(&format!("{total} notes · 1 selected")));
        rt.update(|_, tx| tx.focus("notes-grid", true));
        rt.frame(0.016);
        key(&mut rt, rune::Key::Delete);
        assert!(readout(&rt).contains(&format!("{} notes", total - 1)));
        assert!(!readout(&rt).contains("selected"));
        rt.update(|s, _| assert!(s.song.ctl.undo().unwrap()));
        rt.frame(0.016);
        assert_eq!(step_grid(&rt.state).notes.len(), total);
        assert!(readout(&rt).contains(&format!("{total} notes")));
        Ok(())
    }

    /// WI-STEP-55: the step-entry strip writes exactly the configured pitch,
    /// duration and velocity at the cursor, advances by the written duration,
    /// and every insert is exactly one undo entry — by pointer and keyboard.
    #[test]
    fn step_entry_phrase_inserts_advance_and_undo_exactly() -> anyhow::Result<()> {
        let mut rt = step_runtime()?;
        rt.frame(0.);
        let before = step_grid(&rt.state).notes.len();
        let undo_before = rt.state.song.ctl.undo_stack().undo_len();
        // The strip is present with its pitch, duration, velocity and insert
        // controls, and the cursor marker is visible in the grid.
        for key in [
            "notes-step-key-down",
            "notes-step-key-up",
            "notes-step-dur-down",
            "notes-step-dur-up",
            "notes-step-insert",
        ] {
            assert!(rt.find(key).is_some(), "strip control {key} mounted");
        }
        assert!(
            rt.find("notes-step-cursor").is_some(),
            "the step cursor is visible in the grid"
        );
        // A pickup-style phrase: eighth, eighth, then a quarter a semitone
        // up — default velocity 96, default pitch 60, default duration 480.
        rt.click("notes-step-insert");
        rt.frame(0.016);
        rt.click("notes-step-insert");
        rt.frame(0.016);
        rt.click("notes-step-dur-up");
        rt.frame(0.016);
        assert_eq!(rt.state.notes.step_duration, Some(720));
        rt.click("notes-step-dur-up");
        rt.frame(0.016);
        rt.click("notes-step-key-up");
        rt.frame(0.016);
        rt.click("notes-new-velocity-10");
        rt.frame(0.016);
        // The third insert goes through the keyboard: the strip controls are
        // roving items of the toolbar composite.
        rt.update(|_, tx| tx.focus("notes-toolbar", true));
        rt.state.notes.toolbar_cursor = Some("notes-step-insert".to_owned());
        rt.frame(0.016);
        key(&mut rt, rune::Key::Enter);
        let grid = step_grid(&rt.state);
        let added = &grid.notes[before..];
        assert_eq!(added.len(), 3, "three inserts write three notes");
        assert!(
            added
                .iter()
                .any(|n| n.start == 0 && n.duration == 480 && n.key == 60 && n.velocity == 96),
            "first eighth at the cursor origin: {added:?}"
        );
        assert!(
            added
                .iter()
                .any(|n| n.start == 480 && n.duration == 480 && n.key == 60),
            "the cursor advanced by the written duration, not the grid step"
        );
        assert!(
            added
                .iter()
                .any(|n| n.start == 960 && n.duration == 960 && n.key == 61 && n.velocity == 106),
            "duration, pitch and velocity controls shape the third note: {added:?}"
        );
        assert_eq!(
            rt.state.song.ctl.undo_stack().undo_len(),
            undo_before + 3,
            "every insert is exactly one undo entry"
        );
        // Three undos revert the phrase note by note.
        for expect in [2, 1, 0] {
            assert!(rt.state.song.ctl.undo()?, "undo applies");
            let grid = step_grid(&rt.state);
            assert_eq!(grid.notes.len() - before, expect);
        }
        Ok(())
    }

    /// WI-STEP-55: the final insert may end exactly on the clip end, but the
    /// next one is visibly refused — disabled control, explicit readout, no
    /// silent skip and no partial write.
    #[test]
    fn step_entry_duration_stops_keep_keyboard_focus_and_clipped_cursor() -> anyhow::Result<()> {
        let mut rt = step_runtime()?;
        let clip = current(&rt.state).unwrap().id();
        rt.state
            .song
            .ctl
            .trim_clip(clip, rizz_core::edit::TrimEdge::End, 3800 - 4 * BAR)?;
        let before = rt.state.song.doc().clone();
        rt.state.notes.window = Some(Viewport {
            clip,
            bar: 0,
            inset: 0,
            zoom: 1,
            low: 48,
        });
        rt.state.notes.step_cursor = Some((clip, 3600));
        rt.frame(0.);
        for (control, initial, end) in [
            ("notes-step-dur-up", 960, 1440),
            ("notes-step-dur-down", 160, 120),
        ] {
            rt.update(|s, tx| {
                s.notes.toolbar_cursor = Some(control.into());
                s.notes.step_duration = Some(initial);
                tx.focus("notes-toolbar", true);
            });
            rt.frame(0.016);
            key(&mut rt, rune::Key::Enter);
            let items = toolbar_model(&rt.state);
            let index = toolbar_cursor_index(&rt.state, &items).unwrap();
            assert_eq!(items[index], (control.to_owned(), false));
            key(&mut rt, rune::Key::Enter);
            assert_eq!(rt.state.notes.step_duration, Some(end));
        }
        rt.update(|s, tx| {
            s.notes.step_duration = Some(480);
            tx.focus("notes-grid", true);
        });
        rt.frame(0.016);
        key(&mut rt, rune::Key::Text("n".into()));
        assert_eq!(rt.state.notes.step_cursor, Some((clip, 4080)));
        assert_eq!(step_tick(&rt.state, current(&rt.state).unwrap()), 3800);
        assert_eq!(rt.state.notes.window.unwrap().bar, 0);
        assert!(rt.find("notes-step-cursor").is_some());
        rt.click("notes-step-back");
        rt.settle_all();
        assert_eq!(rt.state.notes.step_cursor, Some((clip, 3600)));
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn step_entry_stops_visibly_at_clip_end_without_losing_notes() -> anyhow::Result<()> {
        let mut rt = step_runtime()?;
        rt.frame(0.);
        let before = step_grid(&rt.state).notes.len();
        let len = step_grid(&rt.state).bars * BAR;
        // Quarter notes to the exact end: len / 960 inserts, the last of
        // which ends exactly on the clip end and must still write.
        rt.click("notes-step-dur-up");
        rt.frame(0.016);
        rt.click("notes-step-dur-up");
        rt.frame(0.016);
        let writes = (len / 960) as usize;
        for _ in 1..writes {
            rt.click("notes-step-insert");
            rt.frame(0.016);
        }
        rt.update(|_, tx| tx.focus("notes-toolbar", true));
        rt.state.notes.toolbar_cursor = Some("notes-step-insert".to_owned());
        rt.frame(0.016);
        assert!(
            rt.elements()
                .iter()
                .any(|e| !e.exiting && e.key.as_deref() == Some("notes-step-ghost"))
        );
        key(&mut rt, rune::Key::Enter);
        let items = toolbar_model(&rt.state);
        let index = toolbar_cursor_index(&rt.state, &items).unwrap();
        assert_eq!(items[index], ("notes-step-insert".to_owned(), false));
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        key(&mut rt, rune::Key::Enter);
        assert_eq!(depth, rt.state.song.ctl.undo_stack().undo_len());
        let grid = step_grid(&rt.state);
        assert_eq!(
            grid.notes.len() - before,
            writes,
            "the exact-end final insert is never refused"
        );
        assert!(
            grid.notes.iter().any(|n| n.start + n.duration == len),
            "the last written note ends exactly on the clip end"
        );
        // The next insert is visibly stopped before going out of clip.
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("notes-step-insert") && e.disabled),
            "insert disables at the clip end"
        );
        assert!(
            rt.elements()
                .iter()
                .any(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t.contains("clip end"))),
            "the stop explains itself in the strip"
        );
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("notes-step-cursor") && !e.exiting),
            "the cursor line stays visible as the stop marker"
        );
        assert!(
            rt.elements()
                .iter()
                .all(|e| e.exiting || e.key.as_deref() != Some("notes-step-ghost")),
            "the ghost never promises a write that cannot fit"
        );
        let count = step_grid(&rt.state).notes.len();
        rt.click("notes-step-insert");
        rt.frame(0.016);
        assert_eq!(
            step_grid(&rt.state).notes.len(),
            count,
            "a stopped insert never silently skips or partially writes"
        );
        Ok(())
    }

    /// WI-STEP-55 reopen: step-entered notes persist exactly through save and
    /// project reopen — start, duration, key and velocity.
    #[test]
    fn step_entry_notes_survive_save_and_reopen() -> anyhow::Result<()> {
        use std::fs;
        let original = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/night-market");
        let temp = std::env::temp_dir().join(format!("rune-step-{}", rizz_core::ProjectId::new()));
        fs::create_dir(&temp)?;
        for entry in fs::read_dir(&original)? {
            let entry = entry?;
            if entry.path().is_file() {
                fs::copy(entry.path(), temp.join(entry.file_name()))?;
            }
        }
        let source = temp.join("Night Market.rizz.json");
        let song = crate::Score::load(&source, true)?;
        let mut rt = Runtime::new(
            Studio::new(song),
            |s, _: &mut Cx<Studio>| {
                let p = Palette::new(s.style, 1920., 1080., 1.);
                view(s, &p, 1920., 1080.)
            },
            (1920., 1080.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        rt.click(STEP_MODE);
        rt.frame(0.016);
        rt.click("notes-step-key-up");
        rt.frame(0.016);
        rt.click("notes-step-insert");
        rt.frame(0.016);
        rt.click("notes-step-dur-up");
        rt.frame(0.016);
        rt.click("notes-step-dur-up");
        rt.frame(0.016);
        rt.click("notes-new-velocity-10");
        rt.frame(0.016);
        rt.click("notes-step-insert");
        rt.frame(0.016);
        let edited = rt.state.song.doc().tracks()[rt.state.track].clips()[rt.state.clip].id();
        let saved = temp.join("Stepped.rizz");
        rt.state.song.ctl.save_as_verified(&saved)?;
        drop(rt);
        let reopened = crate::Score::load(&saved, true)?;
        let clip = reopened.doc().tracks()[0]
            .clips()
            .iter()
            .find(|c| c.id() == edited)
            .expect("the edited clip survives reopen");
        let grid = Controller::midi_grid(clip).expect("midi clip");
        assert!(
            grid.notes
                .iter()
                .any(|n| n.start == 0 && n.duration == 480 && n.key == 61 && n.velocity == 96),
            "the first step-entered note persists exactly: {:?}",
            grid.notes
        );
        assert!(
            grid.notes
                .iter()
                .any(|n| n.start == 480 && n.duration == 960 && n.key == 61 && n.velocity == 106),
            "the advanced cursor position persists with the note: {:?}",
            grid.notes
        );
        let _ = fs::remove_dir_all(&temp);
        Ok(())
    }
}
