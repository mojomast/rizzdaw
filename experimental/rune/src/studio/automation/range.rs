//! Off-thread phrase edits shared by effect, mixer and rack envelopes. Half-open
//! ranges preserve leading silence, so duplicating a bar stays on the beat.
use super::{
    Control, Document, El, MixAutomationLane, PPQ, Palette, Point, Shape, Studio, el, mix,
};
use anyhow::{Context, Result, ensure};
use rizz_core::{ConstantTempoMap, Ticks, TimeMap, TrackId};
use rizz_dsp::forge::params::Descriptor;
use rizz_engine::automation::MAX_POINTS;
use rizz_engine::forge_node::lanes::RackInputs;
use rizz_vm::forge::control::{parse, readout};
use rune::{TextEdit, TextStyle, text_input};
use std::{ops::Range, sync::Arc};

#[derive(Clone, Copy)]
pub(crate) enum Owner {
    Fx(Control),
    Macro(TrackId, usize),
    Mix(mix::Control),
}

impl Owner {
    fn compatible(self, other: Self) -> bool {
        match (self, other) {
            (Self::Fx(a), Self::Fx(b)) => std::ptr::eq(a.desc, b.desc),
            (Self::Macro(..), Self::Macro(..)) => true,
            (Self::Mix(a), Self::Mix(b)) => a.lane == b.lane,
            _ => false,
        }
    }
    pub(super) fn points(self, s: &Studio) -> Result<Vec<Point>> {
        Ok(match self {
            Self::Fx(c) => {
                s.song
                    .ctl
                    .automation_lane(c.target, c.device, c.desc.key)?
                    .points
            }
            Self::Macro(id, i) => s.song.ctl.rack_macro_lane(id, i)?.points,
            Self::Mix(control) => control.points(s)?,
        })
    }
    fn label(self) -> String {
        match self {
            Self::Fx(c) => format!(
                "{} · {} to {}",
                c.desc.name,
                c.value(c.desc.min.into()),
                c.value(c.desc.max.into())
            ),
            Self::Macro(_, i) => format!("Rack M{i} · 0 to 100%"),
            Self::Mix(c) => match c.lane {
                MixAutomationLane::Volume => "Volume offset · −60 to +12 dB",
                MixAutomationLane::Pan => "Pan offset · −1 to +1",
                MixAutomationLane::Filter => "Cutoff · 20 to 20000 Hz · log sweep",
            }
            .to_owned(),
        }
    }
}

pub(crate) struct Phrase {
    owner: Owner,
    points: Vec<Point>,
}

// Capture once with the immutable edit snapshot. Parsing a track's extension
// object should never be part of drawing each frame or touching the audio path.
#[derive(Clone, Copy)]
struct Scale {
    desc: &'static Descriptor,
    start: f64,
    end: f64,
}

impl Scale {
    fn for_owner(owner: Owner, doc: &Document) -> Option<Self> {
        let Owner::Macro(id, number) = owner else {
            return None;
        };
        let track = doc.track(id)?;
        track.native_instrument()?;
        let (desc, start, end) = RackInputs::read(track).ok()??.single_control(number)?;
        matches!(desc.unit, "Hz" | "s").then_some(Self { desc, start, end })
    }

    fn label(self) -> String {
        let format = |value| readout(self.desc, &serde_json::json!(value));
        format!(
            "{} · {} → {}",
            self.desc.key,
            format(self.start),
            format(self.end)
        )
    }

    fn macro_value(self, text: &str) -> Result<f64> {
        // The shared parser returns the normalized descriptor coordinate.
        // Invert the rack's normalized sweep, not a straight line in Hz.
        let normalized = parse(self.desc, text)
            .map_err(anyhow::Error::msg)?
            .as_f64()
            .context("Expected a continuous Forge value")?;
        let x = (normalized - self.start) / (self.end - self.start);
        ensure!(
            (0.0..=1.0).contains(&x),
            "Outside mapped range · {}",
            self.label()
        );
        Ok(x)
    }
}

pub(super) struct Editor {
    owner: Owner,
    scale: Option<Scale>,
    snapshot: Arc<Document>,
    revision: u64,
    rate: u32,
    source: Vec<Point>,
    fields: [TextEdit; 4],
    status: String,
}

#[derive(Clone, Copy)]
enum Action {
    Copy,
    CopyTo,
    Paste,
    Duplicate,
    ToLoop,
    MoveToLoop,
    Move,
    Delete,
    Value,
    Curve(Shape),
}

struct SegmentCopy {
    bounds: Range<i64>,
    destination: i64,
    first: i64,
    last: i64,
    count: usize,
}

pub(crate) fn escape(s: &mut Studio, tx: &mut rune::Tx) -> bool {
    if s.automation.range.take().is_none() {
        return false;
    }
    tx.focus("auto-range", true);
    tx.instant();
    true
}

struct LoopCopy {
    start: i64,
    first: i64,
    last: i64,
    count: usize,
}

struct LoopMove {
    bounds: Range<i64>,
    shift: i64,
    points: LoopCopy,
    // One pair per edited span. Adjacent spans share a boundary.
    guards: [Option<Point>; 4],
}

fn tick(field: &TextEdit) -> Result<i64> {
    let t = field
        .text
        .trim()
        .parse::<i64>()
        .context("Enter a whole tick")?;
    ensure!(t >= 0, "Ticks start at zero");
    Ok(t)
}

// The mixer compiles point times to rounded frames before interpolation.
// Keep the stored values in physical units (including Hz) until publication.
// This pins the requested parameter target, not the filter's slew state.
fn guard_value(
    map: &ConstantTempoMap,
    lane: MixAutomationLane,
    source: &[Point],
    tick: i64,
) -> Result<f64> {
    let time = |t| map.ticks_to_samples(Ticks(t)).get();
    let frame = time(tick);
    let i = source.partition_point(|p| p.tick < tick);
    if i == 0 || i == source.len() {
        return source
            .get(i.saturating_sub(1))
            .map(|p| p.value)
            .context("Empty lane");
    }
    let [a, b] = [source[i - 1], source[i]].map(|p| Point {
        tick: time(p.tick),
        ..p
    });
    ensure!(
        a.tick < frame && frame < b.tick,
        "Boundary points share a sample"
    );
    mix::value_at(lane, &[a, b], frame).context("Empty lane")
}

impl Editor {
    fn value(&self) -> Result<f64> {
        let text = self.fields[3].text.trim();
        match self.owner {
            Owner::Mix(c) => {
                let text = text.to_ascii_lowercase();
                let (number, factor) = match c.lane {
                    MixAutomationLane::Volume => (text.strip_suffix("db").unwrap_or(&text), 1.),
                    MixAutomationLane::Pan => (text.as_str(), 1.),
                    MixAutomationLane::Filter => match text.strip_suffix("khz") {
                        Some(khz) => (khz, 1000.),
                        None => (text.strip_suffix("hz").unwrap_or(&text), 1.),
                    },
                };
                let value = number
                    .trim()
                    .parse::<f64>()
                    .context("Enter a numeric mixer value")?
                    * factor;
                let (lo, hi) = c.lane.range();
                ensure!(
                    (f64::from(lo)..=f64::from(hi)).contains(&value),
                    "Outside {}",
                    self.owner.label()
                );
                Ok(value)
            }
            Owner::Macro(..) => {
                // Bare numbers retain their established percentage meaning.
                let number = text.strip_suffix('%').unwrap_or(text).trim();
                if let Ok(percent) = number.parse::<f64>() {
                    ensure!((0.0..=100.).contains(&percent), "Enter 0 to 100%");
                    return Ok(percent / 100.);
                }
                let scale = self.scale.context("Enter a macro percentage")?;
                let lower = text.to_ascii_lowercase();
                ensure!(
                    match scale.desc.unit {
                        "Hz" => lower.ends_with("hz") || lower.ends_with('k'),
                        "s" => lower.ends_with('s'),
                        _ => false,
                    },
                    "Enter a percentage or include {}",
                    scale.desc.unit
                );
                scale.macro_value(text)
            }
            Owner::Fx(c) => {
                let value = text.parse::<f64>().context("Enter a numeric value")?;
                ensure!(value.is_finite(), "Enter a finite value");
                // Decimal endpoints such as Q=0.1 must survive f32 descriptor bounds.
                let v = value as f32;
                Ok(if v == c.desc.min || v == c.desc.max {
                    f64::from(v)
                } else {
                    value
                })
            }
        }
    }

