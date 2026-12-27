//! Drum source editor. The current document owns all cells, including undo.
use super::{Palette, Studio};
use rizz_core::{ClipId, PPQ};
use rizz_engine::rack::Groove;
use rune::{El, Tx, el};
use std::sync::Arc;

pub struct State {
    channels: Option<usize>,
    velocity: u8,
    paint: bool,
    bank: usize,
    bar: usize,
    row: usize,
    step: usize,
    stroke: Option<Stroke>,
    pad_drag: Option<PadDrag>,
}

#[derive(Clone, Copy, PartialEq)]
struct PadOwner {
    clip: ClipId,
    selection: (usize, usize),
    pad: (usize, usize),
    revision: u64,
    page: crate::Page,
    channels: Option<usize>,
}

impl PadOwner {
    fn current(s: &Studio, clip: ClipId) -> Self {
        Self {
            clip,
            selection: (s.track, s.clip),
            pad: (s.drums.bank, s.drums.row),
            revision: s.song.ctl.document_revision(),
            page: s.page,
            channels: s.drums.channels,
        }
    }
}

struct PadDrag {
    owner: PadOwner,
    doc: std::sync::Weak<rizz_core::Document>,
    key: &'static str,
    value: f32,
}

/// A drag-paint across step cells. The value is fixed when the stroke starts:
/// Paint mode always writes the chosen velocity; Toggle mode erases when the
/// first cell held a hit and paints when it was empty, so a click and a stroke
/// over one cell always write the same value and never double-apply. Cells are
/// previewed live and published once at pointer-up inside a single undo
/// gesture; a cancelled stroke publishes nothing.
struct Stroke {
    clip: ClipId,
    value: u8,
    cells: Vec<(usize, usize)>,
    last: (usize, usize),
}

impl Stroke {
    fn enter(&mut self, pad: usize, step: usize) {
        if !self.cells.contains(&(pad, step)) {
            self.cells.push((pad, step));
        }
    }

    fn value(&self, pad: usize, step: usize) -> Option<u8> {
        self.cells.contains(&(pad, step)).then_some(self.value)
    }
}

impl Default for State {
    fn default() -> Self {
        Self {
            channels: None,
            velocity: 100,
            paint: false,
            bank: 0,
            bar: 0,
            row: 0,
            step: 0,
            stroke: None,
            pad_drag: None,
        }
    }
}

#[derive(Clone, Copy)]
struct GridContext {
    id: ClipId,
    lane: usize,
    index: usize,
    bank: usize,
    bar: usize,
    rows: usize,
}

fn step_key(pad: usize, step: usize) -> String {
    format!("drum-step-{pad}-{step}")
}

fn activate_cell(
    s: &mut Studio,
    grid: GridContext,
    pad_index: usize,
    step: usize,
    row: usize,
    col: usize,
) {
    let Some(hit) = s.song.ctl.drum_rack(grid.id).ok().and_then(|rack| {
        let pad = rack.pads.get(pad_index)?;
        let source = if pad.cycle == 0 {
            step
        } else {
            step % usize::from(pad.cycle)
        };
        Some(pad.page(source / 16)[source % 16] != 0)
    }) else {
        return;
    };
    s.select_clip(grid.lane, grid.index);
    s.drums.row = row;
    s.drums.step = col;
    let target = if s.drums.paint || !hit {
        s.drums.velocity
    } else {
        0
    };
    s.run(|ctl| ctl.set_drum_step(grid.id, pad_index, step, target));
}

fn erase_cell(
    s: &mut Studio,
    grid: GridContext,
    pad_index: usize,
    step: usize,
    row: usize,
    col: usize,
) {
    s.select_clip(grid.lane, grid.index);
    s.drums.row = row;
    s.drums.step = col;
    s.run(|ctl| ctl.set_drum_step(grid.id, pad_index, step, 0));
}

fn grid_key(s: &mut Studio, event: &rune::KeyEvent, tx: &mut Tx, grid: GridContext) -> bool {
    let rows = grid.rows;
    if event.mods.cmd || event.mods.alt || event.mods.ctrl || event.mods.logo || rows == 0 {
        return false;
    }
    let row = s.drums.row.min(rows - 1);
    let col = s.drums.step.min(15);
    let (row, col) = match event.key {
        rune::Key::Left => (row, col.saturating_sub(1)),
        rune::Key::Right => (row, (col + 1).min(15)),
        rune::Key::Up => (row.saturating_sub(1), col),
        rune::Key::Down => ((row + 1).min(rows - 1), col),
        rune::Key::Home => (row, 0),
        rune::Key::End => (row, 15),
        rune::Key::PageUp => (0, col),
        rune::Key::PageDown => (rows - 1, col),
        rune::Key::Enter => {
            let pad = grid.bank * 4 + row;
            let step = grid.bar * 16 + col;
            activate_cell(s, grid, pad, step, row, col);
            tx.instant();
            return true;
        }
        rune::Key::Delete | rune::Key::Backspace => {
            let pad = grid.bank * 4 + row;
            let step = grid.bar * 16 + col;
            erase_cell(s, grid, pad, step, row, col);
            tx.instant();
            return true;
        }
        rune::Key::Text(ref key) if key == " " => {
            let pad = grid.bank * 4 + row;
            let step = grid.bar * 16 + col;
            activate_cell(s, grid, pad, step, row, col);
            tx.instant();
            return true;
        }
        _ => return false,
    };
    if (row, col) != (s.drums.row.min(rows - 1), s.drums.step.min(15)) {
        s.drums.row = row;
        s.drums.step = col;
        tx.instant();
    }
    true
}

fn adjust(
    p: &Palette,
    key: &str,
    text: String,
    change: impl Fn(&mut Studio, i32) + Copy + 'static,
) -> El {
    let u = p.scale;
    let group = el()
        .size(170. * u, 28. * u)
        .center()
        .child(p.label(&text, 12., 650., p.accent));
    step_buttons(group, p, key, &text, change)
}

fn step_buttons(
    mut group: El,
    p: &Palette,
    key: &str,
    text: &str,
    change: impl Fn(&mut Studio, i32) + Copy + 'static,
) -> El {
    let u = p.scale;
    for (suffix, sign, delta, x) in [("down", "−", -1, 0.), ("up", "+", 1, 142.)] {
        group = group.child(
            p.control(
                &format!("drum-{key}-{suffix}"),
                sign,
                28.,
                false,
                move |s| change(s, delta),
            )
            .label(format!("{text} {sign}"))
            .absolute(x * u, 0.),
        );
    }
    group
}

fn select_beat(s: &mut Studio, lane: usize, index: usize) {
    s.drums.pad_drag = None;
    s.select_clip(lane, index);
    s.reveal_track();
    s.drums.bank = 0;
    s.drums.bar = 0;
    s.drums.row = 0;
    s.drums.step = 0;
    s.drums.stroke = None;
}

// A floating editor may still have the old selection or document mounted.
// Check again on activation, before run() can interrupt another gesture.
fn guarded<F: Fn(&mut Studio) + 'static>(s: &Studio, action: F) -> impl Fn(&mut Studio) + use<F> {
    let doc = Arc::downgrade(s.song.doc());
    let revision = s.song.ctl.document_revision();
    let selection = (s.track, s.clip);
    let channels = s.drums.channels;
    let page = s.page;
    let anchor = s.anchor;
    move |s| {
        if selection != (s.track, s.clip)
            || channels != s.drums.channels
            || (channels.is_some() && (anchor != s.anchor || page != s.page))
            || revision != s.song.ctl.document_revision()
            || !doc.ptr_eq(&Arc::downgrade(s.song.doc()))
        {
            s.notice = "Selection or project changed · choose the drum track again".into();
            return;
        }
        if s.prompt.is_some()
            || s.project_path.active()
            || s.song.ctl.plugin_changes_pending()
            || s.record.active()
            || s.midiin.active()
            || s.automation.active()
            || s.drums.stroke.is_some()
            || s.song.ctl.undo_stack().in_gesture()
        {
            s.notice = "Finish the current edit or take first".into();
            return;
        }
        // Wheel and routing previews can be live without an undo gesture.
        // Leave their controls intact so the mixer can commit on release.
        if crate::mix::busy(s) {
            s.notice = "Finish the mixer edit first".into();
            return;
        }
        if crate::forge::pending(s) || s.forge.replace.is_some() {
            s.notice = "Finish the Forge edit or print first".into();
            return;
        }
        #[cfg(all(feature = "manifold-experimental", feature = "workspace-experimental"))]
        if crate::native_part::discovery::busy(s) || crate::grain_panel::print_pending(s) {
            s.notice = "Finish the Strings edit or instrument print first".into();
            return;
        }
        #[cfg(all(
            feature = "manifold-experimental",
            not(feature = "workspace-experimental")
        ))]
        if crate::native_part::draft_pending(s) || crate::native_part::print_pending(s) {
            s.notice = "Finish the Strings edit or print first".into();
            return;
        }
        action(s);
    }
}

fn clip_start(tick: i64) -> String {
    let beat = tick.div_euclid(PPQ);
    format!(
        "{}:{}:{:03}",
        beat.div_euclid(4) + 1,
        beat.rem_euclid(4) + 1,
        tick.rem_euclid(PPQ)
    )
}

/// Chooser/palette entry. The existing inline drum buttons already have an
/// editor, so only this entry needs to request one after a successful add.
pub(super) fn create(s: &mut Studio) {
    if insert_beat(s, None) {
        s.switch(crate::Page::Drums);
    }
}

fn add_beat(s: &mut Studio, source: Option<ClipId>) {
    insert_beat(s, source);
}

fn insert_beat(s: &mut Studio, source: Option<ClipId>) -> bool {
    if !crate::tracks::can_create(s) {
        return false;
    }
    let mut created = None;
    s.run(|ctl| {
        created = Some(match source {
            Some(id) => ctl.append_drum_variation(id)?,
            None => ctl.add_drum_track()?,
        });
        Ok(())
    });
    if let Some(id) = created
        && let Some((lane, index)) =
            s.song
                .doc()
                .tracks()
                .iter()
                .enumerate()
                .find_map(|(lane, track)| {
                    track
                        .clips()
                        .iter()
                        .position(|c| c.id() == id)
                        .map(|index| (lane, index))
                })
    {
        if source.is_none() {
            crate::forge::track_added(s);
        }
        select_beat(s, lane, index);
        return true;
    }
    false
}

pub(super) fn minimum(scale: f32) -> (f32, f32) {
    (1060. * scale, 500. * scale)
}

