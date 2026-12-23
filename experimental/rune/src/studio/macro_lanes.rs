//! Rack macro lane editor. Offline graph edits and live write passes stay
//! local until the controller can commit them as one undoable document edit.
use super::{Palette, Studio, automation};
use rizz_core::{Document, PPQ, TrackId};
use rizz_engine::{
    automation::{Point, Shape},
    rack::macro_lanes::{
        Lane,
        capture::{self, Outcome},
    },
};
use rune::{El, Phase, Tx, canvas, el};
use std::sync::Arc;

#[derive(Default)]
pub struct State {
    pub(super) index: usize,
    tick: Option<i64>,
    start: i64,
    zoom: u32,
    drag: Option<Drag>,
    pass: Option<Pass>,
}

impl State {
    pub fn active(&self) -> bool {
        self.pass.is_some()
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Touch,
    Latch,
    Write,
}

struct Pass {
    doc: Arc<Document>,
    track: TrackId,
    index: usize,
    mode: Mode,
    // The shared capture state machine. Sample validity, flat-hold collapse,
    // rewind, guard ticks and curved-segment refusal all live in
    // `rizz_engine::rack::macro_lanes::capture`; this shell owns only the
    // control value, touch state and failure presentation.
    slot: Option<capture::Pass>,
    // The merged lane at the first Commit outcome, retained so a controller
    // refusal can be retried without recapturing.
    merged: Option<Lane>,
    value: f64,
    touching: bool,
    played: bool,
    failure: Option<String>,
}

impl Pass {
    fn capture_mode(mode: Mode) -> capture::Mode {
        match mode {
            Mode::Touch => capture::Mode::Touch,
            Mode::Latch => capture::Mode::Latch,
            Mode::Write => capture::Mode::Write,
        }
    }