    fn bounds(&self) -> Result<Range<i64>> {
        let a = tick(&self.fields[0])?;
        let b = tick(&self.fields[1])?;
        ensure!(a < b, "End tick must follow start");
        Ok(a..b)
    }

    fn selection(&self) -> Result<Phrase> {
        let range = self.bounds()?;
        let points: Vec<_> = self
            .source
            .iter()
            .filter(|p| range.contains(&p.tick))
            .map(|p| Point {
                tick: p.tick - range.start,
                ..*p
            })
            .collect();
        ensure!(!points.is_empty(), "No points in this range");
        Ok(Phrase {
            owner: self.owner,
            points,
        })
    }

    // The range can include silence before and after the selected points.
    // Reserve that whole duration, even when the last point would fit on its
    // own. An existing point exactly at the loop end belongs to the next bar.
    fn loop_target(&self) -> Result<LoopCopy> {
        ensure!(matches!(self.owner, Owner::Mix(_)), "Select a mixer lane");
        let (a, b) = self
            .snapshot
            .loop_range()
            .context("Set a destination rehearsal loop")?;
        let (start, end) = (a.get(), b.get());
        let bounds = self.bounds()?;
        ensure!(start >= 0 && end > start, "Invalid rehearsal loop");
        ensure!(
            bounds.end <= start || end <= bounds.start,
            "Loop overlaps the source range"
        );
        ensure!(
            bounds.end - bounds.start <= end - start,
            "Loop is shorter than the selected range"
        );
        // Stored lanes are ordered. Preflight and preview do not allocate a
        // second copy of the lane on each frame.
        let lower = |t| self.source.partition_point(|p| p.tick < t);
        let from = lower(bounds.start);
        let to = lower(bounds.end);
        ensure!(from < to, "No points in this range");
        ensure!(
            lower(start) == lower(end),
            "Loop already contains automation points"
        );
        let count = to - from;
        // Each offset is strictly below the proven loop length.
        let mapped = |i: usize| start + (self.source[i].tick - bounds.start);
        Ok(LoopCopy {
            start,
            first: mapped(from),
            last: mapped(to - 1),
            count,
        })
    }

    fn loop_copy(&self) -> Result<LoopCopy> {
        let points = self.loop_target()?;
        ensure!(
            self.source.len() + points.count <= 1024,
            "Mixer lane point limit reached"
        );
        Ok(points)
    }

    fn loop_move(&self) -> Result<LoopMove> {
        let Owner::Mix(control) = self.owner else {
            anyhow::bail!("Select a mixer lane")
        };
        let points = self.loop_target()?;
        let bounds = self.bounds()?;
        // Never silently split a selected attack into a stationary boundary
        // plus a copy. The first edge needs room to anchor both envelopes.
        ensure!(
            points.first > points.start,
            "Move needs a pickup · start the range before the first point"
        );
        let shift = points.start - bounds.start;
        let mapped_end = bounds
            .end
            .checked_add(shift)
            .context("Move exceeds timeline")?;
        let mut edges = [bounds.start, bounds.end, points.start, mapped_end];
        edges.sort_unstable();
        let mut guards = [None; 4];
        let map = ConstantTempoMap::new(self.snapshot.tempo(), self.rate)?;
        for (i, tick) in edges.into_iter().enumerate() {
            if (i > 0 && edges[i - 1] == tick)
                || self.source.binary_search_by_key(&tick, |p| p.tick).is_ok()
            {
                continue;
            }
            // Evaluate every boundary against the original lane, including
            // logarithmic cutoff. A longer loop retains its unused suffix.
            let value = guard_value(&map, control.lane, &self.source, tick)?;
            guards[i] = Some(Point {
                tick,
                value,
                shape: Shape::Linear,
            });
        }
        ensure!(
            self.source.len() + guards.iter().flatten().count() <= 1024,
            "No room for boundary points"
        );
        Ok(LoopMove {
            bounds,
            shift,
            points,
            guards,
        })
    }

    fn segment_copy(&self) -> Result<SegmentCopy> {
        let bounds = self.bounds()?;
        let destination = tick(&self.fields[2])?;
        let len = bounds
            .end
            .checked_sub(bounds.start)
            .context("Invalid automation range")?;
        let dest_end = destination
            .checked_add(len)
            .context("Point exceeds timeline")?;
        ensure!(
            bounds.end <= destination || dest_end <= bounds.start,
            "Destination overlaps the source range"
        );
        let lower = |t| self.source.partition_point(|p| p.tick < t);
        let from = lower(bounds.start);
        let to = lower(bounds.end);
        ensure!(from < to, "No points in this range");
        ensure!(
            lower(destination) == lower(dest_end),
            "Destination range occupied · choose an empty range"
        );
        let count = to - from;
        let limit = if matches!(self.owner, Owner::Mix(_)) {
            1024
        } else {
            MAX_POINTS
        };
        ensure!(
            self.source.len() + count <= limit,
            "Lane point limit reached"
        );
        let mut first = i64::MAX;
        let mut last = i64::MIN;
        for pt in &self.source[from..to] {
            let target = destination
                .checked_add(pt.tick - bounds.start)
                .context("Point exceeds timeline")?;
            first = first.min(target);
            last = last.max(target);
        }
        Ok(SegmentCopy {
            bounds,
            destination,
            first,
            last,
            count,
        })
    }

    fn owner_current(&self, s: &Studio) -> bool {
        if s.lost
            || s.automation.active()
            || s.automation.drag.is_some()
            || self.revision != s.song.ctl.document_revision()
            || !Arc::ptr_eq(&self.snapshot, s.song.doc())
        {
            return false;
        }
        let selected = s.song.doc().tracks().get(s.track).map(|t| t.id());
        match self.owner {
            Owner::Fx(c) => {
                let track_ok = match c.target {
                    rizz_core::edit::DeviceTarget::Track(id) => {
                        !s.automation.master && selected == Some(id)
                    }
                    rizz_core::edit::DeviceTarget::Master => s.automation.master,
                };
                track_ok && s.automation.mixer.is_none() && !s.automation.rack
            }
            Owner::Macro(id, _) => s.automation.rack && selected == Some(id),
            Owner::Mix(c) => c.matches_lane(s) && selected == Some(c.track),
        }
    }

