//! Passive cross-track reference. Only geometry crosses into the active
//! editor. No foreign recipe indices are exposed to any note gesture.
use super::{Clip, Controller, Palette, Studio, Viewport, length};
use rizz_core::{ClipId, ConstantTempoMap, ProjectId, TimeMap, Track, TrackId};
use rizz_engine::forge_score::MidiPlacement;
use rune::{El, Shape};
use std::{cell::RefCell, ops::Range};

pub(super) const BUTTON: &str = "notes-ghost-track";
const MAX_SCAN: usize = 512;
const MAX_DECODE: usize = 16;
const MAX_NOTES: usize = 8192;
const MAX_DRAW: usize = 512;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Choice {
    session: ProjectId,
    owner: TrackId,
    other: TrackId,
}

#[derive(PartialEq, Eq)]
struct Query {
    tracks: Choice,
    active: ClipId,
    revision: u64,
    rate: u32,
    ticks: Range<i64>,
    keys: Vec<u8>,
}

#[derive(Default)]
struct Layer {
    // Pitch and horizontal fractions of the visible source interval.
    bars: Vec<(u8, f32, f32)>,
    limited: bool,
}

#[derive(Default)]
pub(super) struct State {
    choice: Option<Choice>,
    cache: RefCell<Option<(Query, Layer)>>,
}

pub(super) fn select(s: &mut Studio, number: Option<usize>) -> Result<String, &'static str> {
    let number = number.ok_or("Enter a track number or 0 for off")?;
    if number == 0 {
        s.notes.comparison = State::default();
        return Ok("Ghost notes off".into());
    }
    let tracks = s.song.doc().tracks();
    let owner = tracks.get(s.track).ok_or("Select a MIDI clip first")?.id();
    let other = tracks
        .get(number - 1)
        .ok_or("No such track · enter another number")?;
    if owner == other.id() {
        return Err("Choose a different track or 0 for off");
    }
    let choice = Choice {
        session: s.session_id,
        owner,
        other: other.id(),
    };
    let message = format!(
        "Ghost MIDI · {number} {} · visible overlap only · 0 turns off",
        other.name()
    );
    s.notes.comparison = State {
        choice: Some(choice),
        ..Default::default()
    };
    Ok(message)
}

/// Invert the active clip's rounded frame schedule. A cut can leave only a
/// fraction of the first or last source tick; interpolate within that tick
/// rather than treating a slip as an integer song-tick offset.
struct Window<'a> {
    placement: MidiPlacement<'a>,
    ticks: Range<i64>,
    visible: Range<f64>,
    frames: Range<i64>,
}

impl<'a> Window<'a> {
    fn new(placement: MidiPlacement<'a>, ticks: Range<i64>) -> Option<Self> {
        let frames = placement.scheduled_frames(ticks.start, ticks.end - ticks.start)?;
        let visible = placement.visible_source_ticks(ticks.clone())?;
        Some(Self {
            placement,
            ticks,
            visible,
            frames,
        })
    }