    // Drive the shared capture with one transport frame. True at a commit
    // outcome: the pass is complete and `merged` carries the lane to publish.
    // Never write the rewound stop position or the first tick of the next
    // loop into this pass: the shared machine ends the pass before sampling
    // the terminating point.
    fn advance(
        &mut self,
        playing: bool,
        tick: i64,
        generation: u64,
        lane: &Lane,
    ) -> Result<bool, String> {
        if playing {
            self.played = true;
        }
        let outcome = capture::Pass::update(
            &mut self.slot,
            self.track,
            generation,
            lane,
            capture::Action::Frame {
                mode: Self::capture_mode(self.mode),
                point: Point {
                    tick,
                    value: self.value,
                    shape: Shape::Linear,
                },
                playing,
                touched: self.touching,
            },
        )?;
        match outcome {
            Outcome::Idle | Outcome::Preview(_) => Ok(false),
            Outcome::Commit(lane) => {
                self.merged = Some(lane);
                Ok(true)
            }
        }
    }
}

fn monitor(ctl: &rizzdaw_rune::controller::Controller, pass: &Pass, value: Option<f64>) {
    ctl.monitor_rack_macro(pass.track, &format!("rack.macro.{}", pass.index), value);
}

pub fn cancel(s: &mut Studio) {
    if let Some(pass) = s.automation.macro_lanes.pass.take() {
        monitor(&s.song.ctl, &pass, None);
    }
}

fn finish(s: &mut Studio) {
    // A refused merge (for example a punch splitting a curved segment) has no
    // lane to publish: the draft must survive until explicit Discard rather
    // than being taken and silently dropped here.
    if s.automation
        .macro_lanes
        .pass
        .as_ref()
        .is_some_and(|pass| pass.merged.is_none() && pass.failure.is_some())
    {
        return;
    }
    let Some(mut pass) = s.automation.macro_lanes.pass.take() else {
        return;
    };
    monitor(&s.song.ctl, &pass, None);
    if let Some(merged) = pass.merged.clone() {
        s.run(|ctl| ctl.commit_rack_macro_pass(&pass.doc, pass.track, &merged));
        if !s.notice.is_empty() {
            // The merge is valid; only the host commit failed. Keep the merged
            // lane so Retry can republish without recapturing.
            pass.failure = Some(s.notice.clone());
            pass.touching = false;
            s.automation.macro_lanes.pass = Some(pass);
        }
    }
}

pub fn poll(s: &mut Studio, tx: &mut Tx) -> bool {
    let visible = s.automation_visible();
    let Some(pass) = &mut s.automation.macro_lanes.pass else {
        return false;
    };
    // Only Retry may resubmit a failed draft. A still-running transport must
    // neither extend it nor renew its monitor lease.
    if pass.failure.is_some() {
        return false;
    }
    if !visible
        || !s.automation.rack
        || s.lost
        || !Arc::ptr_eq(&pass.doc, s.song.doc())
        || s.automation.macro_lanes.index + 1 != pass.index
        || s.song
            .doc()
            .tracks()
            .get(s.track)
            .is_none_or(|t| t.id() != pass.track)
    {
        cancel(s);
        if !s.lost {
            s.notice = "Macro automation pass cancelled · project or selection changed".into();
        }
        return true;
    }
    let generation = s.song.ctl.document_revision();
    let lane = s.song.ctl.rack_macro_lane(pass.track, pass.index).ok();
    let Some(lane) = lane else {
        cancel(s);
        return true;
    };
    let playing = s.playing;
    let tick = s.position.max(0);
    match pass.advance(playing, tick, generation, &lane) {
        Err(e) => {
            monitor(&s.song.ctl, pass, None);
            pass.touching = false;
            // An unmergeable pass stays available for discard; its captured
            // points are never published, and Retry cannot reshape the lane.
            pass.failure = Some(e);
        }
        Ok(true) => finish(s),
        Ok(false) => {
            if pass.slot.is_none() {
                return false;
            }
            let value = pass.value;
            monitor(&s.song.ctl, pass, Some(value));
            tx.instant();
        }
    }
    true
}

// Selection can change without a document edit, and undo can restore the same Arc.
#[derive(Clone, Copy, PartialEq)]
struct GraphSource {
    track: TrackId,
    index: usize,
    session: rizz_core::ProjectId,
    revision: u64,
}

impl GraphSource {
    fn current(self, s: &Studio) -> bool {
        self.session == s.session_id
            && self.revision == s.song.ctl.document_revision()
            && self.index == s.automation.macro_lanes.index.min(7) + 1
            && s.song
                .doc()
                .tracks()
                .get(s.track)
                .is_some_and(|t| t.id() == self.track)
    }
}

struct Drag {
    doc: Arc<Document>,
    source: GraphSource,
    old: Option<Point>,
    point: Point,
    origin: [f32; 2],
}

fn commit(s: &mut Studio, index: usize, old: Option<Point>, new: Option<Point>) {
    if s.automation.active() {
        return;
    }
    let Some(track) = s.song.doc().tracks().get(s.track).map(|t| t.id()) else {
        return;
    };
    s.run(|c| c.edit_rack_macro_lane(track, index, old, new));
    if s.notice.is_empty() {
        s.automation.macro_lanes.index = index - 1;
        s.automation.macro_lanes.tick = new.map(|p| p.tick);
    }
}

fn percent(value: f64) -> String {
    format!("{:.1}%", value * 100.)
}

pub fn view(s: &Studio, p: &Palette, w: f32, h: f32) -> El {
    let u = p.scale;
    let doc = s.song.doc();
    let state = &s.automation.macro_lanes;
    if let Some(pass) = &state.pass
        && let Some(error) = &pass.failure
    {
        return el()
            .key("macro-lanes-panel")
            .size(w, h)
            .fill(p.bg)
            .child(
                p.label(
                    match &pass.merged {
                        Some(lane) => {
                            format!("Macro pass stopped · {} points retained", lane.points.len())
                        }
                        None => "Macro pass stopped".to_owned(),
                    },
                    16.,
                    700.,
                    p.accent,
                )
                .absolute(24. * u, 24. * u),
            )
            .child(p.label(error, 14., 550., p.dim).absolute(24. * u, 60. * u))
            .child(
                p.control("macro-retry", "Retry", 100., false, finish)
                    // Retry only makes sense with a valid merged lane to
                    // republish; a refused merge (curved split) can reshape
                    // nothing, and clicking it must never drop the draft.
                    .disabled(s.lost || pass.merged.is_none())
                    .absolute(24. * u, 100. * u),
            )
            .child(
                p.control("macro-discard", "Discard pass", 120., false, cancel)
                    .absolute(136. * u, 100. * u),
            );
    }

    let track = doc.tracks().get(s.track);
    let mut panel = el().key("macro-lanes-panel").size(w, h).fill(p.bg).child(
        el().size(254. * u, h - 24. * u)
            .fill(p.panel)
            .radius(7. * u)
            .absolute(12. * u, 12. * u),
    );
    for button in automation::surface_buttons(s, p) {
        panel = panel.child(button);
    }
    let Some(track) = track else {
        return panel.child(
            p.label(
                "Add or select a track to edit rack macro lanes.",
                15.,
                600.,
                p.dim,
            )
            .absolute(288. * u, 42. * u),
        );
    };
    let id = track.id();
    panel = panel.child(
        p.label(
            track.name().chars().take(24).collect::<String>(),
            15.,
            700.,
            p.accent,
        )
        .absolute(24. * u, 65. * u),
    );
    for (key, title, x, i) in [
        ("macro-prev-track", "‹ Track", 24., s.track.checked_sub(1)),
        ("macro-next-track", "Track ›", 142., Some(s.track + 1)),
    ] {
        let dest = i.filter(|&i| i < doc.tracks().len());
        panel = panel.child(
            p.control(key, title, 112., false, move |s| {
                if let Some(i) = dest.filter(|&i| i < s.song.doc().tracks().len()) {
                    s.select_track(i);
                    s.automation.macro_lanes = State::default();
                }
            })
            .disabled(state.active() || dest.is_none())
            .absolute(x * u, h - 52. * u),
        );
    }

    let rack = match s.song.ctl.music_rack(id) {
        Ok(Some(rack)) => rack,
        Ok(None) => {
            return panel.child(
                p.label(
                    "This track has no Rizz Rack. Macro lanes appear after a rack is applied.",
                    15.,
                    600.,
                    p.dim,
                )
                .absolute(288. * u, 42. * u),
            );
        }
        Err(e) => {
            return panel.child(
                p.label(e.to_string(), 14., 600., p.dim)
                    .absolute(288. * u, 42. * u),
            );
        }
    };
    let lanes = match s.song.ctl.rack_macro_lanes(id) {
        Ok(lanes) => lanes,
        Err(e) => {
            return panel.child(
                p.label(e.to_string(), 14., 600., p.dim)
                    .absolute(288. * u, 42. * u),
            );
        }
    };
    let index = state.index.min(7);
    for i in 1..=8 {
        let target = format!("rack.macro.{i}");
        let points = lanes
            .lanes
            .iter()
            .find(|lane| lane.target == target)
            .map_or(0, |lane| lane.points.len());
        let label = rack.labels[i - 1].trim();
        let label = if label.is_empty() {
            format!("Macro {i}")
        } else {
            label.chars().take(17).collect::<String>()
        };
        let title = if points > 0 {
            format!("M{i}  • {label}  ·  {points} pts")
        } else {
            format!("M{i}  {label}  ·  {points} pts")
        };
        panel = panel.child(
            p.control(
                &format!("macro-lane-{i}"),
                &title,
                230.,
                index + 1 == i,
                move |s| {
                    s.automation.macro_lanes.index = i - 1;
                    s.automation.macro_lanes.tick = None;
                    s.automation.macro_lanes.drag = None;
                },
            )
            .disabled(state.active())
            .absolute(24. * u, (100. + (i - 1) as f32 * 34.) * u),
        );
    }

    let mut lane = match s.song.ctl.rack_macro_lane(id, index + 1) {
        Ok(lane) => lane,
        Err(e) => {
            return panel.child(
                p.label(e.to_string(), 14., 600., p.dim)
                    .absolute(288. * u, 75. * u),
            );
        }
    };
    let has_lane = !lane.points.is_empty();
    let span = (16 * PPQ) >> state.zoom;
    let start = state.start.min(i64::MAX - span);
    let graph = Graph {
        source: GraphSource {
            track: id,
            index: index + 1,
            session: s.session_id,
            revision: s.song.ctl.document_revision(),
        },
        start,
        span,
        w: w - 400. * u,
        h: h - 254. * u,
        pad: 10. * u,
    };
    let drag = state
        .drag
        .as_ref()
        .filter(|d| d.source == graph.source && Arc::ptr_eq(&d.doc, doc));
    let mut tick = state.tick;
    if let Some(d) = drag {
        lane.points.retain(|x| Some(*x) != d.old);
        let _ = lane.put(d.point);
        tick = Some(d.point.tick);
    }
    let selected = lane.points.iter().find(|p| Some(p.tick) == tick).copied();
    let hint = selected.map_or_else(
        || {
            format!(
                "{} points   ·   Click to add, drag to move",
                lane.points.len()
            )
        },
        |pt| format!("Tick {}    /    {}", pt.tick, percent(pt.value)),
    );
    let hint = match &state.pass {
        Some(pass) if pass.slot.is_some() => format!(
            "Recording  ·  {}  ·  tick {}",
            percent(pass.value),
            s.position
        ),
        Some(_) if !s.playing => "Armed  ·  Start playback".into(),
        Some(_) => "Armed  ·  Drag Write value".into(),
        None => hint,
    };
    if w >= 1100. * u {
        panel = panel.child(
            p.label(hint, 13., 600., p.dim)
                .absolute(w - 330. * u, 27. * u),
        );
    }

    let label = rack.labels[index]
        .trim()
        .chars()
        .take(24)
        .collect::<String>();
    let title = if label.is_empty() {
        format!(
            "M{}  Macro {}  ·  rack.macro.{}",
            index + 1,
            index + 1,
            index + 1
        )
    } else {
        format!("M{}  {}  ·  rack.macro.{}", index + 1, label, index + 1)
    };
    panel = panel.child(
        p.label(title, 16., 700., p.accent)
            .absolute(288. * u, 25. * u),
    );
    for (key, label, x, next) in [
        (
            "macro-back",
            "‹ Range",
            288.,
            start.saturating_sub(span).max(0),
        ),
        ("macro-forward", "Range ›", 384., start.saturating_add(span)),
    ] {
        panel = panel.child(
            p.control(key, label, 90., false, move |s| {
                s.automation.macro_lanes.start = next
            })
            .absolute(x * u, 62. * u),
        );
    }
    panel = panel.child(
        p.control("macro-locate", "At playhead", 110., false, |s| {
            s.automation.macro_lanes.start = s.position.max(0) / PPQ * PPQ
        })
        .absolute(480. * u, 62. * u),
    );
    for (key, label, x, zoom) in [
        ("macro-out", "−", 596., state.zoom.saturating_sub(1)),
        ("macro-in", "+", 642., (state.zoom + 1).min(4)),
    ] {
        panel = panel.child(
            p.control(key, label, 40., false, move |s| {
                s.automation.macro_lanes.zoom = zoom
            })
            .absolute(x * u, 62. * u),
        );
    }
    panel = panel.child(automation::range::button(
        s,
        p,
        automation::range::Owner::Macro(id, index + 1),
        selected,
        start,
        span,
        w,
    ));
    let base = f64::from(rack.macros[index]);
    let capture_lane = lane.clone();
    panel = panel.child(
        p.control(
            "macro-capture",
            if has_lane {
                "+ At playhead"
            } else {
                "Create lane"
            },
            130.,
            false,
            move |s| {
                let tick = s.position.max(0);
                s.automation.macro_lanes.start = tick / PPQ * PPQ;
                let value = capture_lane.at(tick).unwrap_or(base);
                commit(
                    s,
                    index + 1,
                    None,
                    Some(Point {
                        tick,
                        value,
                        shape: Shape::Linear,
                    }),
                );
            },
        )
        .disabled(state.active())
        .absolute(w - 154. * u, 62. * u),
    );
    panel = panel.child(
        p.control("macro-delete-lane", "Delete lane", 120., false, move |s| {
            s.run(|ctl| ctl.clear_rack_macro_lane(id, index + 1));
            if s.notice.is_empty() {
                s.automation.macro_lanes.tick = None;
                s.automation.macro_lanes.drag = None;
            }
        })
        .disabled(!has_lane || state.active())
        .absolute(w - 288. * u, 62. * u),
    );

    for i in 0..=4 {
        let y = graph.pad + (graph.h - 2. * graph.pad) * i as f32 / 4.;
        panel = panel.child(
            p.label(percent(f64::from(1. - i as f32 / 4.)), 11., 550., p.dim)
                .absolute(284. * u, 120. * u + y),
        );
    }
    for i in 0..8 {
        let beat = (start + span * i / 8) as f64 / PPQ as f64 + 1.;
        panel = panel.child(p.label(format!("{beat:.2}"), 11., 550., p.dim).absolute(
            370. * u + graph.pad + (graph.w - 2. * graph.pad) * i as f32 / 8.,
            103. * u,
        ));
    }
    panel = panel.child(
        graph
            .draw(p, lane, selected, base, s.position.max(0))
            .disabled(state.active())
            .absolute(370. * u, 126. * u),
    );

    let y = h - 104. * u;
    panel = panel.child(
        p.control("macro-read", "Read", 72., state.pass.is_none(), finish)
            .absolute(288. * u, y),
    );
    for (key, label, x, mode) in [
        ("macro-touch", "Touch", 366., Mode::Touch),
        ("macro-latch", "Latch", 444., Mode::Latch),
        ("macro-write", "Write", 522., Mode::Write),
    ] {
        let snapshot = doc.clone();
        panel = panel.child(
            p.control(
                key,
                label,
                72.,
                state.pass.as_ref().is_some_and(|a| a.mode == mode),
                move |s| {
                    if s.lost || s.automation.active() || !Arc::ptr_eq(&snapshot, s.song.doc()) {
                        return;
                    }
                    let Ok(lane) = s.song.ctl.rack_macro_lane(id, index + 1) else {
                        return;
                    };
                    let Some(value) = lane.at(s.position.max(0)) else {
                        s.notice = "Move the playhead onto the lane before arming".into();
                        return;
                    };
                    s.automation.macro_lanes.index = index;
                    s.automation.macro_lanes.tick = None;
                    s.automation.macro_lanes.drag = None;
                    s.automation.macro_lanes.pass = Some(Pass {
                        doc: snapshot.clone(),
                        track: id,
                        index: index + 1,
                        mode,
                        slot: None,
                        merged: None,
                        value,
                        touching: false,
                        played: false,
                        failure: None,
                    });
                    s.notice.clear();
                },
            )
            .disabled(!has_lane || s.lost || state.active())
            .absolute(x * u, y),
        );
    }
    if let Some(pass) = &state.pass {
        let width = (w - 630. * u).max(80. * u);
        let fill = pass.value.clamp(0., 1.) as f32 * width;
        return panel
            .child(
                p.control("macro-discard", "Discard pass", 120., false, cancel)
                    .absolute(288. * u, h - 60. * u),
            )
            .child(
                p.label("Read or stop to finish", 13., 550., p.dim)
                    .absolute(420. * u, h - 54. * u),
            )
            .child(
                el().key("macro-write-value")
                    .size(width, 32. * u)
                    .fill(p.panel)
                    .radius(5. * u)
                    .child(
                        el().size(fill, 32. * u)
                            .fill(p.accent.alpha(0.35))
                            .absolute(0., 0.),
                    )
                    .child(
                        p.label(
                            format!("Write value   {}", percent(pass.value)),
                            13.,
                            600.,
                            p.accent,
                        )
                        .absolute(8. * u, 7. * u),
                    )
                    .absolute(606. * u, y)
                    .on_drag(move |s: &mut Studio, d, tx| {
                        tx.instant();
                        if s.automation
                            .macro_lanes
                            .pass
                            .as_ref()
                            .is_some_and(|pass| pass.failure.is_some())
                        {
                            return;
                        }
                        if d.cancelled() {
                            cancel(s);
                            return;
                        }
                        let Some(pass) = &mut s.automation.macro_lanes.pass else {
                            return;
                        };
                        if pass.index != index + 1 || (d.phase != Phase::Down && !pass.touching) {
                            return;
                        }
                        pass.value = (d.x / width).clamp(0., 1.).into();
                        pass.touching = d.phase != Phase::Up;
                        poll(s, tx);
                    }),
            );
    }
    panel = panel.child(
        p.label(
            if has_lane {
                "Arm a mode to record"
            } else {
                "Create a point to arm"
            },
            13.,
            550.,
            p.dim,
        )
        .absolute(606. * u, y + 6. * u),
    );
    if let Some(pt) = selected {
        for (key, label, x, shape) in [
            ("macro-step", "Step", 288., Shape::Step),
            ("macro-linear", "Linear", 376., Shape::Linear),
            ("macro-curve", "Curved", 464., Shape::Curved),
        ] {
            panel = panel.child(
                p.control(key, label, 82., pt.shape == shape, move |s| {
                    commit(s, index + 1, Some(pt), Some(Point { shape, ..pt }))
                })
                .absolute(x * u, h - 60. * u),
            );
        }
        for (key, label, x, delta) in [
            ("macro-earlier", "−1 tick", 558., -1_i64),
            ("macro-later", "+1 tick", 640., 1),
        ] {
            let tick = pt.tick.saturating_add(delta).max(0);
            panel = panel.child(
                p.control(key, label, 76., false, move |s| {
                    commit(s, index + 1, Some(pt), Some(Point { tick, ..pt }))
                })
                .absolute(x * u, h - 60. * u),
            );
        }
        for (key, label, x, delta) in [
            ("macro-value-down", "−1%", 724., -0.01_f64),
            ("macro-value-up", "+1%", 806., 0.01),
        ] {
            let value = (pt.value + delta).clamp(0., 1.);
            panel = panel.child(
                p.control(key, label, 76., false, move |s| {
                    commit(s, index + 1, Some(pt), Some(Point { value, ..pt }))
                })
                .absolute(x * u, h - 60. * u),
            );
        }
        panel = panel.child(
            p.control("macro-delete", "Delete point", 110., false, move |s| {
                commit(s, index + 1, Some(pt), None)
            })
            .absolute(w - 140. * u, h - 60. * u),
        );
    } else {
        panel = panel.child(
            p.label(
                "Select a point to edit its outgoing curve, time or value.   •   Marks an automated macro.",
                13.,
                550.,
                p.dim,
            )
            .absolute(288. * u, h - 54. * u),
        );
    }
    panel
}

#[derive(Clone, Copy)]
struct Graph {
    source: GraphSource,
    start: i64,
    span: i64,
    w: f32,
    h: f32,
    pad: f32,
}

impl Graph {
    fn xy(self, tick: i64, value: f64) -> [f32; 2] {
        [
            self.pad + (tick - self.start) as f32 / self.span as f32 * (self.w - 2. * self.pad),
            self.pad + (1. - value.clamp(0., 1.) as f32) * (self.h - 2. * self.pad),
        ]
    }