    fn changed(&self, action: Action, copy: Option<&Phrase>) -> Result<Vec<Point>> {
        let mut output = self.source.clone();
        if matches!(action, Action::MoveToLoop) {
            let plan = self.loop_move()?;
            for point in &mut output {
                if plan.bounds.contains(&point.tick) {
                    point.tick = point
                        .tick
                        .checked_add(plan.shift)
                        .context("Move exceeds timeline")?;
                }
            }
            output.extend(plan.guards.into_iter().flatten());
            output.sort_unstable_by_key(|p| p.tick);
            ensure!(
                output.windows(2).all(|w| w[0].tick < w[1].tick),
                "Move would merge points"
            );
            return Ok(output);
        }
        let mut incoming;
        let destination;
        if matches!(action, Action::Paste) {
            let phrase = copy.context("Copy automation first")?;
            ensure!(
                self.owner.compatible(phrase.owner),
                "Paste into a matching mixer lane, effect parameter or rack macro"
            );
            incoming = phrase.points.clone();
            destination = tick(&self.fields[2])?;
        } else {
            let bounds = self.bounds()?;
            incoming = self.selection()?.points;
            if !matches!(action, Action::Duplicate | Action::ToLoop) {
                output.retain(|p| !bounds.contains(&p.tick));
            }
            destination = match action {
                Action::Move => tick(&self.fields[2])?,
                Action::Duplicate => bounds.end,
                Action::ToLoop => self.loop_copy()?.start,
                Action::Delete => return Ok(output),
                Action::Value => {
                    let value = self.value()?;
                    for p in &mut incoming {
                        p.value = value;
                    }
                    bounds.start
                }
                Action::Curve(shape) => {
                    ensure!(
                        !matches!(self.owner, Owner::Mix(_)),
                        "Mixer interpolation is fixed"
                    );
                    for p in &mut incoming {
                        p.shape = shape;
                    }
                    bounds.start
                }
                Action::Copy | Action::CopyTo | Action::Paste | Action::MoveToLoop => {
                    anyhow::bail!("Invalid edit")
                }
            };
        }
        let limit = if matches!(self.owner, Owner::Mix(_)) {
            1024
        } else {
            MAX_POINTS
        };
        ensure!(
            incoming.len() + output.len() <= limit,
            "Lane point limit reached"
        );
        for pt in &mut incoming {
            pt.tick = pt
                .tick
                .checked_add(destination)
                .context("Point exceeds timeline")?;
        }
        output.extend(incoming);
        output.sort_unstable_by_key(|p| p.tick);
        ensure!(
            output.windows(2).all(|w| w[0].tick != w[1].tick),
            "Destination tick occupied · choose a clear position"
        );
        Ok(output)
    }

    fn apply(&mut self, s: &mut Studio, action: Action) -> Result<()> {
        ensure!(
            !s.lost
                && !s.automation.active()
                && s.automation.drag.is_none()
                && self.revision == s.song.ctl.document_revision()
                && Arc::ptr_eq(&self.snapshot, s.song.doc()),
            "Project changed · return to graph and select again"
        );
        let selected = s.song.doc().tracks().get(s.track).map(|t| t.id());
        let target = match self.owner {
            Owner::Fx(c) => c.target,
            Owner::Macro(id, _) => rizz_core::edit::DeviceTarget::Track(id),
            Owner::Mix(c) => {
                ensure!(c.current(s), "Mixer lane changed · select again");
                ensure!(
                    !matches!(action, Action::MoveToLoop) || self.rate == s.song.ctl.render_rate(),
                    "Sample rate changed · select again"
                );
                rizz_core::edit::DeviceTarget::Track(c.track)
            }
        };
        if let rizz_core::edit::DeviceTarget::Track(id) = target {
            ensure!(selected == Some(id), "Track changed · select again");
        }
        if matches!(action, Action::Copy) {
            let phrase = self.selection()?;
            self.status = format!(
                "Copied {} points · paste at the destination tick",
                phrase.points.len()
            );
            s.automation_copy = Some(phrase);
            return Ok(());
        }
        if matches!(action, Action::CopyTo) {
            let Owner::Fx(c) = self.owner else {
                anyhow::bail!("Select an effect automation lane");
            };
            ensure!(
                self.owner_current(s),
                "Project changed · return to graph and select again"
            );
            let plan = self.segment_copy()?;
            s.run(|ctl| {
                ctl.copy_automation_segment(
                    &self.snapshot,
                    self.revision,
                    c.target,
                    c.device,
                    c.desc.key,
                    plan.bounds.clone(),
                    plan.destination,
                )
                .map(|_| ())
            });
            ensure!(s.notice.is_empty(), "{}", s.notice);
            s.automation.selected = Some(c);
            s.automation.tick = Some(plan.first);
            return Ok(());
        }
        let points = self.changed(action, s.automation_copy.as_ref())?;
        s.run(|ctl| match self.owner {
            Owner::Mix(c) => ctl.replace_mix_points(
                &self.snapshot,
                c.revision,
                c.track,
                c.lane,
                points
                    .into_iter()
                    .map(|p| rizz_engine::mix::Point {
                        tick: p.tick,
                        value: p.value as f32,
                    })
                    .collect(),
            ),
            Owner::Fx(c) => ctl.replace_automation_points(
                &self.snapshot,
                c.target,
                c.device,
                c.desc.key,
                points,
            ),
            Owner::Macro(track, index) => {
                ctl.replace_macro_points(&self.snapshot, track, index, points)
            }
        });
        ensure!(s.notice.is_empty(), "{}", s.notice);
        if matches!(self.owner, Owner::Mix(_)) {
            s.automation.tick = None;
        }
        Ok(())
    }