pub fn view(s: &Studio, p: &Palette, w: f32, h: f32) -> El {
    // Keep the velocity tools, four pad rows and sound controls disjoint
    // even in a shallow dock or narrow floating editor.
    let (mw, mh) = minimum(p.scale);
    if w >= mw && h >= mh {
        return grid_view(s, p, w, h);
    }
    let (width, height) = (w.max(mw), h.max(mh));
    let mut body = grid_view(s, p, width, height).min_w(width).min_h(height);
    if width > w {
        body = rune::row()
            .size(w, height)
            .min_h(height)
            .scroll_x()
            .child(body);
    }
    if height > h {
        body = rune::col()
            .size(w, h)
            .scroll(rune::ScrollSpec::default())
            .child(body);
    }
    body
}

fn open_pattern(s: &mut Studio, lane: usize, index: usize, drums: bool) {
    s.drums.channels = None;
    if drums {
        select_beat(s, lane, index);
        s.switch(crate::Page::Drums);
    } else {
        s.select_clip(lane, index);
        s.reveal_track();
        s.switch(crate::Page::Notes);
    }
}

#[derive(Clone, Copy)]
enum Pattern {
    EmptyBar,
    DrumVariation,
    Copy,
}

fn pattern_destination(doc: &rizz_core::Document, lane: usize) -> Option<i64> {
    let bar = 4 * PPQ;
    let end = doc.tracks()[lane]
        .clips()
        .iter()
        .map(|c| c.end().get())
        .max()
        .unwrap_or(0);
    Some(end.checked_add(bar - 1)? / bar * bar)
}

fn append_pattern(s: &mut Studio, lane: usize, source: ClipId, drums: bool, action: Pattern) {
    if s.lost || s.song.ctl.extensions().newer_schema.is_some() {
        s.notice = "Restore audio and use a writable project to append patterns".into();
        return;
    }
    if !crate::tracks::can_create(s) {
        return;
    }
    let track = s.song.doc().tracks()[lane].id();
    let mut created = None;
    s.run(|ctl| {
        created = Some(match action {
            Pattern::EmptyBar => ctl.append_midi_bars(track, 1)?,
            Pattern::DrumVariation => ctl.append_drum_variation(source)?,
            Pattern::Copy => {
                // Duplicate would place the copy immediately after the source,
                // possibly on top of a later phrase. Use a private clipboard.
                let at = pattern_destination(ctl.project(), lane)
                    .ok_or_else(|| anyhow::anyhow!("Track too long"))?;
                let contents = ctl.copy_clip(source)?;
                ctl.paste_clip(&contents, track, at)?
            }
        });
        Ok(())
    });
    if let Some(id) = created
        && let Some(index) = s.song.doc().tracks()[lane]
            .clips()
            .iter()
            .position(|c| c.id() == id)
    {
        open_pattern(s, lane, index, drums);
        s.notice = format!(
            "Pattern appended at {} · Undo to remove",
            clip_start(s.anchor)
        );
    }
}

// One destination per instrument track. Prefer the current clip, then the
// closest editable span to the arrangement anchor, never the playhead.
fn channels(s: &Studio, p: &Palette, mut panel: El, requested: usize) -> El {
    const ROWS: usize = 10;
    let u = p.scale;
    let mut targets = Vec::new();
    for (lane, track) in s.song.doc().tracks().iter().enumerate() {
        let mut clips: Vec<_> = track.clips().iter().enumerate().collect();
        clips.sort_by_key(|(index, c)| {
            let start = c.start().get();
            let end = c.end().get().saturating_sub(1).max(start);
            (
                (lane, *index) != (s.track, s.clip),
                s.anchor.abs_diff(s.anchor.clamp(start, end)),
                s.anchor.abs_diff(start),
            )
        });
        for (index, clip) in clips {
            let Some(json) = clip.passthrough().as_json() else {
                continue;
            };
            let drums = json.contains("\"org.rizzdaw.rack\"");
            let editable = if drums {
                s.song.ctl.drum_rack(clip.id()).is_ok()
            } else {
                crate::Controller::editable_midi_grid(track, clip).is_ok()
            };
            if !editable {
                continue;
            }
            targets.push((lane, index, drums));
            break;
        }
    }
    let pages = targets.len().div_ceil(ROWS).max(1);
    let page = requested.min(pages - 1);
    panel = panel
        .child(
            p.control_tx(
                "drum-channels-close",
                "Back to steps",
                120.,
                false,
                |s, tx| {
                    s.drums.channels = None;
                    tx.focus("drum-channels", true);
                },
            )
            .press_on_return()
            .on_mount(|_: &mut Studio, tx| tx.focus("drum-channels-close", true))
            .absolute(20. * u, 14. * u),
        )
        .child(
            p.label(
                format!("Editable channels · {} / {pages}", page + 1),
                14.,
                700.,
                p.ink,
            )
            .absolute(160. * u, 20. * u),
        );
    if targets.is_empty() {
        return panel.child(
            p.label("No editable drums or MIDI patterns", 14., 600., p.dim)
                .absolute(20. * u, 64. * u),
        );
    }
    if pages > 1 {
        for (key, name, x, to) in [
            (
                "prev",
                "Previous channels",
                410.,
                (page + pages - 1) % pages,
            ),
            ("next", "Next channels", 570., (page + 1) % pages),
        ] {
            panel = panel.child(
                p.control(
                    &format!("drum-channels-{key}"),
                    name,
                    150.,
                    false,
                    guarded(s, move |s| s.drums.channels = Some(to)),
                )
                .absolute(x * u, 14. * u),
            );
        }
    }
    for (row, &(lane, index, drums)) in targets.iter().skip(page * ROWS).take(ROWS).enumerate() {
        let track = &s.song.doc().tracks()[lane];
        let clip = &track.clips()[index];
        let id = clip.id();
        let editor = if drums { "Drum steps" } else { "Piano roll" };
        let title = format!(
            "{:02} · {} / {} · {}",
            lane + 1,
            track.name(),
            clip.name(),
            clip_start(clip.start().get())
        );
        let hint = format!("Open {editor}: {title}");
        let destination = pattern_destination(s.song.doc(), lane).map(clip_start);
        let placement = destination
            .as_ref()
            .map(|at| format!("at {at}"))
            .unwrap_or_else(|| "with no available destination".into());
        let destination = destination.unwrap_or_else(|| "unavailable".into());
        let y = (60. + row as f32 * 42.) * u;
        panel = panel
            .child(
                p.control(
                    &format!("drum-channel-{id}"),
                    editor,
                    122.,
                    (lane, index) == (s.track, s.clip),
                    guarded(s, move |s| open_pattern(s, lane, index, drums)),
                )
                .press_on_return()
                .label(hint.clone())
                .help(hint)
                .absolute(20. * u, y),
            )
            .child(
                p.label(&title, 14., 650., p.ink)
                    .max_w(610. * u)
                    .truncate()
                    .help_when_truncated(title.clone())
                    .absolute(160. * u, y + 5. * u),
            )
            .child(
                p.label(format!("next pattern → {destination}"), 10., 600., p.dim)
                    .key(format!("drum-channel-destination-{id}"))
                    .max_w(570. * u)
                    .truncate()
                    .absolute(160. * u, y + 25. * u),
            );
        let new = if drums {
            (
                "+ Variation",
                "Append a drum variation",
                Pattern::DrumVariation,
            )
        } else {
            (
                "+ Empty bar",
                "Append one empty MIDI bar",
                Pattern::EmptyBar,
            )
        };
        for (key, x, (face, description, action)) in [
            ("new", 780., new),
            (
                "copy",
                914.,
                ("+ Copy", "Append an independent copy", Pattern::Copy),
            ),
        ] {
            let hint = format!("{description} {placement} and open {editor}: {title}");
            panel = panel.child(
                p.control(
                    &format!("drum-channel-{key}-{id}"),
                    face,
                    126.,
                    false,
                    guarded(s, move |s| append_pattern(s, lane, id, drums, action)),
                )
                .press_on_return()
                .label(hint.clone())
                .help(hint)
                .absolute(x * u, y),
            );
        }
    }
    panel
}

