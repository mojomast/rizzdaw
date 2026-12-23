//! Automation editor. Graph drags and recorded passes stay local until commit.
#[cfg(test)]
use super::Page;
use super::{Palette, Studio};
use rizz_core::edit::DeviceTarget;
use rizz_core::params::{ParamDesc, ParamUnit};
use rizz_core::{BuiltinKind, DeviceId, DeviceKind, Document, PPQ};
use rizz_engine::automation::{Lane, Lanes, Parameter, Point, Shape};
use rizzdaw_rune::controller::routing::MixAutomationLane;
use rune::{El, Phase, Tx, canvas, el};
use std::sync::Arc;

#[cfg(feature = "workspace-experimental")]
#[path = "automation/compose.rs"]
pub(crate) mod compose;
#[path = "automation/grid.rs"]
mod grid;
use grid::{Axis, Snap};
#[path = "automation/mix.rs"]
mod mix;
#[cfg(feature = "workspace-experimental")]
#[path = "automation/navigator.rs"]
mod navigator;
#[cfg(feature = "workspace-experimental")]
pub(crate) fn navigator_escape(s: &mut Studio, tx: &mut Tx) -> bool {
    range::escape(s, tx) || navigator::escape(s, tx) || compose::escape_drag(s, tx)
}
#[path = "automation/projection.rs"]
pub(crate) mod projection;
#[path = "automation/range.rs"]
pub(super) mod range;

#[derive(Default)]
pub struct State {
    #[cfg(feature = "workspace-experimental")]
    navigator: navigator::State,
    range: Option<range::Editor>,
    master: bool,
    pub(super) rack: bool,
    pub(super) mixer: Option<MixAutomationLane>,
    selected: Option<Control>,
    tick: Option<i64>,
    start: i64,
    zoom: u32,
    snap: Snap,
    drag: Option<Drag>,
    drag_ticket: u32,
    pass: Option<Pass>,
    pub(super) macro_lanes: super::macro_lanes::State,
}

impl State {
    pub(super) fn cancel_range(&mut self) {
        #[cfg(feature = "workspace-experimental")]
        self.navigator.dismiss();
        self.range = None;
        self.drag = None;
        if self.mixer.is_some() {
            self.tick = None;
        }
    }

    pub(super) fn open_effect(
        &mut self,
        track: rizz_core::TrackId,
        device: DeviceId,
        desc: &'static ParamDesc,
    ) {
        if self.active() {
            return;
        }
        // An Arrange reveal may reuse a pane previously showing Mixer,
        // a master lane, a range or the rack. Select the actual FX surface.
        self.cancel_range();
        self.master = false;
        self.mixer = None;
        self.rack = false;
        self.tick = None;
        self.selected = Some(Control {
            target: DeviceTarget::Track(track),
            device,
            desc,
        });
    }

    pub fn active(&self) -> bool {
        self.pass.is_some() || self.macro_lanes.active()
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
    control: Control,
    mode: Mode,
    written: Lane,
    value: f64,
    touching: bool,
    played: bool,
    failure: Option<String>,
}

impl Pass {
    // Return true at a transport boundary. Never write the rewound stop
    // position or the first tick of the next loop into this pass.
    fn advance(&mut self, playing: bool, tick: i64) -> Result<bool, String> {
        if !playing {
            return Ok(self.played);
        }
        self.played = true;
        let points = &mut self.written.points;
        if points.last().is_some_and(|p| p.tick > tick) {
            return Ok(true);
        }
        if !self.touching && self.mode != Mode::Write && points.is_empty() {
            return Ok(false);
        }
        if !self.touching && self.mode == Mode::Touch {
            return Ok(true);
        }
        // A flat hold needs just its endpoints. Don't collapse a hold when
        // replacing its final tick with a new slider value.
        if let [.., a, b] = points.as_slice()
            && a.value == self.value
            && b.value == self.value
            && tick > b.tick
        {
            points.pop();
        }
        self.written.put(Point {
            tick,
            value: self.value,
            shape: Shape::Linear,
        })?;
        Ok(false)
    }
}

pub fn cancel(s: &mut Studio) {
    #[cfg(feature = "workspace-experimental")]
    s.automation.navigator.dismiss();
    s.automation.drag = None;
    if let Some(pass) = s.automation.pass.take() {
        s.song.ctl.monitor_automation(&pass.written, None);
    }
    super::macro_lanes::cancel(s);
}

fn finish(s: &mut Studio) {
    let Some(mut pass) = s.automation.pass.take() else {
        return;
    };
    s.song.ctl.monitor_automation(&pass.written, None);
    if !pass.written.points.is_empty() {
        s.run(|ctl| ctl.record_automation(&pass.doc, pass.control.target, &pass.written));
        if !s.notice.is_empty() {
            pass.failure = Some(s.notice.clone());
            pass.touching = false;
            s.automation.pass = Some(pass);
        }
    }
}

pub fn poll(s: &mut Studio, tx: &mut Tx) -> bool {
    let mut changed = false;
    if s.automation.pass.is_some() {
        changed |= poll_effect(s, tx);
    }
    changed | super::macro_lanes::poll(s, tx)
}

fn poll_effect(s: &mut Studio, tx: &mut Tx) -> bool {
    let visible = s.automation_visible();
    let Some(pass) = &mut s.automation.pass else {
        return false;
    };
    // Only Retry may resubmit a failed draft. In particular a still-running
    // transport must neither extend it nor renew its monitor lease.
    if pass.failure.is_some() {
        return false;
    }
    if !visible
        || s.lost
        || !Arc::ptr_eq(&pass.doc, s.song.doc())
        || s.automation.selected != Some(pass.control)
        || matches!(pass.control.target, DeviceTarget::Track(id) if s.song.doc().tracks().get(s.track).is_none_or(|t| t.id() != id))
    {
        cancel(s);
        if !s.lost {
            s.notice = "Automation pass cancelled · project or selection changed".into();
        }
        return true;
    }
    match pass.advance(s.playing, s.position.max(0)) {
        Err(e) => {
            s.song.ctl.monitor_automation(&pass.written, None);
            pass.touching = false;
            pass.failure = Some(format!("{e} · Retry saves only the captured points"));
        }
        Ok(true) => finish(s),
        Ok(false) => {
            if pass.written.points.is_empty() {
                return false;
            }
            s.song
                .ctl
                .monitor_automation(&pass.written, Some(pass.value));
            tx.instant();
        }
    }
    true
}

struct Drag {
    doc: Arc<Document>,
    graph: Graph,
    old: Option<Point>,
    point: Point,
    origin: [f32; 2],
    axis: Axis,
    snap: Snap,
}

// The same controls can be mounted on the page or in Arrange. A captured
// action belongs to one host and one document generation, even after undo.
#[derive(Clone, Copy, PartialEq)]
struct Source {
    session: rizz_core::ProjectId,
    page: crate::Page,
    revision: u64,
}

impl Source {
    fn of(s: &Studio) -> Self {
        Self {
            session: s.session_id,
            page: s.page,
            revision: s.song.ctl.document_revision(),
        }
    }