    pub(super) fn view(&self, s: &Studio, p: &Palette, w: f32, h: f32) -> El {
        let u = p.scale.min(w / 760.).min(h / 360.);
        let count = self
            .bounds()
            .map(|r| self.source.iter().filter(|pt| r.contains(&pt.tick)).count())
            .unwrap_or(0);
        let mut panel=el().key("range-editor").role("group").label("Edit automation range").size(w,h).fill(p.bg)
            .on_key_preview(|s: &mut Studio, event, tx| {
                event.key == rune::Key::Escape && escape(s, tx)
            })
            .child(p.label(format!("Edit points  ·  {}",self.owner.label()),17.,700.,p.accent).absolute(24.*u,24.*u))
            .child(p.control("range-back","Back to graph",132.,false,|s|s.automation.range=None).absolute(622.*u,18.*u))
            .child(p.label(format!("{count} selected  ·  end excluded  ·  {PPQ} ticks per beat  ·  playhead {}",s.position.max(0)),14.,550.,p.dim).absolute(24.*u,56.*u));
        if let Ok(bounds) = self.bounds() {
            let label = format!(
                "Bar.beat   {} → {}   ·   {} ticks",
                super::grid::position(bounds.start),
                super::grid::position(bounds.end),
                bounds.end - bounds.start
            );
            panel = panel.child(
                p.label(label, 13., 600., p.ink)
                    .key("range-musical")
                    .absolute(24. * u, 80. * u),
            );
        }
        let units = match self.owner {
            Owner::Mix(c) => match c.lane {
                MixAutomationLane::Volume => "Offset · dB",
                MixAutomationLane::Pan => "Offset · −1 to +1",
                MixAutomationLane::Filter => "Value · Hz or kHz",
            },
            _ => match self.scale.map(|s| s.desc.unit) {
                Some("Hz") => "Value · % or Hz/kHz",
                Some("s") => "Value · % or ms/s",
                _ => "Value",
            },
        };
        for (i, label) in ["First tick", "End tick", "Destination tick", units]
            .into_iter()
            .enumerate()
        {
            let x = (24. + i as f32 * 185.) * u;
            panel = panel
                .child(p.label(label, 13., 600., p.dim).absolute(x, 106. * u))
                .child(
                    text_input(&self.fields[i], TextStyle::new(15. * u, 600.))
                        .key(format!("range-field-{i}"))
                        .label(label)
                        .single_line()
                        .size(172. * u, 32. * u)
                        .padding(5. * u)
                        .fill(p.panel)
                        .color(p.accent)
                        .border(1., p.dim)
                        .on_edit_opt(move |s: &mut Studio| {
                            s.automation.range.as_mut().map(|r| {
                                r.status.clear();
                                &mut r.fields[i]
                            })
                        })
                        .absolute(x, 130. * u),
                );
        }
        let mut can_copy_loop = false;
        let mut can_move_loop = false;
        let mut can_copy_to = false;
        if matches!(self.owner, Owner::Fx(_)) {
            let description = if !self.owner_current(s) {
                "Project changed · return to graph and select again".to_owned()
            } else {
                match self.segment_copy() {
                    Ok(plan) => {
                        can_copy_to = true;
                        format!(
                            "Copy {} points only · ticks {} → {} · {} → {} · Edge interpolation may differ",
                            plan.count,
                            plan.first,
                            plan.last,
                            super::grid::position(plan.first),
                            super::grid::position(plan.last),
                        )
                    }
                    Err(e) => e.to_string(),
                }
            };
            panel = panel.child(
                p.label(description, 13., 550., p.dim)
                    .key("range-copy-preview")
                    .absolute(24. * u, 315. * u),
            );
        }
        if let Owner::Mix(control) = self.owner {
            let current = control.matches_lane(s)
                && s.automation.drag.is_none()
                && Arc::ptr_eq(&self.snapshot, s.song.doc());
            let description = if !current {
                "Project changed · return to graph and select again".to_owned()
            } else {
                match self.loop_copy() {
                    Ok(plan) => {
                        can_copy_loop = true;
                        format!(
                            "Loop at {} · {} points · first tick {} · last tick {}",
                            plan.start, plan.count, plan.first, plan.last
                        )
                    }
                    Err(e) => e.to_string(),
                }
            };
            panel = panel.child(
                p.label(description, 13., 550., p.dim)
                    .key("range-loop-preview")
                    .absolute(24. * u, 315. * u),
            );
            if current {
                let detail = match self.loop_move() {
                    Ok(_) if self.rate != s.song.ctl.render_rate() => {
                        "Sample rate changed · select again".into()
                    }
                    Ok(plan) => {
                        can_move_loop = true;
                        format!(
                            "Move {:+} ticks · {} → {} · {} boundary points added",
                            plan.shift,
                            plan.points.first,
                            plan.points.last,
                            plan.guards.iter().flatten().count()
                        )
                    }
                    Err(error) if can_copy_loop || self.loop_target().is_ok() => error.to_string(),
                    Err(_) => String::new(),
                };
                panel = panel.child(
                    p.label(detail, 13., 550., p.dim)
                        .key("range-move-preview")
                        .absolute(24. * u, 337. * u),
                );
            }
        }
        for (i, (key, label, action)) in [
            ("range-copy", "Copy", Action::Copy),
            ("range-duplicate", "Duplicate after", Action::Duplicate),
            ("range-paste", "Paste at tick", Action::Paste),
            ("range-move", "Move to tick", Action::Move),
            ("range-value", "Set value", Action::Value),
            ("range-step", "Step", Action::Curve(Shape::Step)),
            ("range-linear", "Linear", Action::Curve(Shape::Linear)),
            ("range-curve", "Curved", Action::Curve(Shape::Curved)),
            ("range-delete", "Delete points", Action::Delete),
            ("range-copy-to", "Copy points only", Action::CopyTo),
            ("range-to-loop", "Copy to loop", Action::ToLoop),
            ("range-move-loop", "Move to loop", Action::MoveToLoop),
        ]
        .into_iter()
        .filter(|(_, _, action)| match action {
            Action::Curve(_) => !matches!(self.owner, Owner::Mix(_)),
            Action::CopyTo => matches!(self.owner, Owner::Fx(_)),
            Action::ToLoop | Action::MoveToLoop => matches!(self.owner, Owner::Mix(_)),
            _ => true,
        })
        .enumerate()
        {
            panel = panel.child(
                p.control(key, label, 136., false, move |s| {
                    let Some(mut editor) = s.automation.range.take() else {
                        return;
                    };
                    match editor.apply(s, action) {
                        Err(e) => editor.status = e.to_string(),
                        Ok(()) if !matches!(action, Action::Copy) => return,
                        Ok(()) => {}
                    }
                    s.automation.range = Some(editor);
                })
                .disabled(
                    s.lost
                        || (matches!(action, Action::CopyTo) && !can_copy_to)
                        || (matches!(action, Action::Paste) && s.automation_copy.is_none())
                        || (matches!(action, Action::ToLoop) && !can_copy_loop)
                        || (matches!(action, Action::MoveToLoop) && !can_move_loop),
                )
                .absolute(
                    (24. + (i % 5) as f32 * 148.) * u,
                    (190. + (i / 5) as f32 * 42.) * u,
                ),
            );
        }
        if let Some(scale) = self.scale {
            panel = panel.child(
                p.label(scale.label(), 13., 520., p.dim)
                    .key("range-mapped-units")
                    .absolute(24. * u, 315. * u),
            );
        }
        panel.child(
            p.label(&self.status, 14., 600., p.accent)
                .key("range-status")
                .absolute(24. * u, 285. * u),
        )
    }
}