    fn x(&self, frame: i64) -> Option<f32> {
        let tick = if frame <= self.frames.start {
            self.visible.start
        } else if frame >= self.frames.end {
            self.visible.end
        } else {
            let (mut lo, mut hi) = (self.ticks.start, self.ticks.end);
            while hi - lo > 1 {
                let mid = lo + (hi - lo) / 2;
                let prefix = self
                    .placement
                    .scheduled_frames(self.ticks.start, mid - self.ticks.start);
                if prefix.is_none_or(|p| p.end <= frame) {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            let cell = self.placement.scheduled_frames(lo, 1)?;
            let a = self.visible.start.max(lo as f64);
            let b = self.visible.end.min(hi as f64);
            a + (b - a) * (frame - cell.start) as f64 / (cell.end - cell.start) as f64
        };
        Some(((tick - self.ticks.start as f64) / (self.ticks.end - self.ticks.start) as f64) as f32)
    }
}

fn project(s: &Studio, clip: &Clip, track: &Track, q: &Query) -> Layer {
    let mut layer = Layer::default();
    let Some(view) = s
        .song
        .ctl
        .midi_placement(clip)
        .and_then(|p| Window::new(p, q.ticks.clone()))
    else {
        return layer;
    };
    let Ok(map) = ConstantTempoMap::new(s.song.doc().tempo(), q.rate) else {
        return layer;
    };
    // Starts are sorted, ends are not: an older, overlapping sustained
    // clip can reach this view even after a more recent one has ended.
    let clips = track.clips();
    let stop = clips.partition_point(|c| map.ticks_to_samples(c.start()).get() < view.frames.end);
    let mut decoded = 0;
    let mut remaining = MAX_NOTES;
    for (seen, other) in clips[..stop].iter().rev().enumerate() {
        if seen == MAX_SCAN {
            layer.limited = true;
            break;
        }
        if map.ticks_to_samples(other.end()).get() <= view.frames.start {
            continue;
        }
        if decoded == MAX_DECODE {
            layer.limited = true;
            break;
        }
        decoded += 1;
        let Ok(grid) = Controller::midi_grid(other) else {
            continue;
        };
        let Some(placement) = s.song.ctl.midi_placement(other) else {
            continue;
        };
        for n in grid.notes {
            if remaining == 0 || layer.bars.len() == MAX_DRAW {
                layer.limited = true;
                return layer;
            }
            remaining -= 1;
            if q.keys.binary_search(&n.key).is_err() {
                continue;
            }
            let Some(edge) = placement.scheduled_frames(n.start, n.duration) else {
                continue;
            };
            if edge.start >= view.frames.end || edge.end <= view.frames.start {
                continue;
            }
            if let (Some(x0), Some(x1)) = (view.x(edge.start), view.x(edge.end)) {
                layer.bars.push((n.key, x0, x1));
            }
        }
    }
    layer
}

fn overlay(
    s: &Studio,
    clip: &Clip,
    vp: Viewport,
    span: i64,
    width: f32,
    row_h: f32,
    pitches: &[u8],
) -> Option<(String, String, Option<El>)> {
    let state = &s.notes.comparison;
    let tracks = state.choice?;
    let doc = s.song.doc();
    if tracks.session != s.session_id || doc.tracks().get(s.track)?.id() != tracks.owner {
        return None;
    }
    let (index, track) = doc
        .tracks()
        .iter()
        .enumerate()
        .find(|(_, t)| t.id() == tracks.other)?;
    let q = Query {
        tracks,
        active: clip.id(),
        revision: s.song.ctl.document_revision(),
        rate: s.song.ctl.render_rate(),
        ticks: vp.start()..vp.start() + span,
        keys: pitches.to_vec(),
    };
    let mut cache = state.cache.borrow_mut();
    if cache.as_ref().is_none_or(|(last, _)| last != &q) {
        let layer = project(s, clip, track, &q);
        *cache = Some((q, layer));
    }
    let (_, layer) = cache.as_ref()?;
    let number = index + 1;
    let mark = if layer.limited { "+" } else { "" };
    let label = format!("G {number}{mark}");
    let limit = if layer.limited {
        " · partial view (display limit)"
    } else {
        ""
    };
    let detail = format!(
        "Ghost MIDI · {number} {} · {} visible notes{limit}. Enter a track number, or 0 for off.",
        track.name(),
        layer.bars.len()
    );
    let paint = (!layer.bars.is_empty()).then(|| {
        let mut shape = Shape::new();
        let height = row_h * pitches.len() as f32;
        let line = (row_h * 0.42).clamp(1., 4.);
        let color = s.direction().tokens().warning.alpha(0.72);
        for &(key, a, b) in &layer.bars {
            let Ok(row) = pitches.binary_search(&key) else {
                continue;
            };
            let y = (pitches.len() - row) as f32 * row_h - line;
            shape = shape.rect([a * width, y, (b - a) * width, line], color);
        }
        rune::canvas(shape.view_box(width, height))
            .key("roll-comparison")
            .size(width, height)
            .a11y_hidden()
    });
    Some((label, detail, paint))
}

pub(super) fn view(
    s: &Studio,
    p: &Palette,
    clip: &Clip,
    vp: Viewport,
    span: i64,
    width: f32,
    row_h: f32,
    pitches: &[u8],
) -> (El, Option<El>) {
    let layer = overlay(s, clip, vp, span, width, row_h, pitches);
    let active = layer.is_some();
    let (label, help, paint) = layer.unwrap_or_else(|| {
        (
            "Ghost".into(),
            "Compare another MIDI track by number. Zero turns ghosts off.".into(),
            None,
        )
    });
    let button = p
        .control(BUTTON, &label, 58., active, |_| {})
        .size(58. * p.scale, 20. * p.scale)
        .label(help.clone())
        .help(help)
        .on_press(length::comparison_entry);
    (button, paint)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes::{
        batch, current,
        tests::{cell_key, key, studio_runtime_sized},
    };
    use rune::{Key, Runtime};
    use std::sync::Arc;

    fn choose(rt: &mut Runtime<Studio>, number: &str) {
        rt.click(BUTTON);
        rt.frame(0.016);
        assert!(rt.find("notes-ghost-entry").is_some());
        rt.paste(number);
        rt.frame(0.016);
        key(rt, Key::Enter);
    }

    fn bars(s: &Studio) -> Vec<(u8, f32, f32)> {
        s.notes
            .comparison
            .cache
            .borrow()
            .as_ref()
            .unwrap()
            .1
            .bars
            .clone()
    }

    #[test]
    fn overlapping_tracks_follow_project_time_zoom_pan_and_owner() -> anyhow::Result<()> {
        let mut rt = studio_runtime_sized(760., 300.)?;
        rt.frame(0.);
        let before = rt.state.song.doc().clone();
        assert!(rt.state.notes.comparison.cache.borrow().is_none());
        // Answer begins one bar after the editor's Lantern call. Its
        // first visible C# starts at local tick 2400, hence 6240 here.
        choose(&mut rt, "6");
        let first = bars(&rt.state)[0];
        assert_eq!(first.0, 61);
        assert!((first.1 - 6240. / 15360.).abs() < 0.0001);
        assert!((first.2 - 6456. / 15360.).abs() < 0.0001);
        for _ in 0..2 {
            rt.click("notes-zoom-in");
            rt.frame(0.016);
        }
        assert!(
            bars(&rt.state).is_empty(),
            "clip starts at the exclusive right edge"
        );
        rt.click("notes-next-bar");
        rt.frame(0.016);
        assert!((bars(&rt.state)[0].1 - 2400. / 3840.).abs() < 0.0001);
        // Change the reference, then change the owner. No self-reference
        // or inherited comparison can appear on Electric silk's own roll.
        choose(&mut rt, "5");
        assert!((bars(&rt.state)[0].1 - 511. / 3840.).abs() < 0.0001);
        rt.update(|s, _| s.select_clip(4, 1));
        rt.frame(0.016);
        assert!(
            !rt.elements()
                .iter()
                .any(|e| !e.exiting && e.key.as_deref() == Some("roll-comparison"))
        );
        assert!(select(&mut rt.state, Some(5)).is_err());
        choose(&mut rt, "0");
        assert!(rt.state.notes.comparison.cache.borrow().is_none());
        assert!(Arc::ptr_eq(rt.state.song.doc(), &before));
        Ok(())
    }

    #[test]
    fn slipped_editor_projects_only_the_surviving_reference_sustain() -> anyhow::Result<()> {
        let mut rt = studio_runtime_sized(760., 300.)?;
        rt.frame(0.);
        choose(&mut rt, "5");
        let active = current(&rt.state).unwrap().clone();
        // Electric silk's first C# lasts from 511 to 1111. Stop the active
        // placement at song-relative 800, then slip its source by 360 ticks.
        rt.state.song.ctl.trim_clip(
            active.id(),
            rizz_core::edit::TrimEdge::End,
            800 - active.length().get(),
        )?;
        rt.state.song.ctl.slip_clip(active.id(), 360)?;
        rt.update(|_, tx| tx.instant());
        rt.frame(0.016);
        let current_bars = bars(&rt.state);
        assert_eq!(current_bars.len(), 2);
        let (_, start, end) = current_bars[0];
        assert!((start - 871. / 15360.).abs() < 0.0001);
        assert!((end - 1160. / 15360.).abs() < 0.0001);
        Ok(())
    }

    #[test]
    fn reference_layer_never_owns_selection_or_paste() -> anyhow::Result<()> {
        let mut rt = studio_runtime_sized(1100., 620.)?;
        rt.frame(0.);
        let source = current(&rt.state).unwrap().clone();
        let foreign = rt.state.song.doc().tracks()[4].clips()[1].clone();
        let original = Controller::midi_grid(&source)?.notes;
        rt.click(&cell_key(&rt.state, 64, 240));
        rt.frame(0.016);
        key(&mut rt, Key::Command('c'));
        choose(&mut rt, "5");
        assert_eq!(batch::indices(&rt.state, &source), [0]);
        // Copy survived the track picker. Paste goes after the selected
        // owner's note, even though a ghost spans that column.
        key(&mut rt, Key::Command('v'));
        let now = Controller::midi_grid(current(&rt.state).unwrap())?.notes;
        assert_eq!(now.len(), original.len() + 1);
        let pasted = now.last().unwrap();
        assert_eq!(
            (pasted.start, pasted.key, pasted.duration, pasted.velocity),
            (720, 64, 360, 87)
        );
        assert!(Arc::ptr_eq(
            &foreign,
            &rt.state.song.doc().tracks()[4].clips()[1]
        ));
        Ok(())
    }
}