    fn current(self, s: &Studio) -> bool {
        self == Self::of(s)
            && s.automation_visible()
            && !s.lost
            && !s.automation.active()
            && !s.automation.rack
            && s.automation.range.is_none()
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Control {
    target: DeviceTarget,
    device: DeviceId,
    desc: &'static ParamDesc,
}

impl Control {
    fn commit(self, s: &mut Studio, old: Option<Point>, new: Option<Point>) {
        if s.automation.active() {
            return;
        }
        s.run(|c| c.edit_automation(self.target, self.device, self.desc.key, old, new));
        if s.notice.is_empty() {
            s.automation.selected = Some(self);
            s.automation.tick = new.map(|p| p.tick);
        }
    }

    fn value(self, v: f64) -> String {
        let unit = match self.desc.unit {
            ParamUnit::Db => " dB",
            ParamUnit::Hz => " Hz",
            ParamUnit::Ratio => ":1",
            ParamUnit::Ms => " ms",
            ParamUnit::Percent => "%",
            ParamUnit::Pan | ParamUnit::None => "",
        };
        format!("{v:.2}{unit}")
    }
}

/// Effects and mix lanes share pointer and range edits. Only effects have
/// a device owner, editable shapes and a recording pass.
#[derive(Clone, Copy, PartialEq)]
enum GraphControl {
    Fx(Control),
    Mix(mix::Control),
}

impl GraphControl {
    fn normalize(self, value: f64) -> f32 {
        match self {
            Self::Fx(c) => c.desc.normalize(value as f32),
            Self::Mix(c) => c.lane.normalize(value as f32),
        }
    }

    fn denormalize(self, value: f32) -> f64 {
        match self {
            Self::Fx(c) => c.desc.denormalize(value).into(),
            Self::Mix(c) => c.lane.denormalize(value).into(),
        }
    }

    fn value(self, value: f64) -> String {
        match self {
            Self::Fx(c) => c.value(value),
            Self::Mix(c) => c.value(value),
        }
    }

    fn at(self, points: &[Point], tick: i64) -> Option<f64> {
        match self {
            Self::Fx(_) => rizz_engine::automation::evaluate(points, tick),
            Self::Mix(c) => mix::value_at(c.lane, points, tick),
        }
    }

    fn commit(self, s: &mut Studio, old: Option<Point>, new: Option<Point>) {
        match self {
            Self::Fx(c) => c.commit(s, old, new),
            Self::Mix(c) => c.commit(s, old, new),
        }
    }
}

/// Preserve rack state while switching owners. Active passes disable switching.
pub(super) fn surface_buttons(s: &Studio, p: &Palette) -> Vec<El> {
    let state = &s.automation;
    let track = s.song.doc().tracks().get(s.track);
    let track_exists = track.is_some();
    let rack_label = if track.is_some_and(|t| t.native_instrument().is_some()) {
        "Forge"
    } else {
        "Rack"
    };
    let mut out = Vec::new();
    for (key, title, x, width, surface) in [
        ("auto-track", "Track FX", 24., 58., 0),
        ("auto-master", "Master FX", 86., 66., 1),
        ("auto-rack", rack_label, 156., 46., 2),
        ("auto-mixer", "Mixer", 206., 48., 3),
    ] {
        let selected = match surface {
            0 => !state.master && !state.rack && state.mixer.is_none(),
            1 => state.master && !state.rack,
            2 => state.rack,
            _ => state.mixer.is_some() && !state.rack,
        };
        out.push(
            p.control(key, title, width, selected, move |s| {
                if s.automation.active() {
                    return;
                }
                s.automation = State {
                    master: surface == 1,
                    rack: surface == 2,
                    mixer: (surface == 3).then_some(MixAutomationLane::Volume),
                    snap: s.automation.snap,
                    drag_ticket: s.automation.drag_ticket,
                    macro_lanes: std::mem::take(&mut s.automation.macro_lanes),
                    ..Default::default()
                };
            })
            .disabled(state.active() || surface != 1 && !track_exists)
            .absolute(x * p.scale, 24. * p.scale),
        );
    }
    out
}

/// Reuse the last matching insert (closest to the fader). The button
/// explicitly advertises an insertion when a device is missing. Recheck
/// both chain and identity so stale clicks never add or retarget a device.
fn shortcut(
    s: &mut Studio,
    source: Source,
    target: DeviceTarget,
    kind: BuiltinKind,
    key: &'static str,
    expected: Option<DeviceId>,
) {
    if !source.current(s) || s.automation.drag.is_some() || s.automation.mixer.is_some() {
        return;
    }
    let doc = s.song.doc();
    let slots = match doc.tracks().get(s.track).filter(|_| !s.automation.master) {
        Some(t) if target == DeviceTarget::Track(t.id()) => t.devices(),
        None if target == DeviceTarget::Master => doc.master().devices(),
        _ => return,
    };
    let current = slots
        .iter()
        .rev()
        .find(|slot| slot.kind() == &DeviceKind::Builtin(kind))
        .map(|d| d.id());
    if current != expected {
        return;
    }
    let Some((_, desc)) = rizz_core::params::find_param(rizz_dsp::builtin_params(kind), key) else {
        return;
    };
    let mut chosen = current;
    if current.is_none() {
        let index = slots.len();
        s.run(|ctl| {
            chosen = Some(ctl.insert_builtin(target, index, kind)?);
            Ok(())
        });
    }
    if let Some(device) = chosen {
        s.automation.selected = Some(Control {
            target,
            device,
            desc,
        });
        s.automation.tick = None;
        s.automation.drag = None;
    }
}

pub fn view(s: &Studio, p: &Palette, w: f32, h: f32) -> El {
    #[cfg(feature = "workspace-experimental")]
    if compose::mounted(s) {
        return compose::view(s, p, w, h);
    }
    surface(s, p, w, h)
}

fn surface(s: &Studio, p: &Palette, w: f32, h: f32) -> El {
    if let Some(editor) = &s.automation.range {
        return editor.view(s, p, w, h);
    }
    if s.automation.rack {
        // The separate macro editor has a fixed eight-row parameter bank.
        // Let that surface scroll without imposing its minimum on the graph.
        let width = w.max(1080. * p.scale);
        let height = h.max(460. * p.scale);
        let mut body = super::macro_lanes::view(s, p, width, height)
            .min_w(width)
            .min_h(height);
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
        return body;
    }
    let u = p.scale;
    let doc = s.song.doc();
    let state = &s.automation;
    #[cfg(feature = "workspace-experimental")]
    if let Some(list) = navigator::view(s, p, w, h) {
        return list;
    }
    // Keep recovery reachable even when the original device is unavailable.
    if let Some(pass) = &state.pass
        && let Some(error) = &pass.failure
    {
        return el()
            .key("automation-panel")
            .size(w, h)
            .fill(p.bg)
            .child(
                p.label(
                    format!(
                        "Pass stopped · {} points retained",
                        pass.written.points.len()
                    ),
                    16.,
                    700.,
                    p.accent,
                )
                .absolute(24. * u, 24. * u),
            )
            .child(p.label(error, 14., 550., p.dim).absolute(24. * u, 60. * u))
            .child(
                p.control("auto-retry", "Retry", 100., false, finish)
                    .disabled(s.lost)
                    .absolute(24. * u, 100. * u),
            )
            .child(
                p.control("auto-discard", "Discard pass", 120., false, cancel)
                    .absolute(136. * u, 100. * u),
            );
    }
    let track = doc.tracks().get(s.track);
    let (target, slots, name) = match track.filter(|_| !state.master) {
        Some(t) => (DeviceTarget::Track(t.id()), t.devices(), t.name()),
        None => (
            DeviceTarget::Master,
            doc.master().devices(),
            "Master output",
        ),
    };
    let name = p.label(
        name.chars().take(24).collect::<String>(),
        15.,
        700.,
        p.accent,
    );
    #[cfg(feature = "workspace-experimental")]
    let name = name.w(138. * u).truncate_fade();
    let mut panel = el()
        .key("automation-panel")
        .size(w, h)
        .fill(p.bg)
        .child(
            el().size(254. * u, h - 24. * u)
                .fill(p.panel)
                .radius(7. * u)
                .absolute(12. * u, 12. * u),
        )
        .child(name.absolute(24. * u, 65. * u));
    #[cfg(feature = "workspace-experimental")]
    {
        panel = panel.child(navigator::trigger(s, p).absolute(168. * u, 59. * u));
    }
    for button in surface_buttons(s, p) {
        panel = panel.child(button);
    }
    let source = Source::of(s);
    for (key, title, x, i) in [
        ("auto-prev-track", "‹ Track", 24., s.track.checked_sub(1)),
        ("auto-next-track", "Track ›", 142., Some(s.track + 1)),
    ] {
        let dest = i.filter(|&i| i < doc.tracks().len());
        panel = panel.child(
            p.control(key, title, 112., false, move |s| {
                if !source.current(s) {
                    return;
                }
                if let Some(i) = dest.filter(|&i| i < s.song.doc().tracks().len()) {
                    s.select_track(i);
                    s.automation = State {
                        mixer: s.automation.mixer,
                        snap: s.automation.snap,
                        drag_ticket: s.automation.drag_ticket,
                        ..State::default()
                    };
                }
            })
            .disabled(state.active() || dest.is_none())
            .absolute(x * u, h - 52. * u),
        );
    }
    if let Some(lane) = state.mixer {
        return mix::view(s, p, w, h, panel, lane);
    }
    let mut active = Vec::new();
    for t in doc.tracks() {
        if let Ok(data) = Lanes::read(t) {
            for lane in data.lanes {
                if let Parameter::Builtin { key, .. } = lane.parameter {
                    active.push((lane.device, key));
                }
            }
        }
    }
    let mut choices = Vec::new();
    for (i, slot) in slots.iter().enumerate() {
        let DeviceKind::Builtin(kind) = slot.kind() else {
            continue;
        };
        for desc in rizz_dsp::builtin_params(*kind)
            .iter()
            .filter(|d| !d.is_discrete() && d.key != "bpm")
        {
            let control = Control {
                target,
                device: slot.id(),
                desc,
            };
            let marked = active
                .iter()
                .any(|(id, key)| *id == slot.id() && key == desc.key);
            let title = format!(
                "{}{:02}  {} / {}",
                if marked { "• " } else { "" },
                i + 1,
                kind.label(),
                desc.name
            );
            choices.push((
                control,
                title,
                marked,
                slot.params().get(desc.key).unwrap_or(desc.default),
            ));
        }
    }
    for (button, kind, param, title, add, x, y, width) in [
        (
            "auto-volume",
            BuiltinKind::GainPan,
            "gain_db",
            "Volume",
            "+ Volume",
            24.,
            98.,
            112.,
        ),
        (
            "auto-pan",
            BuiltinKind::GainPan,
            "pan",
            "Pan",
            "+ Pan",
            142.,
            98.,
            112.,
        ),
        (
            "auto-cutoff",
            BuiltinKind::Filter,
            "freq_hz",
            "Filter cutoff",
            "+ Filter cutoff",
            24.,
            132.,
            230.,
        ),
    ] {
        let existing = slots
            .iter()
            .rev()
            .find(|d| d.kind() == &DeviceKind::Builtin(kind))
            .map(|d| d.id());
        let selected = state.selected.is_some_and(|c| {
            Some(c.device) == existing && c.target == target && c.desc.key == param
        });
        panel = panel.child(
            p.control(
                button,
                if existing.is_some() { title } else { add },
                width,
                selected,
                move |s| shortcut(s, source, target, kind, param, existing),
            )
            .disabled(state.active() || s.lost)
            .absolute(x * u, y * u),
        );
    }
    if choices.is_empty() {
        return panel
            .child(
                p.label(
                    "Choose + Volume, + Pan or + Filter cutoff to start.",
                    15.,
                    600.,
                    p.dim,
                )
                .absolute(300. * u, 42. * u),
            )
            .child(
                p.label(
                    "Click to add points. Drag to move. Shift locks one axis.",
                    14.,
                    550.,
                    p.dim,
                )
                .absolute(300. * u, 78. * u),
            );
    }
    let index = choices
        .iter()
        .position(|c| Some(c.0) == state.selected)
        .or_else(|| choices.iter().position(|c| c.2))
        .unwrap_or(0);
    let rows = ((h / u - 268.) / 34.).floor().max(1.) as usize;
    let offset = index / rows * rows;
    for (i, (control, title, _, _)) in choices.iter().enumerate().skip(offset).take(rows) {
        let control = *control;
        panel = panel.child(
            p.control(
                &format!("auto-param-{i}"),
                &title.chars().take(30).collect::<String>(),
                230.,
                index == i,
                move |s| {
                    s.automation.selected = Some(control);
                    s.automation.tick = None;
                    s.automation.drag = None;
                },
            )
            .disabled(state.active())
            .absolute(24. * u, (168. + (i - offset) as f32 * 34.) * u),
        );
    }
    if choices.len() > rows {
        for (key, title, x, i) in [
            ("auto-prev", "‹ Previous", 24., offset.checked_sub(rows)),
            ("auto-next", "Next ›", 142., Some(offset + rows)),
        ] {
            let next = i.and_then(|i| choices.get(i)).map(|c| c.0);
            panel = panel.child(
                p.control(key, title, 112., false, move |s| {
                    s.automation.selected = next;
                    s.automation.tick = None;
                    s.automation.drag = None;
                })
                .disabled(state.active() || next.is_none())
                .absolute(x * u, h - 92. * u),
            );
        }
    }
    let (control, title, _, base) = &choices[index];
    let c = *control;
    panel = panel.child(
        p.label(
            if w < 900. * u {
                c.desc.name
            } else {
                title.as_str()
            },
            15.,
            700.,
            p.accent,
        )
        .absolute(284. * u, 13. * u),
    );
    let lane = match s.song.ctl.automation_lane(target, c.device, c.desc.key) {
        Ok(lane) => lane,
        Err(e) => {
            return panel.child(
                p.label(e.to_string(), 14., 600., p.dim)
                    .absolute(288. * u, 75. * u),
            );
        }
    };
    editor(
        s,
        p,
        [w, h],
        panel,
        GraphControl::Fx(c),
        lane.points,
        f64::from(*base),
    )
}

fn editor(
    s: &Studio,
    p: &Palette,
    [w, h]: [f32; 2],
    mut panel: El,
    c: GraphControl,
    mut points: Vec<Point>,
    base: f64,
) -> El {
    let state = &s.automation;
    let doc = s.song.doc();
    let u = p.scale;
    let has_lane = !points.is_empty();
    let span = (16 * PPQ) >> state.zoom;
    let start = state.start.min(i64::MAX - span);
    let graph = Graph {
        control: c,
        selection: state.selected,
        source: Source::of(s),
        snap: state.snap,
        start,
        span,
        w: w - 386. * u,
        h: h - 208. * u,
        pad: 10. * u,
    };
    let drag = state
        .drag
        .as_ref()
        .filter(|d| d.graph == graph && Arc::ptr_eq(&d.doc, doc));
    let mut tick = state.tick;
    let mut replace = false;
    if let Some(d) = drag {
        points.retain(|x| Some(*x) != d.old);
        replace = points
            .binary_search_by_key(&d.point.tick, |p| p.tick)
            .is_ok();
        let _ = rizz_engine::automation::put_point(&mut points, d.point);
        tick = Some(d.point.tick);
    }
    let selected = points.iter().find(|p| Some(p.tick) == tick).copied();
    let owner = match c {
        GraphControl::Fx(fx) => range::Owner::Fx(fx),
        GraphControl::Mix(mixer) => range::Owner::Mix(mixer),
    };
    panel = panel.child(range::button(s, p, owner, selected, start, span, w));
    panel = panel.child(
        p.control(
            "auto-snap",
            state.snap.label(),
            92.,
            state.snap != Snap::Free,
            |s| {
                s.automation.snap = s.automation.snap.next();
            },
        )
        .disabled(state.active() || drag.is_some())
        .absolute(w - 218. * u, 8. * u),
    );
    let hint = selected.map_or_else(
        || {
            format!(
                "Bars {} → {}   ·   {} points   ·   Shift: lock axis   ·   Alt: free",
                grid::position(start),
                grid::position(start + span),
                points.len()
            )
        },
        |pt| {
            let mode = drag.map_or("Shift: lock axis   ·   Alt: free", Drag::feedback);
            let warning = if replace { "   ·   Replace" } else { "" };
            format!(
                "{}   ·   tick {}   ·   {}   ·   {mode}{warning}",
                grid::position(pt.tick),
                pt.tick,
                c.value(pt.value)
            )
        },
    );
    let hint = match &state.pass {
        Some(pass) if !pass.written.points.is_empty() => format!(
            "Recording  ·  {}  ·  tick {}",
            c.value(pass.value),
            s.position
        ),
        Some(_) if !s.playing => "Armed  ·  Start playback".into(),
        Some(_) => "Armed  ·  Drag Write value".into(),
        None => hint,
    };
    panel = panel.child(
        p.label(
            hint,
            12.,
            600.,
            if drag.is_some() { p.accent } else { p.ink },
        )
        .key("auto-feedback")
        .absolute(284. * u, h - 102. * u),
    );
    let compact = w < 900. * u;
    let range_width = if compact { 66. } else { 90. };
    let locate_width = if compact { 86. } else { 110. };
    let locate_x = 284. + 2. * (range_width + 6.);
    for (key, label, x, next) in [
        (
            "auto-back",
            "‹ Range",
            284.,
            start.saturating_sub(span).max(0),
        ),
        (
            "auto-forward",
            "Range ›",
            290. + range_width,
            start.saturating_add(span),
        ),
    ] {
        panel = panel.child(
            p.control(key, label, range_width, false, move |s| {
                s.automation.start = next
            })
            .disabled(next == start)
            .absolute(x * u, 44. * u),
        );
    }
    panel = panel.child(
        p.control("auto-locate", "At playhead", locate_width, false, |s| {
            s.automation.start = s.position.max(0) / PPQ * PPQ
        })
        .absolute(locate_x * u, 44. * u),
    );
    for (key, label, x, zoom) in [
        ("auto-out", "−", 6., state.zoom.saturating_sub(1)),
        ("auto-in", "+", 46., (state.zoom + 1).min(4)),
    ] {
        panel = panel.child(
            p.control(key, label, 34., false, move |s| s.automation.zoom = zoom)
                .disabled(zoom == state.zoom)
                .absolute((locate_x + locate_width + x) * u, 44. * u),
        );
    }
    // Capture the running lane (including mix offsets), not its static control.
    // Read at click time so a moving playhead doesn't require a per-frame copy.
    panel = panel.child(
        p.control("auto-capture", "+ At playhead", 104., false, move |s| {
            if !graph.current(s) || s.automation.drag.is_some() {
                return;
            }
            let tick = s.position.max(0);
            let capture = match owner.points(s) {
                Ok(points) => points,
                Err(e) => {
                    s.notice = e.to_string();
                    return;
                }
            };
            s.automation.start = tick / PPQ * PPQ;
            let shape = match capture.binary_search_by_key(&tick, |pt| pt.tick) {
                Ok(_) => {
                    s.automation.tick = Some(tick);
                    return;
                }
                Err(0) => Shape::Linear,
                Err(i) => capture[i - 1].shape,
            };
            c.commit(
                s,
                None,
                Some(Point {
                    tick,
                    value: c.at(&capture, tick).unwrap_or(base),
                    shape,
                }),
            );
        })
        .disabled(state.active() || s.lost || drag.is_some())
        .absolute(w - 120. * u, 44. * u),
    );
    for i in 0..=4 {
        let y = graph.pad + (graph.h - 2. * graph.pad) * i as f32 / 4.;
        let value = c.denormalize(1. - i as f32 / 4.);
        panel = panel.child(
            p.label(c.value(value), 11., 550., p.dim)
                .absolute(280. * u, 94. * u + y),
        );
    }
    panel = panel.child(
        p.label("Bar.beat", 11., 600., p.dim)
            .absolute(280. * u, 78. * u),
    );
    let mut interval = span / 16;
    while interval < span && (graph.w - 2. * graph.pad) * interval as f32 / (span as f32) < 60. * u
    {
        interval *= 2;
    }
    for tick in graph.lines().filter(|tick| tick % interval == 0) {
        let x = graph.x(tick);
        if x > graph.w - 44. * u {
            continue;
        }
        let color = if tick % (4 * PPQ) == 0 { p.ink } else { p.dim };
        panel = panel.child(
            p.label(grid::position(tick), 11., 600., color)
                .key(format!("auto-grid-{tick}"))
                .absolute(370. * u + x, 78. * u),
        );
    }
    if let Some(pass) = &state.pass
        && let (Some(a), Some(b)) = (pass.written.points.first(), pass.written.points.last())
    {
        points.retain(|pt| pt.tick < a.tick || pt.tick > b.tick);
        for pt in &pass.written.points {
            let _ = rizz_engine::automation::put_point(&mut points, *pt);
        }
    }
    panel = panel.child(
        graph
            .draw(p, points, selected, base, s.position, drag.is_some())
            .disabled(state.active() || s.lost)
            .absolute(370. * u, 100. * u),
    );
    let y = h - 78. * u;
    let bottom = h - 42. * u;
    let point_width = if compact { 60. } else { 78. };
    let stride = point_width + 6.;
    let mode_width = if compact { 56. } else { 72. };
    let slider_x = (290. + (mode_width + 6.) * 4.) * u;
    if let Some(pt) = selected.filter(|_| !state.active()) {
        // An unselected lane opens Edit range on the entire visible phrase.
        let (x, row) = match c {
            GraphControl::Fx(_) => (slider_x, y),
            GraphControl::Mix(_) => (284. * u, bottom),
        };
        panel = panel.child(
            p.control("auto-deselect", "Deselect point", 112., false, |s| {
                s.automation.tick = None;
            })
            .disabled(drag.is_some())
            .absolute(x, row),
        );
        panel = panel.child(
            p.control("auto-delete", "Delete point", 94., false, move |s| {
                graph.edit(s, pt, None)
            })
            .disabled(s.lost)
            .absolute(w - 110. * u, bottom),
        );
        for (key, label, x, delta) in [
            ("auto-earlier", "−1 tick", 3., -1_i64),
            ("auto-later", "+1 tick", 4., 1),
        ] {
            let tick = pt.tick.saturating_add(delta).max(0);
            panel = panel.child(
                p.control(key, label, point_width, false, move |s| {
                    graph.edit(s, pt, Some(Point { tick, ..pt }))
                })
                .disabled(s.lost || tick == pt.tick)
                .absolute((284. + x * stride) * u, bottom),
            );
        }
    }
    let GraphControl::Fx(c) = c else {
        return panel;
    };
    panel = panel.child(
        p.control("auto-read", "Read", mode_width, !state.active(), finish)
            .absolute(284. * u, y),
    );
    for (key, label, x, mode) in [
        ("auto-touch", "Touch", 1., Mode::Touch),
        ("auto-latch", "Latch", 2., Mode::Latch),
        ("auto-write", "Write", 3., Mode::Write),
    ] {
        let snapshot = doc.clone();
        panel = panel.child(
            p.control(
                key,
                label,
                mode_width,
                state.pass.as_ref().is_some_and(|a| a.mode == mode),
                move |s| {
                    if !graph.current(s)
                        || s.automation.drag.is_some()
                        || !Arc::ptr_eq(&snapshot, s.song.doc())
                    {
                        return;
                    }
                    let Ok(mut written) =
                        s.song.ctl.automation_lane(c.target, c.device, c.desc.key)
                    else {
                        return;
                    };
                    let Some(value) = written.at(s.position.max(0)) else {
                        return;
                    };
                    written.points.clear();
                    s.automation.selected = Some(c);
                    s.automation.tick = None;
                    s.automation.drag = None;
                    s.automation.pass = Some(Pass {
                        doc: snapshot.clone(),
                        control: c,
                        mode,
                        written,
                        value,
                        touching: false,
                        played: false,
                        failure: None,
                    });
                    s.notice.clear();
                },
            )
            .disabled(!has_lane || s.lost || state.active())
            .absolute((284. + x * (mode_width + 6.)) * u, y),
        );
    }
    if let Some(pass) = &state.pass {
        let width = (w - slider_x - 16. * u).max(80. * u);
        let fill = c.desc.normalize(pass.value as f32) * width;
        return panel
            .child(
                p.control("auto-discard", "Discard pass", 120., false, cancel)
                    .absolute(284. * u, bottom),
            )
            .child(
                p.label("Read or stop to finish", 13., 550., p.dim)
                    .absolute(420. * u, bottom + 6. * u),
            )
            .child(
                el().key("auto-value")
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
                            format!("Write value   {}", c.value(pass.value)),
                            13.,
                            600.,
                            p.accent,
                        )
                        .absolute(8. * u, 7. * u),
                    )
                    .absolute(slider_x, y)
                    .on_drag(move |s: &mut Studio, d, tx| {
                        tx.instant();
                        if s.automation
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
                        let Some(pass) = &mut s.automation.pass else {
                            return;
                        };
                        if pass.control != c || (d.phase != Phase::Down && !pass.touching) {
                            return;
                        }
                        pass.value = c.desc.denormalize((d.x / width).clamp(0., 1.)).into();
                        pass.touching = true;
                        poll(s, tx);
                        if d.phase == Phase::Up
                            && let Some(pass) = &mut s.automation.pass
                            && pass.failure.is_none()
                        {
                            pass.touching = false;
                            if pass.mode == Mode::Touch && !pass.written.points.is_empty() {
                                finish(s);
                            }
                        }
                    }),
            );
    }
    if let Some(pt) = selected {
        for (key, label, x, shape) in [
            ("auto-step", "Step", 0., Shape::Step),
            ("auto-linear", "Linear", 1., Shape::Linear),
            ("auto-curve", "Curved", 2., Shape::Curved),
        ] {
            panel = panel.child(
                p.control(key, label, point_width, pt.shape == shape, move |s| {
                    graph.edit(s, pt, Some(Point { shape, ..pt }))
                })
                .disabled(s.lost)
                .absolute((284. + x * stride) * u, bottom),
            );
        }
    } else {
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
            .absolute(slider_x, y + 6. * u),
        );
        panel = panel.child(
            p.label(
                "Click to add · Drag to move · Select a point to edit its curve.",
                13.,
                550.,
                p.dim,
            )
            .absolute(284. * u, bottom + 6. * u),
        );
    }
    panel
}