pub(crate) fn button(
    s: &Studio,
    p: &Palette,
    owner: Owner,
    selected: Option<Point>,
    start: i64,
    span: i64,
    w: f32,
) -> El {
    let u = p.scale;
    let snapshot = s.song.doc().clone();
    let revision = s.song.ctl.document_revision();
    let (x, y) = if !matches!(owner, Owner::Macro(..)) {
        (w / u - 120., 8.)
    } else if w / u >= 1100. {
        (692., 62.)
    } else {
        (w / u - 134., 20.)
    };
    let open_editor = move |s: &mut Studio, snapshot: &Arc<Document>| {
        if !Arc::ptr_eq(snapshot, s.song.doc())
            || revision != s.song.ctl.document_revision()
            || s.automation.active()
            || s.lost
            || s.automation.drag.is_some()
        {
            return;
        }
        let source = match owner.points(s) {
            Ok(v) => v,
            Err(e) => {
                s.notice = e.to_string();
                return;
            }
        };
        let (first, end) = selected.map_or((start, start.saturating_add(span)), |pt| {
            (pt.tick, pt.tick.saturating_add(1))
        });
        let value = selected.map_or_else(String::new, |pt| match owner {
            Owner::Fx(_) => pt.value.to_string(),
            Owner::Mix(_) => (pt.value as f32).to_string(),
            Owner::Macro(..) => (pt.value * 100.).to_string(),
        });
        let fields = [
            first.to_string(),
            end.to_string(),
            s.position.max(0).to_string(),
            value,
        ]
        .map(|v| TextEdit::new(&v));
        s.automation.range = Some(Editor {
            owner,
            rate: s.song.ctl.render_rate(),
            scale: Scale::for_owner(owner, snapshot),
            snapshot: snapshot.clone(),
            revision,
            source,
            fields,
            status: "Select a time range, or edit a single point by entering its exact value."
                .into(),
        });
    };
    let snap_click = snapshot.clone();
    let snap_key = snapshot;
    p.control("auto-range", "Edit range", 104., false, move |s| {
        open_editor(s, &snap_click);
    })
    .on_key(move |s: &mut Studio, event, tx| {
        if matches!(event.key, rune::Key::Enter)
            && !event.mods.ctrl
            && !event.mods.alt
            && !event.mods.cmd
            && !event.mods.logo
            && !event.mods.shift
        {
            open_editor(s, &snap_key);
            tx.instant();
            return true;
        }
        false
    })
    .disabled(s.automation.active() || s.lost || s.automation.drag.is_some())
    .absolute(x * u, y * u)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Controller, Score};

    #[test]
    fn mixer_range_guards_use_rounded_sample_times() -> Result<()> {
        let map = ConstantTempoMap::new(rizz_core::TempoBpm::new(120.)?, 44_100)?;
        // Independent sample positions: 345, 368, 390. The middle tick is
        // 23/45 of the way through the ramp, not 1/2.
        let value = |lane, lo, hi| {
            guard_value(
                &map,
                lane,
                &[
                    Point {
                        tick: 15,
                        value: lo,
                        shape: Shape::Linear,
                    },
                    Point {
                        tick: 17,
                        value: hi,
                        shape: Shape::Linear,
                    },
                ],
                16,
            )
        };
        assert!((value(MixAutomationLane::Volume, -45., 0.)? + 22.).abs() < 1e-10);
        assert!((value(MixAutomationLane::Pan, -1., 1.)? - 1. / 45.).abs() < 1e-10);
        assert!(
            (value(MixAutomationLane::Filter, 400., 1600.)? - 400. * 2_f64.powf(46. / 45.)).abs()
                < 1e-9
        );
        Ok(())
    }

    #[test]
    fn mixer_range_uses_physical_units_and_rejects_cross_lane_pastes() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("mix-range-{}", TrackId::new()));
        std::fs::create_dir(&dir)?;
        let file = Controller::create(&dir.join("score.rizz"))?;
        let mut ctl = Controller::open(file, true)?;
        let control = mix::Control {
            track: ctl.project().tracks()[0].id(),
            revision: ctl.document_revision(),
            lane: MixAutomationLane::Volume,
        };
        let mut editor = Editor {
            owner: Owner::Mix(control),
            rate: ctl.render_rate(),
            scale: None,
            snapshot: ctl.project().clone(),
            revision: ctl.document_revision(),
            source: vec![Point {
                tick: 125,
                value: -6.,
                shape: Shape::Linear,
            }],
            fields: ["100", "200", "400", "-2.75 dB"].map(TextEdit::new),
            status: String::new(),
        };
        let phrase = editor.selection()?;
        assert_eq!(editor.changed(Action::Value, None)?[0].value, -2.75);
        assert_eq!(editor.changed(Action::Move, None)?[0].tick, 425);
        assert!(editor.changed(Action::Delete, None)?.is_empty());
        assert!(editor.changed(Action::Curve(Shape::Step), None).is_err());
        for (range, valid) in [
            ((150, 250), false),
            ((200, 299), false),
            ((0, 100), true),
            ((200, 300), true),
        ] {
            ctl.set_loop(Some(range), false)?;
            editor.snapshot = ctl.project().clone();
            assert_eq!(editor.changed(Action::ToLoop, None).is_ok(), valid);
            assert_eq!(editor.changed(Action::MoveToLoop, None).is_ok(), valid);
            if range == (0, 100) {
                let plan = editor.loop_move()?;
                assert_eq!((plan.shift, plan.points.first), (-100, 25));
                assert_eq!(
                    editor
                        .changed(Action::MoveToLoop, None)?
                        .iter()
                        .map(|p| p.tick)
                        .collect::<Vec<_>>(),
                    [0, 25, 100, 200]
                );
            }
        }
        // A stationary point between the two boundaries blocks the copy
        // even when it does not coincide with the incoming point at 225.
        editor.source.push(Point {
            tick: 299,
            ..editor.source[0]
        });
        assert!(editor.loop_copy().is_err());
        assert!(editor.loop_move().is_err());
        editor.source[1].tick = 300;
        let moved = editor.changed(Action::MoveToLoop, None)?;
        assert_eq!(
            moved.iter().map(|p| p.tick).collect::<Vec<_>>(),
            [100, 200, 225, 300]
        );
        editor.source[0].tick = 100;
        assert!(editor.loop_move().is_err());
        assert!(editor.loop_copy().is_ok());
        editor.source[0].tick = 125;
        // The move reserves two missing guards. It is independent of the
        // copy's single incoming point and must fail before publication.
        let saved = editor.source.clone();
        let base = editor.source[1];
        editor
            .source
            .extend((301..1322).map(|tick| Point { tick, ..base }));
        assert!(editor.loop_move().is_err());
        assert!(editor.loop_copy().is_ok());
        editor.source.pop();
        assert_eq!(editor.changed(Action::MoveToLoop, None)?.len(), 1024);
        editor.source = saved;
        let mapped = editor.changed(Action::ToLoop, None)?;
        assert_eq!(
            mapped.iter().map(|p| p.tick).collect::<Vec<_>>(),
            [125, 225, 300]
        );
        editor.source.pop();
        editor.fields[2] = TextEdit::new("9223372036854775807");
        assert!(editor.changed(Action::Paste, Some(&phrase)).is_err());
        editor.fields[2] = TextEdit::new("400");
        for (lane, good, expected, bad) in [
            (
                MixAutomationLane::Pan,
                "-0.125",
                -0.125,
                ["1.01", "1 dB", "NaN"],
            ),
            (
                MixAutomationLane::Filter,
                "1.25 kHz",
                1250.,
                ["19 Hz", "20.1 kHz", "inf"],
            ),
        ] {
            editor.owner = Owner::Mix(mix::Control { lane, ..control });
            assert!(editor.changed(Action::Paste, Some(&phrase)).is_err());
            editor.fields[3] = TextEdit::new(good);
            assert_eq!(editor.changed(Action::Value, None)?[0].value, expected);
            for text in bad {
                editor.fields[3] = TextEdit::new(text);
                assert!(editor.changed(Action::Value, None).is_err(), "{text}");
            }
        }
        drop(ctl);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn grouped_points_keep_pickup_and_end_guard_and_commit_once() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("phrase-{}", TrackId::new()));
        std::fs::create_dir(&dir)?;
        let file = Controller::create(&dir.join("score.rizz"))?;
        let mut s = Studio::new(Score::load(&file, true)?);
        let id = s.song.ctl.add_forge_track("Ballast")?;
        s.song.reindex();
        s.select_track(
            s.song
                .doc()
                .tracks()
                .iter()
                .position(|t| t.id() == id)
                .unwrap(),
        );
        let owner = Owner::Macro(id, 1);
        let source = vec![
            Point {
                tick: 120,
                value: 0.2,
                shape: Shape::Step,
            },
            Point {
                tick: 480,
                value: 0.7,
                shape: Shape::Curved,
            },
            Point {
                tick: 960,
                value: 0.3,
                shape: Shape::Linear,
            },
        ];
        let before = s.song.doc().clone();
        s.song
            .ctl
            .replace_macro_points(&before, id, 1, source.clone())?;
        let snapshot = s.song.doc().clone();
        let mut editor = Editor {
            owner,
            rate: s.song.ctl.render_rate(),
            scale: Scale::for_owner(owner, &snapshot),
            snapshot: snapshot.clone(),
            revision: s.song.ctl.document_revision(),
            source: source.clone(),
            fields: ["0", "960", "840", "125"].map(TextEdit::new),
            status: String::new(),
        };
        editor.apply(&mut s, Action::Copy)?;
        assert!(
            editor.apply(&mut s, Action::Paste).is_err(),
            "collision at end guard"
        );
        assert!(
            editor.apply(&mut s, Action::Value).is_err(),
            "invalid macro percentage"
        );
        assert!(Arc::ptr_eq(&snapshot, s.song.doc()));
        // Stock M1 sweeps 80 to 8000 Hz logarithmically. Its midpoint is
        // 800 Hz. Both the ordinary and unit-suffixed entries remain valid.
        for text in ["50", "50%", "800 Hz", "0.8 kHz"] {
            editor.fields[3] = TextEdit::new(text);
            let edited = editor.changed(Action::Value, None)?;
            assert!((edited[0].value - 0.5).abs() < 1e-12);
            assert_eq!(edited[1].value, edited[0].value);
            assert_eq!(edited[2].value, 0.3);
        }
        for text in ["800", "79 Hz", "9 kHz", "125 ms", "NaN"] {
            editor.fields[3] = TextEdit::new(text);
            assert!(editor.apply(&mut s, Action::Value).is_err(), "{text}");
            assert!(Arc::ptr_eq(&snapshot, s.song.doc()));
        }
        let glide = Scale::for_owner(Owner::Macro(id, 7), &snapshot).context("missing M7")?;
        assert!((glide.macro_value("125 ms")? - 0.5).abs() < 1e-12);
        let reversed = Scale {
            start: glide.end,
            end: glide.start,
            ..glide
        };
        assert!((reversed.macro_value("0.05 s")? - 0.8).abs() < 1e-12);
        editor.apply(&mut s, Action::Duplicate)?;
        let result = owner.points(&s)?;
        assert_eq!(
            result.iter().map(|p| p.tick).collect::<Vec<_>>(),
            [120, 480, 960, 1080, 1440]
        );
        assert_eq!(result[4].shape, Shape::Curved);
        assert!(editor.apply(&mut s, Action::Delete).is_err(), "stale range");
        assert!(s.song.ctl.undo()?);
        assert_eq!(owner.points(&s)?, source);
        assert!(s.song.ctl.redo()?);
        assert_eq!(owner.points(&s)?, result);
        editor.snapshot = s.song.doc().clone();
        editor.revision = s.song.ctl.document_revision();
        editor.source = result.clone();
        editor.fields[3] = TextEdit::new("800 Hz");
        editor.apply(&mut s, Action::Value)?;
        let mapped = owner.points(&s)?;
        assert!((mapped[0].value - 0.5).abs() < 1e-12);
        assert_eq!(mapped[1].value, mapped[0].value);
        assert_eq!(mapped[2..], result[2..]);
        assert!(s.song.ctl.undo()?);
        assert_eq!(owner.points(&s)?, result);
        assert!(s.song.ctl.redo()?);
        let copy = dir.join("mapped.rizz");
        s.song.ctl.save_as(&copy)?;
        drop(s);
        let reopened = Score::load(&copy, true)?;
        assert_eq!(reopened.ctl.rack_macro_lane(id, 1)?.points, mapped);
        drop(reopened);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn studio_input_range_delete_escape_and_reopen_preserve_history() -> Result<()> {
        use crate::Page;
        use rizz_core::{BuiltinKind, ProjectId, edit::DeviceTarget};
        use rune::{Env, Key, KeyEvent, Runtime};

        let dir = std::env::temp_dir().join(format!("fx-range-input-{}", ProjectId::new()));
        std::fs::create_dir(&dir)?;
        let file = Controller::create(&dir.join("song.rizz"))?;
        let mut studio = Studio::new(Score::load(&file, true)?);
        studio.switch(Page::Automation);
        let size = (1280., 720.);
        let mut rt = crate::studio_input(
            rune::AppSpec::without_init("Studio", size, crate::view),
            studio,
        )
        .headless_runtime(size, Env::new(true, 1.));
        rt.window_focus(true);
        rt.frame(0.);
        let track = rt.state.song.doc().tracks()[0].id();
        let target = DeviceTarget::Track(track);
        let filter = rt
            .state
            .song
            .ctl
            .insert_builtin(target, 0, BuiltinKind::Filter)?;
        rt.state.song.ctl.edit_automation(
            target,
            filter,
            "freq_hz",
            None,
            Some(Point {
                tick: 120,
                value: 400.0,
                shape: Shape::Linear,
            }),
        )?;
        rt.settle_all();
        rt.frame(0.016);
        rt.click("auto-cutoff");
        rt.settle_all();
        rt.frame(0.016);
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();

        let press = |rt: &mut Runtime<Studio>, key: Key| {
            let event = KeyEvent::from(key);
            rt.key(event.clone());
            rt.key_up(event);
            rt.settle_all();
            rt.frame(0.016);
        };
        let destination = |rt: &Runtime<Studio>| {
            rt.state.automation.range.as_ref().unwrap().fields[2]
                .text
                .clone()
        };
        rt.click("auto-range");
        rt.settle_all();
        rt.frame(0.016);
        let original = destination(&rt);
        assert!(!original.is_empty());
        rt.click("range-field-2");
        rt.settle_all();
        rt.frame(0.016);
        assert_eq!(rt.presented_focus_key(), Some("range-field-2"));
        // A single Delete must consume the whole selection, not a digit or a lane point.
        press(&mut rt, Key::Command('a'));
        rt.paste("1920");
        rt.settle_all();
        rt.frame(0.016);
        assert_eq!(destination(&rt), "1920");
        press(&mut rt, Key::Command('a'));
        press(&mut rt, Key::Delete);
        assert!(destination(&rt).is_empty());
        assert_eq!(rt.presented_focus_key(), Some("range-field-2"));
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);

        press(&mut rt, Key::Escape);
        assert!(rt.state.automation.range.is_none());
        assert!(rt.state.page == Page::Automation);
        assert_eq!(rt.presented_focus_key(), Some("auto-range"));
        press(&mut rt, Key::Enter);
        assert_eq!(destination(&rt), original);
        assert!(
            rt.elements()
                .iter()
                .any(|e| !e.exiting && e.key.as_deref() == Some("range-editor"))
        );
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        drop(rt);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn root_escape_closes_range_without_page_or_history_change() -> Result<()> {
        use crate::Page;
        use rizz_core::{BuiltinKind, ProjectId, edit::DeviceTarget};
        use rune::{Env, Key, KeyEvent, Runtime};

        let dir = std::env::temp_dir().join(format!("fx-range-escape-{}", ProjectId::new()));
        std::fs::create_dir(&dir)?;
        let file = Controller::create(&dir.join("song.rizz"))?;
        let mut studio = Studio::new(Score::load(&file, true)?);
        studio.switch(Page::Automation);
        let mut rt = Runtime::new(studio, crate::view, (1280., 720.), Env::new(true, 1.));
        rt.frame(0.);
        let track = rt.state.song.doc().tracks()[0].id();
        let target = DeviceTarget::Track(track);
        let filter = rt
            .state
            .song
            .ctl
            .insert_builtin(target, 0, BuiltinKind::Filter)?;
        rt.state.song.ctl.edit_automation(
            target,
            filter,
            "freq_hz",
            None,
            Some(Point {
                tick: 120,
                value: 400.0,
                shape: Shape::Linear,
            }),
        )?;
        rt.settle_all();
        rt.frame(0.016);
        rt.click("auto-cutoff");
        rt.settle_all();
        rt.frame(0.016);
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();

        rt.click("auto-range");
        rt.settle_all();
        rt.frame(0.016);
        assert!(
            rt.elements()
                .iter()
                .any(|e| !e.exiting && e.key.as_deref() == Some("range-editor"))
        );
        let esc = KeyEvent::from(Key::Escape);
        rt.key(esc.clone());
        rt.key_up(esc);
        rt.settle_all();
        rt.frame(0.016);

        assert!(
            !rt.elements()
                .iter()
                .any(|e| !e.exiting && e.key.as_deref() == Some("range-editor"))
        );
        assert!(rt.state.page == Page::Automation);
        assert_eq!(rt.presented_focus_key(), Some("auto-range"));
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);

        drop(rt);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn mounted_fx_range_copy_to_disjoint_interval_preview_escape_typing_undo_and_reopen()
    -> Result<()> {
        use crate::Page;
        use rizz_core::{BuiltinKind, ProjectId, edit::DeviceTarget};
        use rune::{Env, Key, KeyEvent, Runtime};

        let dir = std::env::temp_dir().join(format!("fx-range-copy-{}", ProjectId::new()));
        std::fs::create_dir(&dir)?;
        let file = Controller::create(&dir.join("song.rizz"))?;
        let mut studio = Studio::new(Score::load(&file, true)?);
        studio.switch(Page::Automation);
        let mut rt = Runtime::new(studio, crate::view, (1280., 720.), Env::new(true, 1.));
        rt.frame(0.);
        rt.state.notice.clear();

        // Insert GainPan (unrelated lane + manual base) and Filter (target lane + manual base).
        let t0_id = rt.state.song.doc().tracks()[0].id();
        let t0 = DeviceTarget::Track(t0_id);
        let (gain, filter) = {
            let ctl = &mut rt.state.song.ctl;
            let gain = ctl.insert_builtin(t0, 0, BuiltinKind::GainPan)?;
            let filter = ctl.insert_builtin(t0, 1, BuiltinKind::Filter)?;
            ctl.set_builtin_param(t0, gain, "gain_db", -7.5)?;
            ctl.set_builtin_param(t0, filter, "freq_hz", 1200.0)?;
            ctl.edit_automation(
                t0,
                gain,
                "pan",
                None,
                Some(Point {
                    tick: 0,
                    value: -0.4,
                    shape: Shape::Linear,
                }),
            )?;
            for pt in [
                Point {
                    tick: 120,
                    value: 400.0,
                    shape: Shape::Curved,
                },
                Point {
                    tick: 480,
                    value: 1600.0,
                    shape: Shape::Linear,
                },
                Point {
                    tick: 960,
                    value: 800.0,
                    shape: Shape::Step,
                },
            ] {
                ctl.edit_automation(t0, filter, "freq_hz", None, Some(pt))?;
            }
            (gain, filter)
        };
        rt.settle_all();
        rt.frame(0.016);
        rt.click("auto-cutoff");
        rt.settle_all();
        rt.frame(0.016);

        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();

        let set_field = |rt: &mut Runtime<Studio>, key: &str, text: &str| {
            rt.click(key);
            rt.settle_all();
            rt.frame(0.016);
            let select_all = KeyEvent::from(Key::Command('a'));
            rt.key(select_all.clone());
            rt.key_up(select_all);
            rt.paste(text);
            rt.settle_all();
            rt.frame(0.016);
        };
        let find_el = |rt: &Runtime<Studio>, key: &str| {
            rt.elements()
                .into_iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        };

        rt.click("auto-range");
        rt.settle_all();
        rt.frame(0.016);

        // Accessible group and initial overlap refusal at destination 0.
        let root = find_el(&rt, "range-editor").context("missing range-editor")?;
        assert_eq!(root.role, "group");
        assert_eq!(root.label.as_deref(), Some("Edit automation range"));
        assert!(find_el(&rt, "range-copy-to").unwrap().disabled);
        assert!(
            find_el(&rt, "range-copy-preview")
                .unwrap()
                .text
                .as_deref()
                .is_some_and(|t| t.contains("overlaps"))
        );

        // Typing into End tick takes input precedence over Studio shortcuts.
        set_field(&mut rt, "range-field-1", "960");
        rt.update(|s, tx| {
            assert!(tx.text_focused());
            assert!(!crate::studio_key(
                s,
                &KeyEvent::from(Key::Text("s".into())),
                tx
            ));
            assert!(!crate::studio_key(s, &KeyEvent::from(Key::Delete), tx));
        });

        // Overlapping destination 480 stays refused; correcting to disjoint 1920
        // clears any prior refusal status and enables the live preview.
        set_field(&mut rt, "range-field-2", "480");
        assert!(find_el(&rt, "range-copy-to").unwrap().disabled);
        rt.click("range-copy-to");
        rt.settle_all();
        rt.frame(0.016);
        assert!(
            find_el(&rt, "range-copy-preview")
                .unwrap()
                .text
                .as_deref()
                .is_some_and(|t| t.contains("overlaps"))
        );

        set_field(&mut rt, "range-field-2", "1920");
        assert!(!find_el(&rt, "range-copy-to").unwrap().disabled);
        assert_eq!(
            find_el(&rt, "range-status").unwrap().text.as_deref(),
            Some("")
        );
        assert_eq!(
            find_el(&rt, "range-copy-preview").unwrap().text.as_deref(),
            Some(
                "Copy 2 points only · ticks 2040 → 2400 · 1.3+120 → 1.3+480 · Edge interpolation may differ"
            )
        );

        // Escape cancels range editor cleanly without mutating the project or leaving Automation.
        let esc = KeyEvent::from(Key::Escape);
        rt.key(esc.clone());
        rt.key_up(esc);
        rt.settle_all();
        rt.frame(0.016);
        assert!(find_el(&rt, "range-editor").is_none());
        assert!(rt.state.page == Page::Automation);
        assert_eq!(rt.presented_focus_key(), Some("auto-range"));
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);

        // Reopen via Enter on the focused Edit range button, enter disjoint interval, and commit Copy to tick.
        let enter = KeyEvent::from(Key::Enter);
        rt.key(enter.clone());
        rt.key_up(enter);
        rt.settle_all();
        rt.frame(0.016);
        assert!(find_el(&rt, "range-editor").is_some());
        set_field(&mut rt, "range-field-1", "960");
        set_field(&mut rt, "range-field-2", "1920");
        rt.click("range-copy-to");
        rt.settle_all();
        rt.frame(0.016);

        assert!(find_el(&rt, "range-editor").is_none());
        assert_eq!(rt.state.automation.tick, Some(2040));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        let expected = vec![
            Point {
                tick: 120,
                value: 400.0,
                shape: Shape::Curved,
            },
            Point {
                tick: 480,
                value: 1600.0,
                shape: Shape::Linear,
            },
            Point {
                tick: 960,
                value: 800.0,
                shape: Shape::Step,
            },
            Point {
                tick: 2040,
                value: 400.0,
                shape: Shape::Curved,
            },
            Point {
                tick: 2400,
                value: 1600.0,
                shape: Shape::Linear,
            },
        ];
        assert_eq!(
            rt.state
                .song
                .ctl
                .automation_lane(t0, filter, "freq_hz")?
                .points,
            expected
        );
        // Manual base and unrelated lane preserved.
        let t0_doc = rt.state.song.doc().track(t0_id).unwrap();
        assert_eq!(
            t0_doc
                .devices()
                .iter()
                .find(|d| d.id() == filter)
                .unwrap()
                .params()
                .get("freq_hz"),
            Some(1200.0)
        );
        assert_eq!(
            t0_doc
                .devices()
                .iter()
                .find(|d| d.id() == gain)
                .unwrap()
                .params()
                .get("gain_db"),
            Some(-7.5)
        );
        assert_eq!(
            rt.state.song.ctl.automation_lane(t0, gain, "pan")?.points,
            [Point {
                tick: 0,
                value: -0.4,
                shape: Shape::Linear,
            }]
        );

        // Undo / Redo via production controls and cold reopen via save_copy.
        rt.click("Undo");
        rt.settle_all();
        rt.frame(0.016);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.click("Redo");
        rt.settle_all();
        rt.frame(0.016);
        assert_eq!(
            rt.state
                .song
                .ctl
                .automation_lane(t0, filter, "freq_hz")?
                .points,
            expected
        );
        let saved = rt.state.song.ctl.save_copy()?;
        drop(rt);
        let reopened = Score::load(&saved, true)?;
        assert_eq!(
            reopened.ctl.automation_lane(t0, filter, "freq_hz")?.points,
            expected
        );
        drop(reopened);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn mounted_fx_range_compact_layout_stale_revision_and_duplicate_tick_refusal() -> Result<()> {
        use crate::Page;
        use rizz_core::{BuiltinKind, ProjectId, edit::DeviceTarget};
        use rune::{Env, Key, KeyEvent, Runtime};

        let dir = std::env::temp_dir().join(format!("fx-range-compact-{}", ProjectId::new()));
        std::fs::create_dir(&dir)?;
        let file = Controller::create(&dir.join("song.rizz"))?;
        let mut studio = Studio::new(Score::load(&file, true)?);
        studio.switch(Page::Automation);
        let mut rt = Runtime::new(
            studio,
            |s: &Studio, _: &mut rune::Cx<Studio>| {
                crate::automation::view(s, &Palette::new(s.style, 760., 360., 1.), 760., 360.)
            },
            (760., 360.),
            Env::new(true, 1.),
        );
        rt.frame(0.);

        let t0_id = rt.state.song.doc().tracks()[0].id();
        let t0 = DeviceTarget::Track(t0_id);
        let filter = {
            let ctl = &mut rt.state.song.ctl;
            let filter = ctl.insert_builtin(t0, 0, BuiltinKind::Filter)?;
            for pt in [
                Point {
                    tick: 120,
                    value: 400.0,
                    shape: Shape::Curved,
                },
                Point {
                    tick: 480,
                    value: 1600.0,
                    shape: Shape::Linear,
                },
                Point {
                    tick: 960,
                    value: 800.0,
                    shape: Shape::Step,
                },
                Point {
                    tick: 2040,
                    value: 1000.0,
                    shape: Shape::Linear,
                },
            ] {
                ctl.edit_automation(t0, filter, "freq_hz", None, Some(pt))?;
            }
            filter
        };
        rt.settle_all();
        rt.frame(0.016);
        rt.click("auto-cutoff");
        rt.settle_all();
        rt.frame(0.016);
        rt.click("auto-range");
        rt.settle_all();
        rt.frame(0.016);

        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();

        let set_field = |rt: &mut Runtime<Studio>, key: &str, text: &str| {
            rt.click(key);
            rt.settle_all();
            rt.frame(0.016);
            let select_all = KeyEvent::from(Key::Command('a'));
            rt.key(select_all.clone());
            rt.key_up(select_all);
            rt.paste(text);
            rt.settle_all();
            rt.frame(0.016);
        };
        let find_el = |rt: &Runtime<Studio>, key: &str| {
            rt.elements()
                .into_iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        };

        // Compact 760x360 layout: every range control fits inside bounds without overlap.
        let elements = rt.elements();
        let mut rects: Vec<[f32; 4]> = Vec::new();
        for key in [
            "range-back",
            "range-field-0",
            "range-field-1",
            "range-field-2",
            "range-field-3",
            "range-copy",
            "range-duplicate",
            "range-paste",
            "range-move",
            "range-value",
            "range-step",
            "range-linear",
            "range-curve",
            "range-delete",
            "range-copy-to",
        ] {
            let [x, y, w, h] = elements
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                .with_context(|| format!("missing {key}"))?
                .rect;
            assert!(
                x >= 0. && y >= 0. && x + w <= 760. && y + h <= 360.,
                "{key} out of compact bounds: [{x}, {y}, {w}, {h}]"
            );
            for &[a, b, c, d] in &rects {
                assert!(
                    x + w <= a || y + h <= b || a + c <= x || b + d <= y,
                    "{key} overlaps another control"
                );
            }
            rects.push([x, y, w, h]);
        }

        set_field(&mut rt, "range-field-1", "960");
        // Tick 2040 is allowed exactly at the end, but not inside either gap.
        set_field(&mut rt, "range-field-2", "1080");
        assert!(!find_el(&rt, "range-copy-to").unwrap().disabled);
        for dest in ["1081", "1800", "2000", "2040"] {
            set_field(&mut rt, "range-field-2", dest);
            assert!(find_el(&rt, "range-copy-to").unwrap().disabled);
            assert!(
                find_el(&rt, "range-copy-preview")
                    .unwrap()
                    .text
                    .as_deref()
                    .is_some_and(|t| t.contains("occupied"))
            );
        }
        // Duplicate destination tick (120 + 1920 == 2040) refuses cleanly in preview AND Paste.
        set_field(&mut rt, "range-field-2", "1920");
        assert!(find_el(&rt, "range-copy-to").unwrap().disabled);
        assert!(
            find_el(&rt, "range-copy-preview")
                .unwrap()
                .text
                .as_deref()
                .is_some_and(|t| t.contains("occupied"))
        );
        rt.click("range-copy");
        rt.settle_all();
        rt.frame(0.016);
        rt.click("range-paste");
        rt.settle_all();
        rt.frame(0.016);
        assert!(find_el(&rt, "range-editor").is_some());
        assert!(
            find_el(&rt, "range-status")
                .unwrap()
                .text
                .as_deref()
                .is_some_and(|t| t.contains("occupied"))
        );
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);

        // Clear destination 3000 enables Copy to tick, until a stale revision occurs.
        set_field(&mut rt, "range-field-2", "3000");
        assert!(!find_el(&rt, "range-copy-to").unwrap().disabled);
        rt.update(|s, _| {
            s.song.ctl.set_pan(t0_id, 0.2).unwrap();
            assert!(s.song.ctl.undo().unwrap());
        });
        rt.settle_all();
        rt.frame(0.016);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert!(find_el(&rt, "range-copy-to").unwrap().disabled);
        assert_eq!(
            find_el(&rt, "range-copy-preview").unwrap().text.as_deref(),
            Some("Project changed · return to graph and select again")
        );
        assert_eq!(
            rt.state
                .song
                .ctl
                .automation_lane(t0, filter, "freq_hz")?
                .points
                .len(),
            4
        );
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);

        drop(rt);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }
}