    fn point(self, x: f32, y: f32, shape: Shape) -> Point {
        let frac = ((x - self.pad) / (self.w - 2. * self.pad)).clamp(0., 1.);
        Point {
            tick: self.start + (frac * self.span as f32).round() as i64,
            value: (1. - (y - self.pad) / (self.h - 2. * self.pad))
                .clamp(0., 1.)
                .into(),
            shape,
        }
    }

    fn draw(
        self,
        p: &Palette,
        lane: Lane,
        selected: Option<Point>,
        base: f64,
        playhead: i64,
    ) -> El {
        let u = p.scale;
        let mut art = rune::Shape::new();
        for i in 0..=16 {
            let x = self.pad + (self.w - 2. * self.pad) * i as f32 / 16.;
            art = art.rect(
                [x, self.pad, 1., self.h - 2. * self.pad],
                p.dim.alpha(if i % 4 == 0 { 0.36 } else { 0.13 }),
            );
        }
        for i in 0..=4 {
            let y = self.pad + (self.h - 2. * self.pad) * i as f32 / 4.;
            art = art.rect([self.pad, y, self.w - 2. * self.pad, 1.], p.dim.alpha(0.24));
        }
        if (self.start..=self.start + self.span).contains(&playhead) {
            let x = self.pad
                + (playhead - self.start) as f32 / self.span as f32 * (self.w - 2. * self.pad);
            art = art.rect(
                [x, self.pad, 1.5 * u, self.h - 2. * self.pad],
                p.ink.alpha(0.7),
            );
        }
        let visible =
            automation::projection::visible(&lane.points, self.start, self.start + self.span);
        let path = automation::projection::path(
            &lane.points,
            self.start,
            self.span,
            |tick| lane.at(tick).unwrap_or(base),
            |t, v| self.xy(t, v),
        );
        art = art.stroke(
            path,
            2. * u,
            if lane.points.is_empty() {
                p.dim
            } else {
                p.accent
            },
        );
        for pt in &lane.points[visible.clone()] {
            let [x, y] = self.xy(pt.tick, pt.value);
            let r = if Some(*pt) == selected {
                8. * u
            } else {
                5. * u
            };
            art = art
                .rounded_rect([x - r, y - r, r * 2., r * 2.], r, p.accent)
                .rounded_rect([x - 2. * u, y - 2. * u, 4. * u, 4. * u], 2. * u, p.bg);
        }
        el().key("macro-lane-graph")
            .size(self.w, self.h)
            .radius(6. * u)
            .fill(p.panel)
            .child(canvas(art.view_box(self.w, self.h)).size(self.w, self.h))
            .on_drag(move |s: &mut Studio, d, tx| {
                tx.instant();
                if s.automation.active() {
                    return;
                }
                if d.cancelled() || !self.source.current(s) {
                    s.automation.macro_lanes.drag = None;
                    return;
                }
                if d.phase == Phase::Down {
                    let old = lane.points[visible.clone()]
                        .iter()
                        .filter_map(|p| {
                            let [x, y] = self.xy(p.tick, p.value);
                            let dist = (x - d.x).hypot(y - d.y);
                            (dist <= self.pad).then_some((dist, *p))
                        })
                        .min_by(|a, b| a.0.total_cmp(&b.0))
                        .map(|(_, pt)| pt);
                    s.automation.macro_lanes.drag = Some(Drag {
                        doc: s.song.doc().clone(),
                        source: self.source,
                        old,
                        point: old.unwrap_or_else(|| self.point(d.x, d.y, Shape::Linear)),
                        origin: [d.x, d.y],
                    });
                }
                let Some(mut drag) = s.automation.macro_lanes.drag.take() else {
                    return;
                };
                if drag.source != self.source || !Arc::ptr_eq(&drag.doc, s.song.doc()) {
                    return;
                }
                let dx = d.x - drag.origin[0];
                let dy = d.y - drag.origin[1];
                drag.point = if let Some(pt) = drag.old {
                    let [x, y] = self.xy(pt.tick, pt.value);
                    let mut moved = self.point(x + dx, y + dy, pt.shape);
                    if dx.abs() < 2. * u {
                        moved.tick = pt.tick;
                    }
                    if dy.abs() < 2. * u {
                        moved.value = pt.value;
                    }
                    moved
                } else {
                    self.point(d.x, d.y, Shape::Linear)
                };
                if d.phase == Phase::Up {
                    if drag.old == Some(drag.point) {
                        s.automation.macro_lanes.index = self.source.index - 1;
                        s.automation.macro_lanes.tick = Some(drag.point.tick);
                    } else {
                        commit(s, self.source.index, drag.old, Some(drag.point));
                    }
                } else {
                    s.automation.macro_lanes.drag = Some(drag);
                }
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rizz_core::{ProjectId, ProjectMeta};

    #[test]
    fn graph_release_rejects_another_rack_and_an_undo_restored_snapshot() -> anyhow::Result<()> {
        use rune::{Env, Runtime};

        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let file = crate::Controller::create(&dir.path().join("macros.rizz"))?;
        let mut score = crate::Score::load(&file, true)?;
        let a = score.ctl.add_forge_track("Ballast")?;
        let b = score.ctl.add_forge_track("Gold Finch")?;
        score.reindex();
        let before = score.doc().clone();
        let row = |id| before.tracks().iter().position(|t| t.id() == id).unwrap();
        let mut s = Studio::new(score);
        s.select_track(row(a));
        s.switch(crate::Page::Automation);
        s.automation.rack = true;
        let mut rt = Runtime::new(s, crate::view, (1920., 1080.), Env::new(true, 1.));
        rt.frame(0.);
        rt.settle_all();
        let (x, y) = rt.find("macro-lane-graph").unwrap();
        for owner in [a, b] {
            rt.pointer_down(x, y);
            rt.frame(0.016);
            assert!(rt.state.automation.macro_lanes.drag.is_some());
            if owner == a {
                rt.update(|s, _| s.select_track(row(b)));
                rt.frame(0.016);
            } else {
                rt.state.song.ctl.set_pan(b, 0.25)?;
                assert!(rt.state.song.ctl.undo()?);
            }
            assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
            rt.pointer_up(x + 40., y);
            rt.frame(0.016);
            assert!(rt.state.automation.macro_lanes.drag.is_none());
            assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
            assert!(rt.state.song.ctl.rack_macro_lane(b, 1)?.points.is_empty());
        }
        Ok(())
    }

    fn lane() -> Lane {
        Lane {
            target: "rack.macro.1".into(),
            points: vec![
                Point {
                    tick: 0,
                    value: 0.,
                    shape: Shape::Linear,
                },
                Point {
                    tick: 1000,
                    value: 1.,
                    shape: Shape::Linear,
                },
            ],
        }
    }

    fn armed(mode: Mode) -> Pass {
        Pass {
            doc: Document::new(ProjectMeta::new(
                ProjectId::new(),
                "Test",
                "2026-01-01T00:00:00Z",
                "1",
            ))
            .into(),
            track: TrackId::new(),
            index: 1,
            mode,
            slot: None,
            merged: None,
            value: 0.5,
            touching: false,
            played: false,
            failure: None,
        }
    }

    #[test]
    fn touch_ends_on_release_latch_holds_until_stop() -> Result<(), String> {
        for mode in [Mode::Touch, Mode::Latch] {
            let mut p = armed(mode);
            // Untouched frames in Touch or Latch never start the capture.
            assert!(!p.advance(true, 10, 1, &lane())?);
            assert!(p.slot.is_none());
            p.touching = true;
            assert!(!p.advance(true, 20, 1, &lane())?);
            assert!(p.slot.is_some());
            p.value = 0.75;
            assert!(!p.advance(true, 20, 1, &lane())?);
            p.touching = false;
            // Release ends a Touch pass on the frame itself; Latch holds.
            assert_eq!(p.advance(true, 30, 1, &lane())?, mode == Mode::Touch);
            let close = |lane: &Lane, tick: i64, expect: f64| {
                lane.at(tick).is_some_and(|v| (v - expect).abs() < 1e-9)
            };
            if mode == Mode::Touch {
                let merged = p.merged.clone().expect("touch commit");
                assert_eq!(merged.at(20), Some(0.75));
                // Guard ticks restore the untouched original curve.
                assert!(close(&merged, 19, 0.019));
                assert!(close(&merged, 30, 0.03));
            } else {
                assert!(p.merged.is_none());
                assert!(p.advance(false, 0, 1, &lane())?);
                let merged = p.merged.clone().expect("latch commit at stop");
                assert_eq!(merged.at(20), Some(0.75));
                assert_eq!(merged.at(30), Some(0.75));
                // The released hold ends at the guard after its last sample.
                assert!(close(&merged, 31, 0.031));
            }
        }
        Ok(())
    }

    #[test]
    fn write_starts_on_play_and_stops_before_wrap() -> Result<(), String> {
        let mut p = armed(Mode::Write);
        // A stopped transport never creates the pass.
        assert!(!p.advance(false, 0, 1, &lane())?);
        assert!(p.slot.is_none());
        for tick in [240, 480, 720, 960] {
            assert!(!p.advance(true, tick, 1, &lane())?);
        }
        // The rewind commits before the wrapped tick is sampled.
        assert!(p.advance(true, 120, 1, &lane())?);
        let merged = p.merged.expect("rewind commit");
        let written: Vec<_> = merged
            .points
            .iter()
            .filter(|p| (240..=960).contains(&p.tick))
            .map(|p| p.tick)
            .collect();
        assert_eq!(written, [240, 960]);
        Ok(())
    }

    #[test]
    fn refused_curved_punch_survives_finish_until_explicit_discard() -> anyhow::Result<()> {
        // Regression for the review finding: Retry used to call finish, which
        // took the pass before checking merged - a refused curved split has no
        // merged lane, so the draft silently vanished.
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let mut s = Studio::new(crate::Score::load(&path, true)?);
        s.automation.macro_lanes.pass = Some(Pass {
            failure: Some("Punch would split a curved segment".into()),
            ..armed(Mode::Write)
        });
        // finish (the Retry gesture) must preserve the unmergeable draft.
        finish(&mut s);
        assert!(
            s.automation.macro_lanes.pass.is_some(),
            "refused pass must survive Retry/finish"
        );
        assert!(
            s.automation
                .macro_lanes
                .pass
                .as_ref()
                .is_some_and(|p| p.failure.is_some() && p.merged.is_none())
        );
        // Explicit Discard is the only way out.
        cancel(&mut s);
        assert!(s.automation.macro_lanes.pass.is_none());
        Ok(())
    }

    #[test]
    fn curved_split_punch_is_refused_with_no_merged_lane() -> Result<(), String> {
        // The refusal path itself: punching inside a curved segment errors,
        // never produces a merged lane. The studio poll turns that Err into
        // the failure draft the finish guard protects.
        let curved = Lane {
            target: "rack.macro.1".into(),
            points: vec![
                Point {
                    tick: 0,
                    value: 0.,
                    shape: Shape::Curved,
                },
                Point {
                    tick: 1000,
                    value: 1.,
                    shape: Shape::Linear,
                },
            ],
        };
        let mut p = armed(Mode::Write);
        // Write mode begins capturing on the first playing frame inside the
        // curve; the refusal lands when the closing frame tries to commit a
        // punch that would split the curved segment.
        assert!(!p.advance(true, 500, 1, &curved)?);
        assert!(!p.advance(true, 600, 1, &curved)?);
        let closing = p.advance(false, 700, 1, &curved);
        assert!(
            closing.is_err(),
            "closing inside the curve must refuse the punch, got {closing:?}"
        );
        assert!(p.merged.is_none());
        Ok(())
    }
}