#[derive(Clone, Copy, PartialEq)]
struct Graph {
    control: GraphControl,
    selection: Option<Control>,
    source: Source,
    snap: Snap,
    start: i64,
    span: i64,
    w: f32,
    h: f32,
    pad: f32,
}

impl Graph {
    fn current(self, s: &Studio) -> bool {
        let state = &s.automation;
        if !self.source.current(s)
            || self.start != state.start.min(i64::MAX - self.span)
            || self.span != (16 * PPQ) >> state.zoom
            || self.snap != state.snap
        {
            return false;
        }
        match self.control {
            GraphControl::Mix(c) => c.current(s),
            GraphControl::Fx(c) => {
                let target = s
                    .song
                    .doc()
                    .tracks()
                    .get(s.track)
                    .filter(|_| !state.master)
                    .map_or(DeviceTarget::Master, |t| DeviceTarget::Track(t.id()));
                state.mixer.is_none() && self.selection == state.selected && c.target == target
            }
        }
    }

    fn edit(self, s: &mut Studio, pt: Point, new: Option<Point>) {
        if self.current(s) && s.automation.drag.is_none() && s.automation.tick == Some(pt.tick) {
            self.control.commit(s, Some(pt), new);
        }
    }

    fn x(self, tick: i64) -> f32 {
        self.pad + (tick - self.start) as f32 / self.span as f32 * (self.w - 2. * self.pad)
    }