fn grid_view(s: &Studio, p: &Palette, w: f32, h: f32) -> El {
    let u = p.scale;
    let doc = s.song.doc();
    let mut panel = el().key("drum-grid").size(w, h).fill(p.panel);
    if let Some(page) = s.drums.channels {
        return channels(s, p, panel, page);
    }
    let picker = p
        .control(
            "drum-channels",
            "Channels",
            90.,
            false,
            guarded(s, |s| s.drums.channels = Some(0)),
        )
        .label("Choose instrument channel and editor");
    let mut clips = Vec::new();
    for (i, track) in doc.tracks().iter().enumerate() {
        for (j, clip) in track.clips().iter().enumerate() {
            if clip
                .passthrough()
                .as_json()
                .is_some_and(|json| json.contains("\"org.rizzdaw.rack\""))
            {
                clips.push((i, j));
            }
        }
    }
    let count = clips.len();
    if count == 0 {
        let hint =
            "Start with one bar of Pulse. Edit the steps, then use + Variation to extend the beat.";
        return panel
            .child(picker.absolute(165. * u, 103. * u))
            .child(
                p.label("Start a beat", 22., 750., p.ink)
                    .absolute(20. * u, 24. * u),
            )
            .child(p.label(hint, 14., 600., p.dim).absolute(20. * u, 63. * u))
            .child(
                p.control(
                    "drum-add-track",
                    "+ Drum Rack",
                    132.,
                    true,
                    guarded(s, |s| add_beat(s, None)),
                )
                .absolute(20. * u, 103. * u),
            );
    }
    panel = panel.child(
        p.control(
            "drum-add-track",
            "+ Drum Rack",
            100.,
            false,
            guarded(s, |s| add_beat(s, None)),
        )
        .absolute(20. * u, 14. * u),
    );
    let current = clips
        .iter()
        .position(|&pair| pair == (s.track, s.clip))
        .unwrap_or(0);
    let (lane, index) = clips[current];
    let track = &doc.tracks()[lane];
    let clip = &track.clips()[index];
    let id = clip.id();
    for (key, label, x, dest) in [
        ("drum-prev", "‹ Clip", 128., (current + count - 1) % count),
        ("drum-next", "Clip ›", 270., (current + 1) % count),
    ] {
        let (i, j) = clips[dest];
        panel = panel.child(
            p.control(
                key,
                label,
                68.,
                false,
                guarded(s, move |s| select_beat(s, i, j)),
            )
            .absolute(x * u, 14. * u),
        );
    }
    let tick = clip.start().get();
    // Skip variations on this track. On the next rack track prefer a clip
    // covering this start tick, then the nearest span (as in select_track).
    let lanes = doc.tracks().len();
    let mut title_x = 350.;
    for (key, face, direction, x, forward) in [
        ("drum-track-prev", "‹ Track", "Previous", 350., false),
        ("drum-track-next", "Track ›", "Next", 424., true),
    ] {
        let dest = clips
            .iter()
            .copied()
            .filter(|&(i, _)| i != lane)
            .min_by_key(|&(i, j)| {
                let distance = if forward {
                    lanes + i - lane
                } else {
                    lanes + lane - i
                } % lanes;
                let c = &doc.tracks()[i].clips()[j];
                let start = c.start().get();
                (
                    distance,
                    tick.abs_diff(tick.clamp(start, c.end().get() - 1)),
                    tick.abs_diff(start),
                )
            });
        let Some((i, j)) = dest else { continue };
        title_x = 502.;
        let target = &doc.tracks()[i];
        let beat = &target.clips()[j];
        let hint = format!(
            "{direction} drum track: {} {}, {} at {}",
            i + 1,
            target.name(),
            beat.name(),
            clip_start(beat.start().get())
        );
        panel = panel.child(
            p.control(
                key,
                face,
                68.,
                false,
                guarded(s, move |s| select_beat(s, i, j)),
            )
            .press_on_return()
            .label(hint.clone())
            .help(hint)
            .absolute(x * u, 14. * u),
        );
    }
    let track_id = track.id();
    let start = clip_start(tick);
    let title = format!("{:02} · {} / {}", lane + 1, track.name(), clip.name());
    panel = panel
        .child(
            p.label(format!("{} / {count}", current + 1), 12., 650., p.dim)
                .absolute(208. * u, 20. * u),
        )
        .child(picker.absolute(title_x * u, 14. * u))
        .child(
            p.label(&title, 14., 700., p.ink)
                .max_w(w - (title_x + 438.) * u)
                .truncate()
                .help_when_truncated(title)
                .absolute((title_x + 100.) * u, 19. * u),
        )
        .child(
            p.label(format!("Start {start}"), 12., 650., p.dim)
                .max_w(120. * u)
                .truncate()
                .help_when_truncated(start.clone())
                .absolute(20. * u, 110. * u),
        );
    for (key, face, name, active, x) in [
        ("drum-track-mute", "M", "Mute", track.mute(), 326.),
        ("drum-track-solo", "S", "Solo", track.solo(), 288.),
    ] {
        let label = format!("{name} track {} {}", lane + 1, track.name());
        panel = panel.child(
            p.control(
                key,
                face,
                32.,
                active,
                guarded(s, move |s| {
                    if s.lost {
                        s.notice = "Restore audio before changing the track mix".into();
                        return;
                    }
                    if s.song.ctl.extensions().newer_schema.is_some() {
                        s.notice = "Newer project is read-only".into();
                        return;
                    }
                    s.run(|ctl| {
                        if face == "M" {
                            ctl.set_mute(track_id, !active)
                        } else {
                            ctl.set_solo(track_id, !active)
                        }
                    });
                }),
            )
            .label(label.clone())
            .checked(active)
            .help(label)
            .absolute(w - x * u, 14. * u),
        );
    }
    panel = panel.child(
        p.control(
            "drum-cue",
            "Cue clip",
            110.,
            false,
            guarded(s, move |s| {
                s.select_clip(lane, index);
                s.seek(tick);
            }),
        )
        .label(format!("Cue {} at {start}", clip.name()))
        .absolute(w - 130. * u, 14. * u),
    );
    let rack = match s.song.ctl.drum_rack(id) {
        Ok(rack) => rack,
        Err(error) => {
            return panel.child(
                p.label(error.to_string(), 15., 600., p.dim)
                    .absolute(20. * u, 80. * u),
            );
        }
    };

    let velocity = s.drums.velocity;
    let paint = s.drums.paint;
    let destination = pattern_destination(doc, lane)
        .map(clip_start)
        .unwrap_or_else(|| "an unavailable position".into());
    panel = panel
        .child(
            p.control(
                "drum-variation",
                "+ Variation",
                106.,
                false,
                guarded(s, move |s| add_beat(s, Some(id))),
            )
            .press_on_return()
            .label(format!(
                "Append a variation of {} at {destination} on {}",
                clip.name(),
                track.name()
            ))
            .help(format!(
                "Append a variation of {} at {destination} on {}",
                clip.name(),
                track.name()
            ))
            .absolute(w - 244. * u, 14. * u),
        )
        .child(
            p.label("VELOCITY", 12., 700., p.dim)
                .absolute(20. * u, 67. * u),
        )
        .child(
            p.control("drum-softer", "−", 32., false, |s| {
                s.drums.velocity = (s.drums.velocity - 1).max(1)
            })
            .absolute(108. * u, 60. * u),
        )
        .child(
            p.label(format!("{velocity:03}"), 14., 730., p.accent)
                .absolute(151. * u, 66. * u),
        )
        .child(
            p.control("drum-louder", "+", 32., false, |s| {
                s.drums.velocity = (s.drums.velocity + 1).min(127)
            })
            .absolute(190. * u, 60. * u),
        )
        .child(
            p.control("drum-toggle", "Toggle", 78., !paint, |s| {
                s.drums.paint = false
            })
            .absolute(470. * u, 60. * u),
        )
        .child(
            p.control("drum-paint", "Paint", 74., paint, |s| s.drums.paint = true)
                .absolute(554. * u, 60. * u),
        );
    for (i, v) in [40, 80, 100, 127].into_iter().enumerate() {
        panel = panel.child(
            p.control(
                &format!("drum-velocity-{v}"),
                &v.to_string(),
                46.,
                velocity == v,
                move |s| s.drums.velocity = v,
            )
            .absolute((244. + i as f32 * 52.) * u, 60. * u),
        );
    }
    let bar = s.drums.bar.min(rack.bars() as usize - 1);
    let banks = rack.pads.len().div_ceil(4);
    let bank = s.drums.bank.min(banks - 1);
    let rows = (rack.pads.len() - bank * 4).min(4);
    let selected = bank * 4 + s.drums.row.min(rows - 1);
    let next = (bank + 1) % banks;
    if banks > 1 {
        panel = panel.child(
            p.control(
                "drum-bank",
                &format!("Pads {} / {banks}  ›", bank + 1),
                108.,
                false,
                move |s| s.drums.bank = next,
            )
            .absolute(w - 360. * u, 60. * u),
        );
    }
    for page in 0..rack.bars() as usize {
        panel = panel.child(
            p.control(
                &format!("drum-bar-{page}"),
                &format!("Bar {}", page + 1),
                52.,
                bar == page,
                move |s| s.drums.bar = page,
            )
            .absolute(w - (244. - page as f32 * 57.) * u, 60. * u),
        );
    }

    let left = 146. * u;
    let pitch = (w - left - 14. * u) / 16.;
    let height = (h - 268. * u) / 4.;
    let mut cycles = [0u8; 4];
    for (row, slot) in cycles.iter_mut().enumerate().take(rows) {
        *slot = rack.pads[bank * 4 + row].cycle;
    }
    let stroke = s.drums.stroke.as_ref().filter(|stroke| stroke.clip == id);
    let focus_row = s.drums.row.min(rows - 1);
    let focus_col = s.drums.step.min(15);
    let focus_pad = bank * 4 + focus_row;
    let focus_step = bar * 16 + focus_col;
    let action = if paint { "paints" } else { "toggles" };
    let context = GridContext {
        id,
        lane,
        index,
        bank,
        bar,
        rows,
    };
    // The focusable grid is mounted after the toolbar. Its hit rectangle
    // must cover only the step rows, or it intercepts clicks on Variation.
    let grid_top = 136. * u;
    let mut grid = el()
        .key("drum-steps")
        .role("grid")
        .label(format!(
            "Drum steps for {} on track {} {}. Clip starts at {start}. Sixteenth-note source grid. Arrow keys move between pads and steps; Enter or Space {action} a step; Delete erases it.",
            clip.name(), lane + 1, track.name()
        ))
        .row_count(rows)
        .column_count(16)
        .active_descendant(step_key(focus_pad, focus_step))
        .focusable(true)
        .focus_ring(2., -2., p.accent)
        .on_key(move |s: &mut Studio, event, tx| grid_key(s, event, tx, context))
        .size(w, rows as f32 * height)
        .absolute(0., grid_top);
    for col in 0..16 {
        let x = left + col as f32 * pitch;
        let down = col % 4 == 0;
        let step = bar * 16 + col;
        panel = panel.child(
            p.label(
                format!("{:02}", step + 1),
                12.,
                700.,
                if down { p.accent } else { p.dim },
            )
            .absolute(x + pitch / 2. - 10. * u, 110. * u),
        );
        for row in 0..rows {
            let pad_index = bank * 4 + row;
            let pad = &rack.pads[pad_index];
            let y = row as f32 * height;
            let color = if rack.audible(pad_index) {
                p.accent
            } else {
                p.dim
            };
            if col == 0 {
                let tag = if !rack.audible(pad_index) {
                    "   off"
                } else if pad.solo {
                    "   solo"
                } else {
                    ""
                };
                let mut pad_header = p
                    .control(
                        &format!("drum-pad-{pad_index}"),
                        &format!("{:02}   {}{tag}", pad_index + 1, pad.sound),
                        116.,
                        selected == pad_index,
                        move |s| {
                            s.select_clip(lane, index);
                            s.drums.row = row;
                        },
                    )
                    .role("rowheader")
                    .focusable(false)
                    .focus_selected(focus_pad == pad_index)
                    .row_index(row + 1);
                if focus_pad == pad_index {
                    pad_header = pad_header.focus_ring_for("drum-steps", 2., 1., color);
                }
                grid = grid.child(pad_header.absolute(20. * u, y + height * 0.5 - 17. * u));
            }
            let source = if pad.cycle == 0 {
                step
            } else {
                step % usize::from(pad.cycle)
            };
            let committed = pad.page(source / 16)[source % 16];
            let value = stroke
                .and_then(|stroke| stroke.value(pad_index, source))
                .unwrap_or(committed);
            let hit = value != 0;
            let width = pitch - if col % 4 == 3 { 10. * u } else { 5. * u };
            let cell_h = height - 6. * u;
            let fill = if hit {
                p.panel.mix(color, 0.52 + 0.48 * f32::from(value) / 127.)
            } else {
                p.bg.mix(p.dim, if down { 0.20 } else { 0.09 })
            };
            let focused_cell = pad_index == focus_pad && step == focus_step;
            let mut cell = el()
                .key(step_key(pad_index, step))
                .role("gridcell")
                .label(format!(
                    "Pad {} {}, step {}, velocity {value}",
                    pad_index + 1,
                    pad.sound,
                    step + 1
                ))
                .row_index(row + 1)
                .column_index(col + 1)
                .focus_selected(focused_cell)
                .size(width, cell_h)
                .center()
                .radius(5. * u)
                .fill(fill)
                .focusable(false)
                .hover_fill(fill.mix(color, 0.32))
                .on_press(move |s: &mut Studio, tx: &mut Tx| {
                    // Rune also sends Press after a stationary Drag Up. The
                    // stroke owns pointer edits; keep non-pointer activation.
                    if tx.press_point().is_none() {
                        activate_cell(s, context, pad_index, step, row, col);
                        tx.instant();
                    }
                })
                .on_secondary_press(move |s: &mut Studio, _, tx| {
                    if hit {
                        s.select_clip(lane, index);
                        s.drums.row = row;
                        s.drums.step = col;
                        s.run(|ctl| ctl.set_drum_step(id, pad_index, step, 0));
                        tx.instant();
                    }
                })
                .on_drag(move |s: &mut Studio, d, tx| {
                    tx.instant();
                    if d.cancelled() {
                        s.drums.stroke = None;
                        return;
                    }
                    if d.phase == rune::Phase::Down {
                        s.drums.row = row;
                        s.drums.step = col;
                        s.drums.stroke = Some(Stroke {
                            clip: id,
                            value: if paint || committed == 0 { velocity } else { 0 },
                            cells: Vec::new(),
                            last: (col, row),
                        });
                    }
                    let Some(mut stroke) = s.drums.stroke.take().filter(|st| st.clip == id) else {
                        return;
                    };
                    let gx = col as f32 * pitch + d.x;
                    let gy = row as f32 * height + d.y;
                    let now_col = (gx / pitch).floor().clamp(0., 15.) as usize;
                    let now_row = (gy / height).floor().clamp(0., rows as f32 - 1.) as usize;
                    // Fill a fast horizontal sweep inside one row; diagonal
                    // jumps paint only the cell under the pointer.
                    if now_row == stroke.last.1 {
                        let (a, b) = if now_col <= stroke.last.0 {
                            (now_col, stroke.last.0)
                        } else {
                            (stroke.last.0, now_col)
                        };
                        for c in a..=b {
                            let abs = bar * 16 + c;
                            let cycle = cycles[now_row];
                            let src = if cycle == 0 {
                                abs
                            } else {
                                abs % usize::from(cycle)
                            };
                            stroke.enter(bank * 4 + now_row, src);
                        }
                    } else {
                        let abs = bar * 16 + now_col;
                        let cycle = cycles[now_row];
                        let src = if cycle == 0 {
                            abs
                        } else {
                            abs % usize::from(cycle)
                        };
                        stroke.enter(bank * 4 + now_row, src);
                    }
                    stroke.last = (now_col, now_row);
                    if d.phase == rune::Phase::Up {
                        s.select_clip(lane, index);
                        s.drums.row = now_row.min(rows - 1);
                        s.drums.step = now_col;
                        if !stroke.cells.is_empty() {
                            s.song.ctl.begin_gesture("Paint drum steps");
                            for &(pad, step) in &stroke.cells {
                                s.run(|ctl| ctl.set_drum_step(id, pad, step, stroke.value));
                            }
                            s.song.ctl.end_gesture();
                        }
                    } else {
                        s.drums.stroke = Some(stroke);
                    }
                });
            if focused_cell {
                cell = cell.focus_ring_for("drum-steps", 2., 1., color);
            }
            if hit {
                cell = cell
                    .child(p.label(value.to_string(), 13., 700., p.bg))
                    .child(
                        el().size((width - 12. * u) * f32::from(value) / 127., 3. * u)
                            .fill(p.bg)
                            .absolute(6. * u, cell_h - 8. * u),
                    );
            }
            grid = grid.child(cell.absolute(x, y));
        }
    }
    panel = panel.child(grid);
    let pad = &rack.pads[selected];
    let y = h - 121. * u;
    let select = move |s: &mut Studio| s.select_clip(lane, index);
    panel = panel.child(
        p.label(format!("PAD {:02}", selected + 1), 12., 700., p.dim)
            .absolute(20. * u, y + 6. * u),
    );
    for (i, sound) in ["kick", "snare", "hat", "clap", "perc"]
        .into_iter()
        .enumerate()
    {
        panel = panel.child(
            p.control(
                &format!("drum-sound-{sound}"),
                sound,
                56.,
                pad.sound == sound,
                move |s| {
                    select(s);
                    s.run(|c| c.edit_drum_pad(id, selected, |p| p.sound = sound.into()));
                },
            )
            .absolute((84. + 60. * i as f32) * u, y),
        );
    }
    for (key, name, x, active, mute) in [
        ("drum-mute", "Mute", 394., pad.mute, true),
        ("drum-solo", "Solo", 456., pad.solo, false),
    ] {
        panel = panel.child(
            p.control(key, name, 58., active, move |s| {
                select(s);
                s.run(|c| {
                    c.edit_drum_pad(id, selected, |p| {
                        if mute {
                            p.mute = !p.mute
                        } else {
                            p.solo = !p.solo
                        }
                    })
                });
            })
            .absolute(x * u, y),
        );
    }
    let second = y + 39. * u;
    let cycle = if pad.cycle == 0 {
        "Full".to_owned()
    } else {
        pad.cycle.to_string()
    };
    let steps = rack.steps() as i32;
    let owner = PadOwner::current(s, id);
    for (key, current, low, high, step, x, row_y) in [
        ("gain", pad.gain_db, -60., 6., 1., 532., y),
        ("pan", f32::from(pad.pan), -100., 100., 10., 718., y),
        ("pitch", f32::from(pad.pitch), -12., 12., 1., 904., y),
        (
            "attack",
            f32::from(pad.attack_ms),
            0.,
            200.,
            5.,
            20.,
            second,
        ),
        (
            "decay",
            f32::from(pad.decay_ms),
            0.,
            2000.,
            25.,
            206.,
            second,
        ),
    ] {
        let preview = s
            .drums
            .pad_drag
            .as_ref()
            .filter(|drag| drag.key == key && drag.owner == owner);
        let value = preview.map_or(current, |drag| drag.value);
        let text = match key {
            "gain" => format!("Gain {value:+.1} dB"),
            "pan" => format!("Pan {value:+}%"),
            "pitch" => format!("Pitch {value:+} st"),
            "attack" => format!("Atk {value} ms"),
            _ => format!("Dec {value} ms"),
        };
        let commit = move |s: &mut Studio, next: f32| {
            if next == current || PadOwner::current(s, id) != owner {
                return;
            }
            guarded(s, move |s| {
                select(s);
                s.run(|c| {
                    c.edit_drum_pad(id, selected, |p| match key {
                        "gain" => p.gain_db = next,
                        "pan" => p.pan = next as i8,
                        "pitch" => p.pitch = next as i8,
                        "attack" => p.attack_ms = next as u16,
                        _ => p.decay_ms = next as u16,
                    })
                });
            })(s);
        };
        let nudge =
            move |s: &mut Studio, d: i32| commit(s, (current + d as f32 * step).clamp(low, high));
        let pos = (value - low) / (high - low) * 100. * u;
        let track = el()
            .key(format!("drum-{key}-track"))
            .size(110. * u, 28. * u)
            .absolute(30. * u, 0.)
            .role("slider")
            .label(text.clone())
            .focusable(true)
            .focus_ring(2., 0., p.accent)
            .on_key(move |s: &mut Studio, event, _| {
                if event.mods.ctrl || event.mods.cmd || event.mods.alt || event.mods.logo {
                    return false;
                }
                match event.key {
                    rune::Key::Left | rune::Key::Down => nudge(s, -1),
                    rune::Key::Right | rune::Key::Up => nudge(s, 1),
                    rune::Key::Home => commit(s, low),
                    rune::Key::End => commit(s, high),
                    _ => return false,
                }
                true
            })
            .on_drag(move |s: &mut Studio, d, tx| {
                tx.instant();
                let previous = s.drums.pad_drag.take();
                if d.cancelled() || PadOwner::current(s, id) != owner {
                    return;
                }
                let doc = Arc::downgrade(s.song.doc());
                if d.phase != rune::Phase::Down
                    && !previous.is_some_and(|drag| {
                        drag.key == key && drag.owner == owner && drag.doc.ptr_eq(&doc)
                    })
                {
                    return;
                }
                let fraction = ((d.x / u - 5.) / 100.).clamp(0., 1.);
                let value = low + (fraction * (high - low) / step).round() * step;
                if d.phase == rune::Phase::Up {
                    commit(s, value);
                } else {
                    s.drums.pad_drag = Some(PadDrag {
                        owner,
                        doc,
                        key,
                        value,
                    });
                }
            })
            .child(
                el().size(110. * u, 17. * u)
                    .center()
                    .absolute(0., 0.)
                    .child(p.label(&text, 12., 650., p.ink)),
            )
            .child(
                el().size(100. * u, 3. * u)
                    .absolute(5. * u, 21. * u)
                    .fill(p.grid),
            )
            .child(
                el().size(pos, 3. * u)
                    .absolute(5. * u, 21. * u)
                    .fill(p.accent),
            )
            .child(
                el().size(7. * u, 9. * u)
                    .absolute(pos + 1.5 * u, 18. * u)
                    .radius(2. * u)
                    .fill(p.accent),
            );
        let group = el().size(170. * u, 28. * u).child(track);
        panel = panel.child(step_buttons(group, p, key, &text, nudge).absolute(x * u, row_y));
    }
    panel = panel.child(
        adjust(p, "cycle", format!("Cycle {cycle}"), move |s, d| {
            select(s);
            s.run(|c| {
                c.edit_drum_pad(id, selected, |p| {
                    p.cycle = (i32::from(p.cycle) + d).rem_euclid(steps + 1) as u8
                })
            });
        })
        .absolute(392. * u, second),
    );
    panel = panel
        .child(
            p.control("drum-fill", "Fill pad", 80., false, move |s| {
                select(s);
                s.run(|c| c.fill_drum_pad(id, selected));
            })
            .absolute(578. * u, second),
        )
        .child(
            p.control("drum-clear-pad", "Clear pad", 86., false, move |s| {
                select(s);
                s.run(|c| c.edit_drum_pad(id, selected, |p| p.clear()));
            })
            .absolute(664. * u, second),
        )
        .child(
            p.label(
                if paint {
                    "Drag paints at the chosen velocity · right-click erases."
                } else {
                    "Click toggles a hit · drag paints or erases · right-click erases."
                },
                12.,
                600.,
                p.dim,
            )
            .absolute(771. * u, second + 6. * u),
        );
    let bottom = h - 42. * u;
    let swing = rack.swing;
    let groove = rack.groove;
    panel = panel
        .child(
            adjust(p, "swing", format!("Swing {swing}%"), move |s, d| {
                select(s);
                s.run(|c| c.set_drum_swing(id, (i32::from(swing) + 5 * d).clamp(0, 60) as u8));
            })
            .absolute(20. * u, bottom),
        )
        .child(
            p.control(
                "drum-groove",
                &format!("Groove: {groove:?}  ›"),
                150.,
                false,
                move |s| {
                    select(s);
                    s.run(|c| {
                        c.set_drum_groove(
                            id,
                            match groove {
                                Groove::Straight => Groove::Shuffle,
                                Groove::Shuffle => Groove::Push,
                                Groove::Push => Groove::Pocket,
                                Groove::Pocket => Groove::Straight,
                            },
                        )
                    });
                },
            )
            .absolute(206. * u, bottom),
        )
        .child(
            p.label("REPLACE BEAT + KIT", 12., 700., p.dim)
                .absolute(390. * u, bottom + 6. * u),
        );
    for (i, name) in ["Pulse", "Breaks", "House", "Empty"]
        .into_iter()
        .enumerate()
    {
        panel = panel.child(
            p.control(&format!("drum-preset-{name}"), name, 68., false, move |s| {
                select(s);
                s.run(|c| c.set_drum_preset(id, &name.to_ascii_lowercase()));
            })
            .absolute((535. + i as f32 * 74.) * u, bottom),
        );
    }
    panel
        .child(
            p.control("drum-clear", "Clear steps", 100., false, move |s| {
                select(s);
                s.run(|c| c.clear_drum_steps(id));
            })
            .absolute(850. * u, bottom),
        )
        .child(
            p.label(format!("1/16 · {steps} steps"), 12., 650., p.accent)
                .absolute(970. * u, bottom + 6. * u),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Score;
    use rune::{Cx, Env, Runtime};
    use std::fs;
    use std::path::{Path, PathBuf};

    struct ProjectCopy(PathBuf);

    impl Drop for ProjectCopy {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn drum_clip(s: &Studio) -> Option<(usize, usize, ClipId)> {
        for (i, track) in s.song.doc().tracks().iter().enumerate() {
            for (j, clip) in track.clips().iter().enumerate() {
                if clip
                    .passthrough()
                    .as_json()
                    .is_some_and(|json| json.contains("\"org.rizzdaw.rack\""))
                {
                    return Some((i, j, clip.id()));
                }
            }
        }
        None
    }

    fn studio_runtime() -> anyhow::Result<(Runtime<Studio>, ProjectCopy)> {
        // Drum commits print verified WAV siblings beside the project. Never
        // let those test artifacts land in examples: run every drum session
        // from a private copy and keep the folder alive for the controller.
        let original = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/night-market");
        let temp = std::env::temp_dir().join(format!("rune-drums-{}", rizz_core::ProjectId::new()));
        fs::create_dir(&temp)?;
        let copy = ProjectCopy(temp.clone());
        for entry in fs::read_dir(original)? {
            let entry = entry?;
            if entry.path().is_file()
                && !entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("Rune Drums ")
            {
                fs::copy(entry.path(), temp.join(entry.file_name()))?;
            }
        }
        let path = temp.join("Night Market.rizz.json");
        Ok((runtime(Score::load(&path, true)?), copy))
    }

    fn runtime(song: Score) -> Runtime<Studio> {
        Runtime::new(
            Studio::new(song),
            |s, _: &mut Cx<Studio>| {
                let p = Palette::new(s.style, 1100., 620., 1.);
                view(s, &p, 1100., 620.)
            },
            (1100., 620.),
            Env::new(true, 1.),
        )
    }

    #[test]
    fn short_editor_keeps_every_pad_between_velocity_and_sound_controls() -> anyhow::Result<()> {
        for (w, h) in [(1100., 256.), (1100., 300.), (820., 300.), (1100., 620.)] {
            let (rt, _copy) = studio_runtime()?;
            let mut s = rt.state;
            let (track, clip, _) = drum_clip(&s).expect("drum clip");
            s.select_clip(track, clip);
            s.layout.bottom_tab = crate::layout::BottomTab::Editor;
            let mut rt = Runtime::new(
                s,
                |s, cx| {
                    let (w, h) = cx.window_size();
                    let p = Palette::new(s.style, 1920., 1200., 1.);
                    crate::bottom::view(s, cx, &p, w, h)
                },
                (w, h),
                Env::new(true, 1.),
            );
            rt.frame(0.);
            rt.settle_all();
            let bounds = |key| rt.presented(key).expect("mounted control").0;
            let [_, vy, _, vh] = bounds("drum-softer");
            let [_, py, _, ph] = bounds("drum-pad-3");
            let [_, cy, _, ch] = bounds("drum-step-3-0");
            let [_, sy, _, _] = bounds("drum-sound-perc");
            assert!(
                vy + vh <= py && py + ph <= sy && cy + ch <= sy && ch > 0.,
                "{w}×{h}: velocity ends {}, fourth pad {py}+{ph}, cell {cy}+{ch}, sound {sy}",
                vy + vh
            );
            rt.update(|_, tx| tx.scroll_into_view("drum-step-3-0"));
            rt.frame(0.016);
            rt.settle_all();
            rt.frame(0.016);
            let (x, y) = rt.find("drum-step-3-0").expect("visible fourth row");
            assert!(x > 0. && x < w && y > 36. && y < h, "{w}×{h}: {x}, {y}");
        }
        Ok(())
    }

    #[test]
    fn fourth_row_velocity_stroke_survives_editor_scrolling() -> anyhow::Result<()> {
        let (rt, copy) = studio_runtime()?;
        let mut s = rt.state;
        let (track, clip, id) = drum_clip(&s).expect("drum clip");
        s.select_clip(track, clip);
        s.layout.bottom_tab = crate::layout::BottomTab::Editor;
        let mut rt = Runtime::new(
            s,
            |s, cx| {
                let (w, h) = cx.window_size();
                let p = Palette::new(s.style, 1920., 1200., 1.);
                crate::bottom::view(s, cx, &p, w, h)
            },
            (1100., 256.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        rt.settle_all();
        rt.click("drum-paint");
        rt.click("drum-velocity-40");
        rt.frame(0.016);
        let values = |s: &Studio, pad| {
            (0..16)
                .map(|step| step_value(s, id, pad, step))
                .collect::<Vec<_>>()
        };
        let pad2_before = values(&rt.state, 2);
        let pad3_before = values(&rt.state, 3);
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        let before = rt.find("drum-step-3-0").expect("mounted fourth row").1;
        for _ in 0..6 {
            rt.wheel_event(rune::WheelEvent::new(0., -40.).at(550., 200.));
            rt.frame(0.016);
        }
        rt.settle_all();
        rt.frame(0.016);
        let start = rt.find("drum-step-3-0").expect("visible fourth row");
        assert!(start.1 < before - 20., "before={before} after={}", start.1);
        let end = rt.find("drum-step-3-3").expect("fourth row end");

        rt.pointer_down(start.0, start.1);
        rt.pointer_move(end.0, end.1);
        rt.frame(0.016);
        rt.key(rune::KeyEvent::from(rune::Key::Escape));
        rt.pointer_up(end.0, end.1);
        rt.frame(0.016);
        assert_eq!(values(&rt.state, 3), pad3_before, "cancelled stroke");
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);

        rt.pointer_down(start.0, start.1);
        rt.pointer_move((start.0 + end.0) / 2., start.1);
        rt.frame(0.016);
        rt.pointer_move(end.0, end.1);
        rt.frame(0.016);
        rt.pointer_up(end.0, end.1);
        rt.frame(0.016);
        for step in 0..4 {
            assert_eq!(step_value(&rt.state, id, 3, step), 40, "step {step}");
        }
        assert_eq!(step_value(&rt.state, id, 3, 4), pad3_before[4]);
        assert_eq!(values(&rt.state, 2), pad2_before, "neighbor row");
        assert_eq!(rt.state.selected().unwrap().id(), id);
        assert_eq!((rt.state.drums.row, rt.state.drums.step), (3, 3));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);

        let saved = copy.0.join("Scrolled Fourth Row.rizz");
        rt.state.song.ctl.save_as_verified(&saved)?;
        let reopened = Studio::new(Score::load(&saved, true)?);
        for step in 0..4 {
            assert_eq!(step_value(&reopened, id, 3, step), 40, "reopened {step}");
        }

        rt.state.undo();
        assert_eq!(values(&rt.state, 3), pad3_before, "one undo");
        rt.state.redo();
        for step in 0..4 {
            assert_eq!(step_value(&rt.state, id, 3, step), 40, "redo {step}");
        }
        Ok(())
    }

    fn step_value(s: &Studio, id: ClipId, pad: usize, step: usize) -> u8 {
        let rack = s.song.ctl.drum_rack(id).expect("drum clip");
        let voice = &rack.pads[pad];
        let source = if voice.cycle == 0 {
            step
        } else {
            step % usize::from(voice.cycle)
        };
        voice.page(source / 16)[source % 16]
    }

    fn focused_key(rt: &Runtime<Studio>) -> Option<String> {
        let tree = rt.accessibility_tree();
        tree.nodes
            .iter()
            .find(|(id, _)| *id == tree.focus)
            .and_then(|(_, node)| node.author_id().map(str::to_owned))
    }

    fn key(rt: &mut Runtime<Studio>, key: rune::Key) {
        let event = rune::KeyEvent::from(key);
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
    }

    fn blank_runtime() -> anyhow::Result<(Runtime<Studio>, ProjectCopy)> {
        let dir = ProjectCopy(
            std::env::temp_dir().join(format!("rune-beat-{}", rizz_core::ProjectId::new())),
        );
        fs::create_dir(&dir.0)?;
        let path = crate::Controller::create(&dir.0.join("Blank.rizz"))?;
        Ok((runtime(Score::load(&path, true)?), dir))
    }

    #[test]
    fn picker_opens_forge_then_returns_to_steps_without_seeking_or_editing() -> anyhow::Result<()> {
        let (mut rt, _dir) = blank_runtime()?;
        let s = &mut rt.state;
        s.run(|ctl| ctl.add_forge_track("Gold Finch").map(|_| ()));
        assert!(s.notice.is_empty(), "{}", s.notice);
        let synth = s.song.doc().tracks().last().unwrap().clips()[0].id();
        assert!(insert_beat(s, None));
        let beat = s.selected().unwrap().id();
        let revision = s.song.ctl.document_revision();
        let position = s.position;
        rt.frame(0.);
        rt.click("drum-channels");
        rt.frame(0.016);
        let target = format!("drum-channel-{synth}");
        assert!(rt.accessibility_action(&target, rune::accesskit::Action::Click, None));
        rt.frame(0.016);
        assert_eq!(rt.state.selected().unwrap().id(), synth);
        assert!(rt.state.page == crate::Page::Notes);
        rt.click("drum-channels");
        rt.frame(0.016);
        rt.update(|_, tx| tx.focus(format!("drum-channel-{beat}"), true));
        rt.frame(0.016);
        key(&mut rt, rune::Key::Enter);
        assert_eq!(rt.state.selected().unwrap().id(), beat);
        assert!(rt.state.page == crate::Page::Drums);
        assert_eq!(rt.state.position, position);
        assert_eq!(rt.state.song.ctl.document_revision(), revision);
        assert!(rt.find("drum-step-0-0").is_some());
        Ok(())
    }

    #[test]
    fn channel_overlay_moves_keyboard_focus_into_the_overlay() -> anyhow::Result<()> {
        let (mut rt, _dir) = blank_runtime()?;
        assert!(insert_beat(&mut rt.state, None));
        rt.frame(0.);
        rt.click("drum-channels");
        rt.frame(0.016);
        assert_eq!(focused_key(&rt).as_deref(), Some("drum-channels-close"));
        key(&mut rt, rune::Key::Enter);
        assert!(rt.state.drums.channels.is_none());
        rt.frame(0.016);
        assert_eq!(focused_key(&rt).as_deref(), Some("drum-channels"));
        Ok(())
    }

    #[test]
    fn focused_variation_discloses_destination_and_appends_independently() -> anyhow::Result<()> {
        let (mut rt, _dir) = blank_runtime()?;
        assert!(insert_beat(&mut rt.state, None));
        let lane = rt.state.track;
        let source = rt.state.selected().unwrap().id();
        rt.frame(0.);
        let label = rt
            .elements()
            .iter()
            .find(|e| e.key.as_deref() == Some("drum-variation"))
            .and_then(|e| e.label.as_deref())
            .expect("variation label")
            .to_owned();
        assert!(label.contains("at 2:1:000"), "{label}");
        rt.update(|_, tx| tx.focus("drum-variation", true));
        rt.frame(0.016);
        key(&mut rt, rune::Key::Enter);
        assert_eq!(rt.state.song.doc().tracks()[lane].clips().len(), 2);
        let variation = rt.state.selected().unwrap();
        assert_ne!(variation.id(), source);
        assert_eq!(variation.start().get(), 3840);
        assert_ne!(
            rt.state.song.ctl.drum_rack(source)?,
            rt.state.song.ctl.drum_rack(variation.id())?
        );
        assert_eq!(rt.state.song.ctl.drum_rack(source)?.pads[0].steps[0], 121);
        rt.state.undo();
        assert_eq!(rt.state.song.doc().tracks()[lane].clips().len(), 1);
        assert_eq!(rt.state.selected().unwrap().id(), source);
        Ok(())
    }

    #[test]
    fn channel_keyboard_appends_empty_bar_then_copies_earlier_midi_after_it() -> anyhow::Result<()>
    {
        let (mut rt, dir) = blank_runtime()?;
        let s = &mut rt.state;
        s.run(|ctl| ctl.add_forge_track("Gold Finch").map(|_| ()));
        let lane = s.song.doc().tracks().len() - 1;
        let source = s.song.doc().tracks()[lane].clips()[0].clone();
        assert!(insert_beat(s, None));
        let before = s.song.doc().clone();
        let expected_destination = pattern_destination(s.song.doc(), lane)
            .map(clip_start)
            .expect("destination fits");
        rt.frame(0.);
        rt.click("drum-channels");
        rt.frame(0.016);
        let destination_key = format!("drum-channel-destination-{}", source.id());
        let caption = rt
            .elements()
            .iter()
            .find(|e| e.key.as_deref() == Some(destination_key.as_str()))
            .and_then(|e| e.text.as_deref())
            .expect("visible destination")
            .to_owned();
        assert_eq!(caption, format!("next pattern → {expected_destination}"));
        let copy_key = format!("drum-channel-copy-{}", source.id());
        let action_label = rt
            .elements()
            .iter()
            .find(|e| e.key.as_deref() == Some(copy_key.as_str()))
            .and_then(|e| e.label.as_deref())
            .expect("copy action label")
            .to_owned();
        assert!(
            action_label.contains(&format!("at {expected_destination}")),
            "{action_label}"
        );
        let target = format!("drum-channel-new-{}", source.id());
        rt.update(|_, tx| tx.focus(target.clone(), true));
        rt.frame(0.016);
        assert_eq!(focused_key(&rt), Some(target));
        key(&mut rt, rune::Key::Enter);
        assert!(rt.state.page == crate::Page::Notes, "{}", rt.state.notice);
        assert_eq!(rt.state.track, lane);
        let empty = rt.state.selected().unwrap().clone();
        assert_eq!(empty.start(), source.end());
        assert_eq!(empty.length().get(), 3840);
        assert!(
            crate::Controller::midi_overview(&empty)
                .unwrap()
                .1
                .is_empty()
        );
        let end = empty.end();
        rt.state.select_clip(lane, 0);
        rt.frame(0.016);
        rt.click("drum-channels");
        rt.frame(0.016);
        rt.click(&format!("drum-channel-copy-{}", source.id()));
        rt.frame(0.016);
        let copy = rt.state.selected().unwrap();
        let copy_id = copy.id();
        assert_ne!(copy_id, source.id());
        assert_eq!(copy.start(), end);
        assert_eq!(copy.passthrough(), source.passthrough());
        assert_eq!(copy.media(), source.media());
        assert_eq!(
            crate::Controller::midi_overview(copy),
            crate::Controller::midi_overview(&source)
        );
        let saved = dir.0.join("Copied Pattern.rizz");
        rt.state.song.ctl.save_as_verified(&saved)?;
        let reopened = Studio::new(Score::load(&saved, true)?);
        let reopened_copy = reopened.song.doc().tracks()[lane]
            .clips()
            .iter()
            .find(|clip| clip.id() == copy_id)
            .expect("copied clip after cold reopen");
        assert_eq!(
            crate::Controller::midi_overview(reopened_copy),
            crate::Controller::midi_overview(&source)
        );
        rt.state.undo();
        assert_eq!(rt.state.song.doc().tracks()[lane].clips().len(), 2);
        assert_eq!(rt.state.selected().unwrap().id(), empty.id());
        rt.state.undo();
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.selected().unwrap().id(), source.id());
        Ok(())
    }

    #[test]
    fn channel_variation_targets_other_rack_and_rejects_stale_copy() -> anyhow::Result<()> {
        let (mut rt, _dir) = blank_runtime()?;
        assert!(insert_beat(&mut rt.state, None));
        let lane = rt.state.track;
        let source = rt.state.selected().unwrap().id();
        assert!(insert_beat(&mut rt.state, None));
        let before = rt.state.song.doc().clone();
        rt.frame(0.);
        rt.click("drum-channels");
        rt.frame(0.016);
        let activate = |rt: &mut Runtime<Studio>, key: &str| {
            assert!(rt.accessibility_action(
                &format!("drum-channel-{key}-{source}"),
                rune::accesskit::Action::Click,
                None
            ));
        };
        let anchor = rt.state.anchor;
        // Accessibility actions run during the next frame. Keep each guard
        // active through dispatch, then remount with the restored anchor.
        rt.state.anchor += 3840;
        activate(&mut rt, "copy");
        rt.frame(0.016);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.state.anchor = anchor;
        rt.frame(0.016);
        rt.state.song.ctl.begin_gesture("Other edit");
        activate(&mut rt, "copy");
        rt.frame(0.016);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.state.song.ctl.end_gesture();
        activate(&mut rt, "new");
        activate(&mut rt, "copy");
        rt.frame(0.016);
        assert_eq!(rt.state.song.doc().tracks()[lane].clips().len(), 2);
        assert_eq!((rt.state.track, rt.state.anchor), (lane, 3840));
        assert!(rt.state.page == crate::Page::Drums);
        let variation = rt.state.selected().unwrap().id();
        assert_ne!(
            rt.state.song.ctl.drum_rack(variation)?,
            rt.state.song.ctl.drum_rack(source)?
        );
        rt.state.undo();
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn mounted_channel_cannot_interrupt_a_gesture_or_reopen_after_close() -> anyhow::Result<()> {
        let (mut rt, _dir) = blank_runtime()?;
        assert!(insert_beat(&mut rt.state, None));
        let first = rt.state.selected().unwrap().id();
        assert!(insert_beat(&mut rt.state, None));
        let second = rt.state.selected().unwrap().id();
        rt.frame(0.);
        rt.click("drum-channels");
        rt.frame(0.016);
        rt.state.song.ctl.begin_gesture("Other edit");
        let target = format!("drum-channel-{first}");
        assert!(rt.accessibility_action(&target, rune::accesskit::Action::Click, None));
        rt.frame(0.016);
        assert_eq!(rt.state.selected().unwrap().id(), second);
        assert!(rt.state.song.ctl.undo_stack().in_gesture());
        rt.state.song.ctl.end_gesture();
        rt.state.drums.channels = None;
        assert!(rt.accessibility_action(&target, rune::accesskit::Action::Click, None));
        rt.frame(0.016);
        assert_eq!(rt.state.selected().unwrap().id(), second);
        Ok(())
    }

    #[test]
    fn track_keys_skip_audio_and_find_the_overlapping_variation_without_seeking()
    -> anyhow::Result<()> {
        let (mut rt, _dir) = blank_runtime()?;
        let s = &mut rt.state;
        assert!(insert_beat(s, None));
        let first = s.selected().unwrap().id();
        assert!(insert_beat(s, Some(first)));
        let variation = s.selected().unwrap().id();
        s.run(|ctl| ctl.add_track("Audio").map(|_| ()));
        assert!(s.notice.is_empty(), "{}", s.notice);
        assert!(insert_beat(s, None));
        let other = s.selected().unwrap().id();
        s.run(|ctl| ctl.move_clip(other, 4920));
        let revision = s.song.ctl.document_revision();
        let position = s.position;
        rt.frame(0.);
        rt.update(|_, tx| tx.focus("drum-track-prev", true));
        rt.frame(0.016);
        key(&mut rt, rune::Key::Enter);
        assert_eq!(rt.state.selected().unwrap().id(), variation);
        assert_eq!(rt.state.anchor, 3840);
        assert!(rt.accessibility_action("drum-track-next", rune::accesskit::Action::Click, None));
        rt.frame(0.016);
        assert_eq!(rt.state.selected().unwrap().id(), other);
        assert_eq!(rt.state.anchor, 4920);
        assert_eq!(rt.state.position, position);
        assert_eq!(rt.state.song.ctl.document_revision(), revision);
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("drum-steps")
                    && e.label.as_deref().unwrap().contains("2:2:120"))
        );
        Ok(())
    }

    #[test]
    fn channel_actions_preserve_an_uncommitted_mixer_wheel_preview() -> anyhow::Result<()> {
        let (blank, _dir) = blank_runtime()?;
        let mut s = blank.state;
        assert!(insert_beat(&mut s, None));
        assert!(insert_beat(&mut s, None));
        let lane = s.track;
        let mut rt = Runtime::new(
            s,
            |s, _: &mut Cx<Studio>| {
                let p = Palette::new(s.style, 1100., 620., 1.);
                el().size(1100., 1050.)
                    .child(view(s, &p, 1100., 620.).absolute(0., 0.))
                    .child(crate::mix::view(s, 1100., 430.).absolute(0., 620.))
            },
            (1100., 1050.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        let before = rt.state.song.doc().clone();
        rt.click("mix-volume-master");
        let (x, y) = rt.find("mix-volume-master").unwrap();
        rt.wheel_event(rune::WheelEvent::new(0., -20.).precise(true).at(x, y));
        rt.frame(0.016);
        assert!(crate::mix::busy(&rt.state));
        assert!(!rt.state.song.ctl.undo_stack().in_gesture());
        for key in ["drum-track-prev", "drum-track-mute"] {
            assert!(rt.accessibility_action(key, rune::accesskit::Action::Click, None));
            rt.frame(0.016);
            assert_eq!(rt.state.track, lane);
            assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        }
        rt.wheel_event(
            rune::WheelEvent::new(0., 0.)
                .at(x, y)
                .phase(rune::GesturePhase::Ended),
        );
        rt.frame(0.016);
        assert_eq!(
            rt.state.song.doc().master().volume_db().get(),
            before.master().volume_db().get() - 0.25
        );
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn track_mix_targets_the_displayed_rack_when_audio_is_selected() -> anyhow::Result<()> {
        let (mut rt, _dir) = blank_runtime()?;
        assert!(insert_beat(&mut rt.state, None));
        let rack = rt.state.track;
        let audio = rt.state.song.ctl.add_track("Audio")?;
        rt.state.select_track(rack + 1);
        rt.frame(0.);
        rt.click("drum-track-solo");
        rt.frame(0.016);
        let doc = rt.state.song.doc();
        assert!(doc.tracks()[rack].solo());
        assert!(!doc.track(audio).unwrap().solo());
        assert_eq!(rt.state.track, rack + 1);
        Ok(())
    }

    #[test]
    fn track_mix_respects_open_gestures_and_undo_without_editing_pads() -> anyhow::Result<()> {
        let (mut rt, _dir) = blank_runtime()?;
        assert!(insert_beat(&mut rt.state, None));
        assert!(insert_beat(&mut rt.state, None));
        let clip = rt.state.selected().unwrap().id();
        let before = rt.state.song.doc().clone();
        let lane = rt.state.track;
        let stale = guarded(&rt.state, move |s| select_beat(s, lane - 1, 0));
        rt.frame(0.);
        rt.state.song.ctl.begin_gesture("Other edit");
        rt.click("drum-track-mute");
        rt.frame(0.016);
        assert!(rt.state.song.ctl.undo_stack().in_gesture());
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.state.song.ctl.end_gesture();
        rt.click("drum-track-mute");
        rt.frame(0.016);
        rt.click("drum-track-solo");
        rt.frame(0.016);
        let tracks = rt.state.song.doc().tracks();
        assert!(tracks[lane].mute() && tracks[lane].solo());
        assert!(!tracks[lane - 1].mute() && !tracks[lane - 1].solo());
        let rack = rt.state.song.ctl.drum_rack(clip)?;
        assert!(!rack.pads[0].mute && !rack.pads[0].solo);
        rt.state.undo();
        let track = &rt.state.song.doc().tracks()[lane];
        assert!(track.mute() && !track.solo());
        rt.state.undo();
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        // Undo restored the same Arc, but an old window's action is stale.
        stale(&mut rt.state);
        assert_eq!(rt.state.track, lane);
        assert!(rt.state.notice.contains("changed"));
        Ok(())
    }

    #[test]
    fn blank_project_can_build_and_navigate_a_beat_from_the_grid() -> anyhow::Result<()> {
        let (mut rt, _dir) = blank_runtime()?;
        rt.frame(0.0);
        rt.click("drum-add-track");
        rt.frame(0.016);
        let beat = rt.state.selected().expect("new beat selected").id();
        assert_eq!(rt.state.song.clips, 1);
        rt.click("drum-variation");
        rt.frame(0.016);
        assert_eq!(rt.state.song.clips, 2, "Append: {}", rt.state.notice);
        let variation = rt.state.selected().expect("variation selected").id();
        assert_ne!(beat, variation);
        assert_eq!((rt.state.anchor, rt.state.song.clips), (3840, 2));
        let (x, y) = rt.find("drum-step-0-0").expect("variation kick");
        rt.pointer_down(x, y);
        rt.frame(0.016);
        rt.pointer_up(x, y);
        rt.frame(0.016);
        assert_eq!(step_value(&rt.state, variation, 0, 0), 0);
        assert_eq!(step_value(&rt.state, beat, 0, 0), 121);
        rt.click("drum-prev");
        rt.frame(0.016);
        assert_eq!(rt.state.selected().unwrap().id(), beat);
        rt.click("drum-step-0-4");
        rt.frame(0.016);
        assert_eq!(step_value(&rt.state, beat, 0, 4), 100);
        assert_eq!(step_value(&rt.state, variation, 0, 4), 0);
        rt.click("drum-next");
        rt.frame(0.016);
        assert_eq!(rt.state.selected().unwrap().id(), variation);
        Ok(())
    }

    #[test]
    fn cold_reopen_variation_kick_and_keyboard_undo_keep_the_source_intact() -> anyhow::Result<()> {
        use rune::{AppSpec, Key, KeyEvent, Mods};

        let (mut seed, dir) = blank_runtime()?;
        seed.frame(0.);
        seed.click("drum-add-track");
        seed.frame(0.016);
        let beat = seed.state.selected().expect("Pulse beat").id();
        let saved = seed.state.song.ctl.save_copy()?;
        drop(seed);

        // Mount the main window so the focused grid and Studio's fallback
        // shortcut handler see the same key events as in the application.
        let mut s = Studio::new(Score::load(&saved, true)?);
        s.paths.local = dir.0.join("profile");
        s.ui_zoom = 1.;
        s.layout.bottom_open = false;
        let (lane, index, reopened) = drum_clip(&s).expect("saved drum clip");
        assert_eq!(reopened, beat);
        s.select_clip(lane, index);
        let size = (1440., 900.);
        let mut rt = crate::studio_input(AppSpec::without_init("Studio", size, crate::view), s)
            .headless_runtime(size, Env::new(true, 1.));
        rt.window_focus(true);
        rt.frame(0.);
        let command = |rt: &mut Runtime<Studio>, c| {
            let event = KeyEvent {
                key: Key::Command(c),
                mods: Mods::CMD
                    | if cfg!(target_os = "macos") {
                        Mods::LOGO
                    } else {
                        Mods::CTRL
                    },
            };
            rt.key(event.clone());
            rt.key_up(event);
            rt.frame(0.016);
        };
        command(&mut rt, '6');
        rt.settle_all();
        assert!(rt.state.page == crate::Page::Drums);
        assert!(rt.state.null);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), 0);
        let original = rt.state.song.doc().clone();
        rt.click("drum-variation");
        rt.frame(0.016);
        let variation = rt.state.selected().expect("selected variation").id();
        assert_ne!(variation, beat);
        assert_eq!((rt.state.anchor, rt.state.song.clips), (3840, 2));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), 1);
        let pair = rt.state.song.doc().clone();
        let kick_label = |rt: &Runtime<Studio>| {
            rt.elements()
                .into_iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some("drum-step-0-0"))
                .and_then(|e| e.label)
                .expect("mounted kick cell")
        };
        let initial = kick_label(&rt);
        assert!(initial.ends_with("velocity 121"), "{initial}");
        let (x, y) = rt.find("drum-step-0-0").unwrap();
        rt.pointer_down(x, y);
        rt.frame(0.016);
        assert!(Arc::ptr_eq(&pair, rt.state.song.doc()), "preview only");
        assert!(kick_label(&rt).ends_with("velocity 0"));
        rt.pointer_up(x, y);
        rt.frame(0.016);
        assert_eq!(rt.presented_focus_key(), Some("drum-steps"));
        assert!(kick_label(&rt).ends_with("velocity 0"));
        assert_eq!(step_value(&rt.state, variation, 0, 0), 0);
        assert_eq!(step_value(&rt.state, beat, 0, 0), 121);
        assert!(Arc::ptr_eq(
            &original.tracks()[lane].clips()[index],
            &rt.state.song.doc().tracks()[lane].clips()[index],
        ));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), 2);

        command(&mut rt, 'z');
        assert!(Arc::ptr_eq(&pair, rt.state.song.doc()));
        assert_eq!(rt.state.selected().unwrap().id(), variation);
        assert_eq!(kick_label(&rt), initial);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), 1);
        command(&mut rt, 'z');
        assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
        assert_eq!(rt.state.selected().unwrap().id(), beat);
        Ok(())
    }

    #[test]
    fn drum_grid_is_one_keyboard_stop_with_roving_cell_activation() -> anyhow::Result<()> {
        let (mut rt, _project) = studio_runtime()?;
        rt.frame(0.0);
        let (_, _, id) = drum_clip(&rt.state).expect("drum clip");
        let cell = rt
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some("drum-step-0-0"))
            .expect("grid cell");
        assert_eq!(cell.role, "gridcell");
        assert!(!cell.focusable, "cells are not independent tab stops");
        assert!(
            rt.elements()
                .into_iter()
                .any(|element| element.key.as_deref() == Some("drum-steps") && element.focusable)
        );
        rt.click("drum-step-0-0");
        rt.frame(0.016);
        assert_eq!(focused_key(&rt).as_deref(), Some("drum-steps"));
        assert_eq!(step_value(&rt.state, id, 0, 0), 100);

        key(&mut rt, rune::Key::Right);
        assert_eq!((rt.state.drums.row, rt.state.drums.step), (0, 1));
        assert_eq!(focused_key(&rt).as_deref(), Some("drum-steps"));
        key(&mut rt, rune::Key::Enter);
        assert_eq!(step_value(&rt.state, id, 0, 1), 100);
        key(&mut rt, rune::Key::Delete);
        assert_eq!(step_value(&rt.state, id, 0, 1), 0);
        key(&mut rt, rune::Key::Text(" ".into()));
        assert_eq!(step_value(&rt.state, id, 0, 1), 100);
        assert!(rt.accessibility_action("drum-step-0-1", rune::accesskit::Action::Click, None));
        rt.frame(0.016);
        assert_eq!(step_value(&rt.state, id, 0, 1), 0);
        key(&mut rt, rune::Key::Down);
        assert_eq!((rt.state.drums.row, rt.state.drums.step), (1, 1));
        assert_eq!(focused_key(&rt).as_deref(), Some("drum-steps"));
        Ok(())
    }

    #[test]
    fn drag_paints_a_row_of_hits_as_one_undo_step() -> anyhow::Result<()> {
        let (mut rt, _project) = studio_runtime()?;
        rt.frame(0.0);
        let (_, _, id) = drum_clip(&rt.state).expect("night market has drum clips");
        assert_eq!(step_value(&rt.state, id, 0, 0), 0, "fixture starts empty");
        let start = rt.find("drum-step-0-0").expect("first kick cell");
        let end = rt.find("drum-step-0-3").expect("fourth kick cell");
        rt.pointer_down(start.0, start.1);
        rt.frame(0.016);
        assert_eq!(
            step_value(&rt.state, id, 0, 0),
            0,
            "the stroke previews in memory before any edit"
        );
        rt.pointer_move((start.0 + end.0) / 2., start.1);
        rt.frame(0.016);
        rt.pointer_move(end.0, end.1);
        rt.frame(0.016);
        rt.pointer_up(end.0, end.1);
        rt.frame(0.016);
        for step in 0..4 {
            assert_eq!(step_value(&rt.state, id, 0, step), 100, "step {step}");
        }
        assert_eq!(step_value(&rt.state, id, 0, 4), 0, "the stroke stops");
        assert!(rt.state.song.ctl.undo()?, "one undo for the whole stroke");
        for step in 0..4 {
            assert_eq!(step_value(&rt.state, id, 0, step), 0);
        }
        assert!(rt.state.song.ctl.redo()?);
        assert_eq!(step_value(&rt.state, id, 0, 3), 100);
        Ok(())
    }

    #[test]
    fn paint_over_a_hit_and_toggle_erase_each_group_one_stroke() -> anyhow::Result<()> {
        let (mut rt, _project) = studio_runtime()?;
        rt.frame(0.0);
        let (_, _, id) = drum_clip(&rt.state).expect("drum clip");
        rt.click("drum-step-0-0");
        rt.click("drum-velocity-40");
        let row = |s: &Studio| [0, 1, 2].map(|step| step_value(s, id, 0, step));
        assert_eq!(row(&rt.state), [100, 0, 0]);
        for (mode, expected) in [("drum-paint", 40), ("drum-toggle", 0)] {
            rt.click(mode);
            let depth = rt.state.song.ctl.undo_stack().undo_len();
            let (x, y) = rt.find("drum-step-0-0").expect("first kick");
            let (end, _) = rt.find("drum-step-0-2").expect("third kick");
            rt.pointer_down(x, y);
            rt.frame(0.016);
            rt.pointer_move(end, y);
            rt.frame(0.016);
            rt.pointer_up(end, y);
            rt.frame(0.016);
            assert_eq!(row(&rt.state), [expected; 3]);
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        }
        assert!(rt.state.song.ctl.undo()?);
        assert_eq!(row(&rt.state), [40; 3]);
        assert!(rt.state.song.ctl.undo()?);
        assert_eq!(row(&rt.state), [100, 0, 0]);
        Ok(())
    }

    #[test]
    fn pad_track_previews_then_commits_once_only_for_the_original_pad() -> anyhow::Result<()> {
        let (mut rt, _project) = studio_runtime()?;
        rt.frame(0.);
        let (_, _, id) = drum_clip(&rt.state).unwrap();
        let (x, y) = rt.find("drum-pitch-track").unwrap();
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        let target: i8 = if rt.state.song.ctl.drum_rack(id)?.pads[0].pitch == 12 {
            -12
        } else {
            12
        };
        let end = x + f32::from(target) * 6.;
        for attempt in 0..3 {
            rt.update(|s, _| s.drums.row = 0);
            rt.frame(0.016);
            rt.pointer_down(x, y);
            rt.pointer_move(end, y);
            rt.frame(0.016);
            assert_eq!(
                rt.state.drums.pad_drag.as_ref().unwrap().value,
                f32::from(target)
            );
            assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
            match attempt {
                0 => {
                    rt.key(rune::KeyEvent::from(rune::Key::Escape));
                }
                1 => {
                    rt.update(|s, _| s.drums.row = 1);
                }
                _ => {}
            }
            rt.frame(0.016);
            rt.pointer_up(end, y);
            rt.frame(0.016);
            if attempt < 2 {
                assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
                assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
            }
        }
        assert_eq!(rt.state.song.ctl.drum_rack(id)?.pads[0].pitch, target);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn stationary_toggle_commits_once_across_a_preview_frame() -> anyhow::Result<()> {
        let (mut rt, _project) = studio_runtime()?;
        rt.frame(0.0);
        let (_, _, id) = drum_clip(&rt.state).expect("drum clip");
        let cell = "drum-step-0-0";
        let (x, y) = rt.find(cell).expect("first kick cell");
        for (before, after) in [(0, 100), (100, 0)] {
            let depth = rt.state.song.ctl.undo_stack().undo_len();
            // Unlike Runtime::click, let Rune rebuild the cell and its handlers
            // from the live preview before releasing at the same point.
            rt.pointer_down(x, y);
            rt.frame(0.016);
            let preview = rt
                .elements()
                .into_iter()
                .find(|el| el.key.as_deref() == Some(cell))
                .and_then(|el| el.label)
                .expect("step label");
            assert!(preview.ends_with(&format!("velocity {after}")), "{preview}");
            assert_eq!(step_value(&rt.state, id, 0, 0), before);
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);

            rt.pointer_up(x, y);
            rt.frame(0.016);
            assert_eq!(step_value(&rt.state, id, 0, 0), after);
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        }
        assert!(rt.state.song.ctl.undo()?);
        assert_eq!(step_value(&rt.state, id, 0, 0), 100);
        assert!(rt.state.song.ctl.redo()?);
        assert_eq!(step_value(&rt.state, id, 0, 0), 0);
        Ok(())
    }

    #[test]
    fn click_toggles_one_step_without_a_stroke_edit() -> anyhow::Result<()> {
        let (mut rt, _project) = studio_runtime()?;
        rt.frame(0.0);
        let (_, _, id) = drum_clip(&rt.state).expect("drum clip");
        assert_eq!(step_value(&rt.state, id, 0, 0), 0);
        rt.click("drum-step-0-0");
        rt.frame(0.016);
        assert_eq!(step_value(&rt.state, id, 0, 0), 100);
        assert_eq!(
            step_value(&rt.state, id, 0, 1),
            0,
            "a click is not a stroke"
        );
        assert!(rt.state.song.ctl.undo()?);
        assert_eq!(step_value(&rt.state, id, 0, 0), 0);
        Ok(())
    }

    #[test]
    fn right_click_erases_a_hit_and_a_cancelled_stroke_publishes_nothing() -> anyhow::Result<()> {
        let (mut rt, _project) = studio_runtime()?;
        rt.frame(0.0);
        let (_, _, id) = drum_clip(&rt.state).expect("drum clip");
        // Hat row (pad 2) carries the fixture's hits.
        let hit_step = (0..16)
            .find(|&step| step_value(&rt.state, id, 2, step) != 0)
            .expect("fixture hats have hits");
        rt.click("drum-paint");
        rt.frame(0.016);
        let before = step_value(&rt.state, id, 2, hit_step);
        let key = format!("drum-step-2-{hit_step}");
        let (x, y) = rt.find(&key).expect("hit cell");
        rt.secondary_down(x, y);
        rt.frame(0.016);
        rt.secondary_up(x, y);
        rt.frame(0.016);
        assert_eq!(step_value(&rt.state, id, 2, hit_step), 0);
        assert!(rt.state.song.ctl.undo()?);
        assert_eq!(step_value(&rt.state, id, 2, hit_step), before);

        // Escape mid-stroke: the preview is discarded without any edit.
        let undo_depth_was_dirty = rt.state.song.ctl.undo_stack().is_dirty();
        let start = rt.find("drum-step-0-0").expect("kick cell");
        let end = rt.find("drum-step-0-3").expect("kick cell");
        rt.pointer_down(start.0, start.1);
        rt.pointer_move(end.0, end.1);
        rt.frame(0.016);
        rt.key(rune::KeyEvent::from(rune::Key::Escape));
        rt.pointer_up(end.0, end.1);
        rt.frame(0.016);
        assert_eq!(step_value(&rt.state, id, 0, 0), 0);
        assert_eq!(step_value(&rt.state, id, 0, 2), 0);
        assert!(!rt.state.song.ctl.undo()?, "cancel must not leave edits");
        assert_eq!(
            rt.state.song.ctl.undo_stack().is_dirty(),
            undo_depth_was_dirty
        );
        Ok(())
    }
}