    fn xy(self, tick: i64, value: f64) -> [f32; 2] {
        [
            self.x(tick),
            self.pad + (1. - self.control.normalize(value)) * (self.h - 2. * self.pad),
        ]
    }

    fn point(self, x: f32, y: f32, shape: Shape) -> Point {
        let frac = ((x - self.pad) / (self.w - 2. * self.pad)).clamp(0., 1.);
        Point {
            tick: self.start + (frac * self.span as f32).round() as i64,
            value: self
                .control
                .denormalize(1. - (y - self.pad) / (self.h - 2. * self.pad)),
            shape,
        }
    }

    fn draw(
        self,
        p: &Palette,
        points: Vec<Point>,
        selected: Option<Point>,
        base: f64,
        playhead: i64,
        dragging: bool,
    ) -> El {
        let u = p.scale;
        let mut art = rune::Shape::new();
        for tick in self.lines() {
            art = art.rect(
                [self.x(tick), self.pad, 1., self.h - 2. * self.pad],
                p.dim.alpha(self.strength(tick)),
            );
        }
        for i in 0..=4 {
            let y = self.pad + (self.h - 2. * self.pad) * i as f32 / 4.;
            art = art.rect([self.pad, y, self.w - 2. * self.pad, 1.], p.dim.alpha(0.24));
        }
        let end = self.start + self.span;
        if (self.start..=end).contains(&playhead) {
            art = art.rect([self.x(playhead), 0., 1.5 * u, self.h], p.ink.alpha(0.65));
        }
        if dragging && let Some(pt) = selected {
            let [x, y] = self.xy(pt.tick, pt.value);
            let guide = p.accent.alpha(0.6);
            art = art
                .rect([x, 0., 1.5 * u, self.h], guide)
                .rect([0., y, self.w, 1.5 * u], guide);
        }
        let visible = projection::visible(&points, self.start, end);
        let at = |tick| self.control.at(&points, tick).unwrap_or(base);
        let path: Vec<_> = if matches!(self.control, GraphControl::Mix(_)) {
            // All three mix ramps are straight in screen coordinates. Keep
            // each knot, even when two neighbouring ticks are a pixel apart.
            std::iter::once(self.xy(self.start, at(self.start)))
                .chain(
                    points[visible.clone()]
                        .iter()
                        .filter(|p| self.start < p.tick && p.tick < end)
                        .map(|p| self.xy(p.tick, p.value)),
                )
                .chain(std::iter::once(self.xy(end, at(end))))
                .collect()
        } else {
            projection::path(&points, self.start, self.span, at, |t, v| self.xy(t, v))
        };
        art = art.stroke(
            path,
            2. * u,
            if points.is_empty() { p.dim } else { p.accent },
        );
        for pt in &points[visible.clone()] {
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
        el().key("automation-graph")
            .focusable(self.source.page == crate::Page::Arrange)
            .size(self.w, self.h)
            .radius(6. * u)
            .fill(p.panel)
            .child(canvas(art.view_box(self.w, self.h)).size(self.w, self.h))
            .on_drag(move |s: &mut Studio, d, tx| {
                // Rune carries data with the pointer capture. A retired Up or
                // Cancel must not take a newer preview on the very same graph.
                if d.phase != Phase::Down && d.data as u32 != s.automation.drag_ticket {
                    return;
                }
                tx.instant();
                if d.cancelled() || !self.current(s) {
                    s.automation.drag = None;
                    return;
                }
                if d.phase == Phase::Down {
                    // Keep tickets exactly representable in the f32 scratch slot.
                    s.automation.drag_ticket = s.automation.drag_ticket % (1 << 24) + 1;
                    d.data = s.automation.drag_ticket as f32;
                    if self.source.page == crate::Page::Arrange {
                        tx.focus("automation-graph", false);
                    }
                    let old = points[visible.clone()]
                        .iter()
                        .filter_map(|p| {
                            let [x, y] = self.xy(p.tick, p.value);
                            let dist = (x - d.x).hypot(y - d.y);
                            (dist <= self.pad).then_some((dist, *p))
                        })
                        .min_by(|a, b| a.0.total_cmp(&b.0))
                        .map(|(_, pt)| pt);
                    s.automation.drag = Some(Drag {
                        doc: s.song.doc().clone(),
                        graph: self,
                        old,
                        point: old.unwrap_or_else(|| self.point(d.x, d.y, Shape::Linear)),
                        origin: [d.x, d.y],
                        axis: if d.press_mods().shift {
                            Axis::Pending
                        } else {
                            Axis::Both
                        },
                        snap: if d.press_mods().alt {
                            Snap::Free
                        } else {
                            self.snap
                        },
                    });
                }
                let Some(mut drag) = s.automation.drag.take() else {
                    return;
                };
                if drag.graph != self || !Arc::ptr_eq(&drag.doc, s.song.doc()) {
                    return;
                }
                drag.update(d.x, d.y, u);
                if d.phase == Phase::Up {
                    if drag.old == Some(drag.point) {
                        if let GraphControl::Fx(c) = self.control {
                            s.automation.selected = Some(c);
                        }
                        s.automation.tick = Some(drag.point.tick);
                    } else {
                        self.control.commit(s, drag.old, Some(drag.point));
                    }
                } else {
                    s.automation.drag = Some(drag);
                }
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rizz_core::{BuiltinKind, ProjectId, ProjectMeta};

    pub(super) fn armed(mode: Mode) -> Pass {
        let device = DeviceId::new();
        let kind = BuiltinKind::Filter;
        let desc = rizz_core::params::find_param(rizz_dsp::builtin_params(kind), "freq_hz")
            .unwrap()
            .1;
        Pass {
            doc: Document::new(ProjectMeta::new(
                ProjectId::new(),
                "Test",
                "2026-01-01T00:00:00Z",
                "1",
            ))
            .into(),
            control: Control {
                target: DeviceTarget::Master,
                device,
                desc,
            },
            mode,
            written: Lane {
                device,
                parameter: Parameter::Builtin {
                    kind,
                    key: desc.key.into(),
                },
                points: vec![],
            },
            value: 500.,
            touching: false,
            played: false,
            failure: None,
        }
    }

    #[test]
    fn compact_cutoff_drag_preserves_exact_value_curve_and_refuses_restored_revision()
    -> anyhow::Result<()> {
        use crate::{Controller, Score};
        use rune::{Env, Mods, PhysicalInput, Runtime};
        let path = std::env::temp_dir().join(format!("graph-{}.rizz", ProjectId::new()));
        let file = Controller::create(&path)?;
        let mut studio = Studio::new(Score::load(&file, true)?);
        studio.switch(Page::Automation);
        let mut rt = Runtime::new(
            studio,
            |s: &Studio, _: &mut rune::Cx<Studio>| {
                view(s, &Palette::new(s.style, 760., 360., 1.), 760., 360.)
            },
            (760., 360.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        rt.click("auto-cutoff");
        let c = rt.state.automation.selected.unwrap();
        let key = c.desc.key;
        let original = Point {
            tick: 7680,
            value: f64::from(c.desc.denormalize(0.5)).round() + 0.01,
            shape: Shape::Curved,
        };
        rt.update(|s, _| {
            s.song
                .ctl
                .edit_automation(c.target, c.device, key, None, Some(original))
                .unwrap();
        });
        rt.frame(0.016);
        rt.click("auto-snap");
        rt.settle_all();
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        let (x, y) = rt.find("automation-graph").unwrap();
        rt.physical_input(PhysicalInput::Modifiers(Mods {
            shift: true,
            ..Default::default()
        }));
        rt.pointer_down(x, y);
        rt.pointer_move(x + 30., y + 3.);
        rt.frame(0.016);
        rt.pointer_move(x + 60., y + 40.);
        rt.frame(0.016);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert!(rt.elements().iter().any(|e| {
            !e.exiting
                && e.key.as_deref() == Some("auto-feedback")
                && e.text
                    .as_deref()
                    .is_some_and(|text| text.contains("Time only") && text.contains("10320"))
        }));
        rt.pointer_up(x + 60., y + 40.);
        rt.frame(0.016);
        rt.physical_input(PhysicalInput::Modifiers(Default::default()));
        let points = |s: &Studio| {
            s.song
                .ctl
                .automation_lane(c.target, c.device, key)
                .unwrap()
                .points
        };
        assert_eq!(
            points(&rt.state),
            [Point {
                tick: 10320,
                ..original
            }]
        );
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        rt.settle_all();
        rt.frame(0.016);
        // At the host minimum none of the selected-point controls overlap.
        let elements = rt.elements();
        let mut rects: Vec<[f32; 4]> = Vec::new();
        for key in [
            "auto-snap",
            "auto-range",
            "auto-back",
            "auto-forward",
            "auto-in",
            "auto-out",
            "auto-locate",
            "auto-capture",
            "automation-graph",
            "auto-read",
            "auto-touch",
            "auto-latch",
            "auto-write",
            "auto-step",
            "auto-linear",
            "auto-curve",
            "auto-earlier",
            "auto-later",
            "auto-delete",
            "auto-deselect",
        ] {
            let [x, y, w, h] = elements
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                .unwrap()
                .rect;
            assert!(
                x >= 0. && y >= 0. && x + w <= 760. && y + h <= 360.,
                "{key} out of bounds"
            );
            for &[a, b, c, d] in &rects {
                assert!(
                    x + w <= a || y + h <= b || a + c <= x || b + d <= y,
                    "{key} overlaps another control"
                );
            }
            rects.push([x, y, w, h]);
        }
        rt.click("auto-deselect");
        rt.click("auto-range");
        rt.settle_all();
        rt.frame(0.016);
        assert!(rt.elements().iter().any(|e| {
            !e.exiting
                && e.key.as_deref() == Some("range-musical")
                && e.text
                    .as_deref()
                    .is_some_and(|text| text.contains("1.1 → 5.1") && text.contains("15360 ticks"))
        }));
        rt.click("range-back");
        rt.update(|s, _| assert!(s.song.ctl.undo().unwrap()));
        rt.settle_all();
        rt.frame(0.016);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(points(&rt.state), [original]);
        rt.pointer_down(x, y);
        rt.pointer_move(x + 50., y);
        rt.frame(0.016);
        assert!(rt.state.automation.drag.is_some());
        let id = before.tracks()[0].id();
        rt.state.song.ctl.set_pan(id, 0.25)?;
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.pointer_up(x + 50., y);
        rt.frame(0.016);
        assert!(rt.state.automation.drag.is_none());
        assert_eq!(points(&rt.state), [original]);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        drop(rt);
        std::fs::remove_file(file)?;
        Ok(())
    }

    #[test]
    fn graphical_shortcuts_share_gain_pan_and_reopen_effect_and_forge_curves() -> anyhow::Result<()>
    {
        use crate::{Controller, Score};
        use rune::{Env, Runtime};
        let dir = std::env::temp_dir().join(format!("auto-{}", ProjectId::new()));
        std::fs::create_dir(&dir)?;
        let file = Controller::create(&dir.join("song.rizz"))?;
        let mut score = Score::load(&file, true)?;
        let track = score.ctl.add_forge_track("Ballast")?;
        let mut studio = Studio::new(score);
        studio.select_track(
            studio
                .song
                .doc()
                .tracks()
                .iter()
                .position(|t| t.id() == track)
                .unwrap(),
        );
        studio.switch(Page::Automation);
        let mut rt = Runtime::new(studio, crate::view, (1920., 1080.), Env::new(true, 1.));
        rt.frame(0.);
        rt.settle_all();
        let mut expected = Vec::new();
        for (button, key) in [
            ("auto-volume", "gain_db"),
            ("auto-pan", "pan"),
            ("auto-cutoff", "freq_hz"),
        ] {
            rt.click(button);
            rt.settle_all();
            let ctrl = rt.state.automation.selected.unwrap();
            assert_eq!(ctrl.desc.key, key);
            let (x, y) = rt.find("automation-graph").unwrap();
            rt.pointer_down(x, y);
            rt.frame(0.016);
            rt.pointer_up(x, y);
            rt.frame(0.016);
            let lane = |s: &Studio| s.song.ctl.automation_lane(ctrl.target, ctrl.device, key);
            let before = lane(&rt.state)?.points[0];
            rt.pointer_down(x, y);
            rt.pointer_move(x + 48., y - 18.);
            rt.frame(0.016);
            rt.pointer_up(x + 48., y - 18.);
            rt.frame(0.016);
            rt.click("auto-curve");
            let moved = lane(&rt.state)?.points[0];
            assert!(moved.tick > before.tick && moved.value > before.value);
            assert_eq!(moved.shape, Shape::Curved);
            rt.click("auto-delete");
            assert!(lane(&rt.state)?.points.is_empty());
            rt.click("Undo");
            assert_eq!(lane(&rt.state)?.points, [moved]);
            expected.push((ctrl, moved));
        }
        assert_eq!(expected[0].0.device, expected[1].0.device);
        assert_ne!(expected[0].0.device, expected[2].0.device);
        rt.click("auto-rack");
        rt.click("macro-lane-1");
        rt.click("macro-lane-graph");
        rt.click("macro-curve");
        let copy = dir.join("curves.rizz");
        rt.state.song.ctl.save_as(&copy)?;
        drop(rt);
        let reopened = Score::load(&copy, true)?;
        for (ctrl, pt) in expected {
            assert_eq!(
                reopened
                    .ctl
                    .automation_lane(ctrl.target, ctrl.device, ctrl.desc.key)?
                    .points,
                [pt]
            );
        }
        let macro_lane = reopened.ctl.rack_macro_lane(track, 1)?;
        assert_eq!(macro_lane.points.len(), 1);
        assert_eq!(macro_lane.points[0].shape, Shape::Curved);
        drop(reopened);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn failed_commit_can_be_retried_or_explicitly_discarded() -> anyhow::Result<()> {
        use crate::{Controller, Score};
        use rizz_engine::automation::MAX_POINTS;
        let path = std::env::temp_dir().join(format!("pass-{}.rizz", ProjectId::new()));
        let file = Controller::create(&path)?;
        let mut s = Studio::new(Score::load(&file, true)?);
        let target = DeviceTarget::Master;
        let id = s.song.ctl.insert_builtin(target, 0, BuiltinKind::Filter)?;
        let pt = Point {
            tick: 0,
            value: 500.,
            shape: Shape::Linear,
        };
        s.song
            .ctl
            .edit_automation(target, id, "freq_hz", None, Some(pt))?;
        let original = s.song.doc().clone();
        let mut draft = armed(Mode::Write);
        draft.doc = original.clone();
        draft.control.device = id;
        draft.written.device = id;
        draft.written.points = vec![Point {
            tick: 120,
            value: 600.,
            ..pt
        }];
        s.automation.pass = Some(draft);
        // A concurrent gesture temporarily prevents a history push.
        s.song.ctl.begin_gesture("busy");
        finish(&mut s);
        let held = s.automation.pass.as_ref().unwrap();
        assert!(held.failure.is_some());
        assert_eq!(held.written.at(120), Some(600.));
        assert!(Arc::ptr_eq(&original, s.song.doc()));
        s.song.ctl.end_gesture();
        finish(&mut s);
        assert!(!s.automation.active());
        assert_eq!(
            s.song.ctl.automation_lane(target, id, "freq_hz")?.at(120),
            Some(600.)
        );
        assert!(s.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&original, s.song.doc()));

        let mut draft = armed(Mode::Write);
        draft.doc = original.clone();
        draft.control.device = id;
        draft.written.device = id;
        draft.written.points = (1..=MAX_POINTS)
            .map(|i| Point {
                tick: i as i64,
                ..pt
            })
            .collect();
        s.automation.pass = Some(draft);
        finish(&mut s);
        let held = s.automation.pass.as_ref().unwrap();
        assert!(
            held.failure
                .as_ref()
                .is_some_and(|e| e.contains("Lane full"))
        );
        assert_eq!(held.written.points.len(), MAX_POINTS);
        cancel(&mut s);
        assert!(!s.automation.active());
        assert!(Arc::ptr_eq(&original, s.song.doc()));
        drop(s);
        std::fs::remove_file(file)?;
        Ok(())
    }

    #[test]
    fn touch_ends_on_release_latch_holds_until_stop() -> Result<(), String> {
        for mode in [Mode::Touch, Mode::Latch] {
            let mut p = armed(mode);
            assert!(!p.advance(true, 10)?);
            assert!(p.written.points.is_empty());
            p.touching = true;
            assert!(!p.advance(true, 20)?);
            p.value = 600.;
            assert!(!p.advance(true, 20)?);
            p.touching = false;
            assert_eq!(p.advance(true, 30)?, mode == Mode::Touch);
            assert!(p.advance(false, 0)?);
            assert_eq!(
                p.written.points.len(),
                if mode == Mode::Latch { 2 } else { 1 }
            );
            assert_eq!(p.written.points[0].value, 600.);
            assert_eq!(p.written.points[0].tick, 20);
        }
        Ok(())
    }

    #[test]
    fn write_starts_on_play_and_stops_before_wrap() -> Result<(), String> {
        let mut p = armed(Mode::Write);
        assert!(!p.advance(false, 0)?);
        for tick in [240, 480, 720, 960] {
            assert!(!p.advance(true, tick)?);
        }
        assert!(p.advance(true, 120)?);
        assert_eq!(
            p.written.points.iter().map(|p| p.tick).collect::<Vec<_>>(),
            [240, 960]
        );
        Ok(())
    }
}
