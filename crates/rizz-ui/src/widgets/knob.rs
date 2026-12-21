//! Rotary knob with a rizz-gradient value arc (R-UI-03, R-UI-04).

use std::ops::RangeInclusive;

use egui::{
    Align2, CursorIcon, Key, Pos2, Rect, Response, Sense, Stroke, Ui, Vec2, Widget, WidgetInfo,
};

use super::InteractState;
use super::value_field::{begin_exact_entry, entry_with, exact_entry_active};
use crate::theme::paint_gradient_polyline;
use crate::theme::{self, ACCENT_A, BG, RAISED, STROKE, TEXT, TEXT_DIM, lerp_color};
use rizz_core::params::ParamUnit;

fn drag_step(y: f32, span: f32, shift: bool) -> f32 {
    -y / 200. * span * if shift { 0.1 } else { 1. }
}

/// Consume vertical wheel input once per event, not once per smoothing frame.
pub fn wheel(ui: &Ui, response: &Response) -> f32 {
    if !response.hovered() || !response.enabled() || ui.ctx().text_edit_focused() {
        return 0.;
    }
    ui.input_mut(|i| {
        if i.modifiers.command || i.modifiers.alt || i.modifiers.shift {
            return 0.;
        }
        let mut steps = 0.;
        for event in &i.events {
            if let egui::Event::MouseWheel { delta, .. } = event
                && delta.y.abs() > delta.x.abs()
            {
                steps += delta.y.signum();
            }
        }
        if steps != 0. {
            i.smooth_scroll_delta.y = 0.;
        }
        steps
    })
}

/// What a double-click does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DoubleClick {
    /// Type an exact value (device parameters, R-UI-04).
    ExactEntry,
    /// Reset to the default (mixer pan, R-UI-03).
    #[default]
    Reset,
}

type ExactParser<'a> = Box<dyn Fn(&str) -> Option<f64> + 'a>;

/// A rotary knob.
///
/// - Drag vertically to change it (hold Shift for fine control).
/// - Ctrl+click or Enter opens exact entry; wheel steps while hovered.
/// - A double-click types an exact value or resets, see [`DoubleClick`].
/// - When focused, the arrow keys step it and Home resets it.
#[must_use = "add it with `ui.add(...)`"]
pub struct Knob<'a> {
    value: &'a mut f32,
    range: RangeInclusive<f32>,
    default: f32,
    label: String,
    caption: Option<&'a str>,
    format: Box<dyn Fn(f32) -> String + 'a>,
    exact_parser: Option<ExactParser<'a>>,
    exact_entry_value: Option<Box<dyn Fn(f32) -> f64 + 'a>>,
    diameter: f32,
    inline: bool,
    bipolar: bool,
    double_click: DoubleClick,
    unit: Option<ParamUnit>,
    travel: Option<[f32; 3]>,
    enabled: bool,
    step_size: Option<f32>,
}

impl<'a> Knob<'a> {
    /// A knob for `value` in `range`.
    pub fn new(value: &'a mut f32, range: RangeInclusive<f32>, label: impl Into<String>) -> Self {
        let default = *range.start();
        Self {
            value,
            range,
            default,
            label: label.into(),
            caption: None,
            format: Box::new(|v| format!("{v:.2}")),
            exact_parser: None,
            exact_entry_value: None,
            diameter: 40.0,
            inline: false,
            bipolar: false,
            double_click: DoubleClick::Reset,
            unit: None,
            travel: None,
            enabled: true,
            step_size: None,
        }
    }
    /// Restrict typed suffixes to the value's dimension.
    pub fn unit(mut self, unit: ParamUnit) -> Self {
        self.unit = Some(unit);
        self
    }
    /// Short visual caption; keep the full label for hover and AccessKit.
    pub fn caption(mut self, caption: &'a str) -> Self {
        self.caption = Some(caption);
        self
    }
    /// Applied normalized low, base and high, independent of a pending edit.
    pub fn travel(mut self, range: Option<[f32; 3]>) -> Self {
        self.travel = range.filter(|&[lo, base, hi]| {
            0. <= lo && lo <= hi && hi <= 1. && (0. ..=1.).contains(&base)
        });
        self
    }
    /// Default value (reset target).
    pub fn default_value(mut self, d: f32) -> Self {
        self.default = d;
        self
    }
    /// Readout formatter.
    pub fn format(mut self, f: impl Fn(f32) -> String + 'a) -> Self {
        self.format = Box::new(f);
        self
    }
    /// Exact-entry parser in the knob's physical units.
    pub fn exact_parser(mut self, f: impl Fn(&str) -> Option<f64> + 'a) -> Self {
        self.exact_parser = Some(Box::new(f));
        self
    }
    /// Convert the knob's internal value to the physical text shown when exact
    /// entry opens. The parser still returns internal units.
    pub fn exact_entry_value(mut self, f: impl Fn(f32) -> f64 + 'a) -> Self {
        self.exact_entry_value = Some(Box::new(f));
        self
    }
    /// Knob diameter in points.
    pub fn diameter(mut self, d: f32) -> Self {
        self.diameter = d;
        self
    }
    /// Put the value beside the knob instead of repeating the channel name.
    /// The full label remains available on hover and to assistive technology.
    pub(crate) fn inline(mut self, inline: bool) -> Self {
        self.inline = inline;
        self
    }
    /// Draw the arc from the centre (pan).
    pub fn bipolar(mut self, b: bool) -> Self {
        self.bipolar = b;
        self
    }
    /// Double-click behaviour.
    pub fn double_click(mut self, d: DoubleClick) -> Self {
        self.double_click = d;
        self
    }
    /// Coarse keyboard, wheel and accessibility increment in value units.
    /// Shift-arrow input uses one tenth of this step.
    pub fn step_size(mut self, step: f32) -> Self {
        self.step_size = step.is_finite().then(|| step.abs().max(f32::EPSILON));
        self
    }
    /// Enables or disables the knob.
    pub fn enabled(mut self, e: bool) -> Self {
        self.enabled = e;
        self
    }
}

const START: f32 = std::f32::consts::PI * 0.75;
const SWEEP: f32 = std::f32::consts::PI * 1.5;

pub(crate) fn fixed_travel_position(lo: f64, base: f64, hi: f64) -> Option<f64> {
    ((hi - lo).abs() <= f64::EPSILON && (lo - base).abs() > f64::EPSILON).then_some(lo)
}

/// A narrow outer travel arc; the dot is the exact pre-modulation base,
/// even when modulation travel does not straddle it.
pub(crate) fn paint_range(ui: &Ui, center: Pos2, diameter: f32, [lo, base, hi]: [f32; 3]) {
    let point = |v| center + Vec2::angled(START + SWEEP * v) * (diameter * 0.5 + 1.5);
    if hi > lo {
        let points = (0..=32)
            .map(|n| point(lo + (hi - lo) * n as f32 / 32.))
            .collect();
        ui.painter().add(egui::Shape::line(
            points,
            Stroke::new(1.5, theme::signal::AQUA),
        ));
    } else if let Some(fixed) = fixed_travel_position(lo.into(), base.into(), hi.into()) {
        ui.painter().circle_stroke(
            point(fixed as f32),
            2.6,
            Stroke::new(1.5, theme::signal::AQUA),
        );
    }
    ui.painter().circle_filled(point(base), 1.8, TEXT);
}

impl Widget for Knob<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let d = self.diameter;
        let size = if self.inline {
            Vec2::new(d + 36.0, d)
        } else {
            Vec2::new(d.max(56.0), d + 34.0)
        };
        let sense = if self.enabled {
            Sense::click_and_drag()
        } else {
            Sense::hover()
        };
        let (rect, mut response) = ui.allocate_exact_size(size, sense);
        let id = response.id;
        let (lo, hi) = (*self.range.start(), *self.range.end());
        let exact_value = |value: f32| {
            self.exact_entry_value
                .as_ref()
                .map_or(f64::from(value), |to_text| to_text(value))
        };
        let old = *self.value;
        let span = (hi - lo).max(f32::EPSILON);
        let step = self.step_size.unwrap_or(span / 50.).min(span);
        let readout_rect = if self.inline {
            Rect::from_center_size(
                rect.right_center() - Vec2::new(16.0, 0.0),
                Vec2::new(32.0, 16.0),
            )
        } else {
            Rect::from_min_size(
                Pos2::new(rect.left(), rect.bottom() - 16.0),
                Vec2::new(rect.width(), 16.0),
            )
        };

        if exact_entry_active(ui, id) {
            let r = f64::from(lo)..=f64::from(hi);
            let entry = if self.inline {
                rect
            } else {
                readout_rect.expand2(Vec2::new(0.0, 2.0))
            };
            let unit = self
                .unit
                .or_else(|| (self.bipolar && lo == -1. && hi == 1.).then_some(ParamUnit::Pan));
            let custom = self.exact_parser.as_deref();
            if let Some(v) = entry_with(ui, id, entry, &r, |s| {
                custom.map_or_else(|| super::units::number(s, unit), |parse| parse(s))
            }) {
                *self.value = v as f32;
            }
        } else if self.enabled {
            let ctrl = ui.input(|i| i.modifiers.command);
            if response.double_clicked() && self.double_click == DoubleClick::Reset {
                *self.value = self.default;
            } else if response.double_clicked() || (response.clicked() && ctrl) {
                begin_exact_entry(ui, id, exact_value(*self.value), 6);
                ui.ctx().request_repaint();
            } else if response.dragged() {
                *self.value += drag_step(
                    response.drag_delta().y,
                    span,
                    ui.input(|i| i.modifiers.shift),
                );
            } else {
                *self.value += wheel(ui, &response) * step;
            }
            if response.has_focus() {
                super::lock_arrows(ui, id);
                ui.input(|i| {
                    let key_step = if self.step_size.is_some() && i.modifiers.shift {
                        step * 0.1
                    } else {
                        step
                    };
                    let reserve_for_host =
                        self.step_size.is_some() && (i.modifiers.command || i.modifiers.ctrl);
                    if !reserve_for_host
                        && (i.key_pressed(Key::ArrowUp) || i.key_pressed(Key::ArrowRight))
                    {
                        *self.value += key_step;
                    }
                    if !reserve_for_host
                        && (i.key_pressed(Key::ArrowDown) || i.key_pressed(Key::ArrowLeft))
                    {
                        *self.value -= key_step;
                    }
                    if i.key_pressed(Key::Home) {
                        *self.value = self.default;
                    }
                });
                if ui.input(|i| i.key_pressed(Key::Enter)) {
                    begin_exact_entry(ui, id, exact_value(*self.value), 6);
                }
            }
            response = response.on_hover_cursor(CursorIcon::ResizeVertical);
        }
        *self.value = self.value.clamp(lo, hi);
        if (*self.value - old).abs() > f32::EPSILON {
            response.mark_changed();
        }
        let value = *self.value;
        let text = (self.format)(value);
        let label = self.label.clone();
        let enabled = self.enabled;
        response.widget_info(|| {
            let mut i = WidgetInfo::slider(enabled, f64::from(value), &label);
            i.current_text_value = Some(text.clone());
            i
        });
        ui.ctx().accesskit_node_builder(response.id, |builder| {
            builder.set_min_numeric_value(f64::from(lo));
            builder.set_max_numeric_value(f64::from(hi));
            builder.set_numeric_value_step(f64::from(step));
        });

        if self.inline || self.caption.is_some() {
            response = response.on_hover_text(&self.label);
        }
        if ui.is_rect_visible(rect) && !(self.inline && exact_entry_active(ui, id)) {
            let st = InteractState::new(ui, &response, self.enabled);
            let t = (value - lo) / span;
            let anim_t = theme::animate(ui.ctx(), id.with("t"), t, 0.06);
            let center = if self.inline {
                rect.left_center() + Vec2::new(d * 0.5, 0.0)
            } else {
                Pos2::new(rect.center().x, rect.top() + 14.0 + d * 0.5)
            };
            paint_knob(ui, center, d, anim_t, self.bipolar, &st);
            if let Some(range) = self.travel {
                paint_range(ui, center, d, range);
            }
            let p = ui.painter();
            if !self.inline {
                p.text(
                    Pos2::new(rect.center().x, rect.top()),
                    Align2::CENTER_TOP,
                    self.caption.unwrap_or(&self.label),
                    theme::medium(theme::FONT_SMALL),
                    if st.enabled {
                        TEXT_DIM
                    } else {
                        TEXT_DIM.gamma_multiply(0.5)
                    },
                );
            }
            if !exact_entry_active(ui, id) {
                p.text(
                    readout_rect.center(),
                    Align2::CENTER_CENTER,
                    &text,
                    theme::mono(theme::FONT_SMALL),
                    if st.enabled {
                        TEXT
                    } else {
                        TEXT_DIM.gamma_multiply(0.5)
                    },
                );
            }
            if st.focused {
                theme::paint_focus_ring(
                    p,
                    Rect::from_center_size(center, Vec2::splat(d)),
                    (d * 0.5) as u8,
                );
            }
        }
        response
    }
}

/// Paints a knob at `center` showing normalized value `t` in state `st`.
pub fn paint_knob(ui: &Ui, center: Pos2, d: f32, t: f32, bipolar: bool, st: &InteractState) {
    let p = ui.painter();
    let r_arc = d * 0.5;
    let arc = |a0: f32, a1: f32, r: f32| -> Vec<Pos2> {
        let n = ((a1 - a0).abs() / 0.08).ceil().max(2.0) as usize;
        (0..=n)
            .map(|i| {
                let a = a0 + (a1 - a0) * i as f32 / n as f32;
                center + Vec2::angled(a) * r
            })
            .collect()
    };
    // Track.
    p.add(egui::Shape::line(
        arc(START, START + SWEEP, r_arc - 2.0),
        Stroke::new(3.0, lerp_color(BG, STROKE, 1.0)),
    ));
    // Value arc.
    let (a0, a1) = if bipolar {
        let mid = START + SWEEP * 0.5;
        (mid, START + SWEEP * t)
    } else {
        (START, START + SWEEP * t)
    };
    if (a1 - a0).abs() > 0.01 {
        let (a0, a1) = if a1 < a0 { (a1, a0) } else { (a0, a1) };
        let alpha = if st.enabled { 1.0 } else { 0.35 };
        paint_gradient_polyline(p, &arc(a0, a1, r_arc - 2.0), 3.0, alpha);
    }
    // Body.
    let body_r = r_arc - 7.0;
    p.circle_filled(
        center + Vec2::new(0.0, 1.5),
        body_r,
        egui::Color32::from_black_alpha(90),
    );
    let fill = lerp_color(
        RAISED,
        TEXT,
        0.04 + 0.05 * st.hover + if st.pressed { 0.05 } else { 0.0 },
    );
    p.circle(
        center,
        body_r,
        fill,
        Stroke::new(1.0, lerp_color(STROKE, ACCENT_A, 0.5 * st.hover)),
    );
    // Indicator.
    let a = START + SWEEP * t;
    let col = if st.enabled {
        TEXT
    } else {
        TEXT_DIM.gamma_multiply(0.5)
    };
    p.line_segment(
        [
            center + Vec2::angled(a) * (body_r * 0.35),
            center + Vec2::angled(a) * (body_r - 2.0),
        ],
        Stroke::new(2.0, col),
    );
}

#[cfg(test)]
mod ergonomics {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};
    #[test]
    fn fine_drag_is_one_tenth() {
        assert_eq!(drag_step(-50., 2., false), 0.5);
        assert_eq!(drag_step(50., 2., true), -0.05);
    }

    #[test]
    fn degenerate_travel_marks_fixed_position_only_when_it_differs_from_base() {
        assert_eq!(fixed_travel_position(0.6, 0.5, 0.6), Some(0.6));
        assert_eq!(fixed_travel_position(0.2, 0.5, 0.8), None);
        assert_eq!(fixed_travel_position(0.5, 0.5, 0.5), None);
    }

    #[test]
    fn travel_base_need_not_sit_inside_the_modulation_span() {
        let mut value = 0.5;
        let knob = Knob::new(&mut value, 0. ..=1., "Cutoff").travel(Some([0.6, 0.5, 0.6]));
        assert_eq!(knob.travel, Some([0.6, 0.5, 0.6]));
        let mut value = 0.5;
        let knob = Knob::new(&mut value, 0. ..=1., "Cutoff").travel(Some([0.2, 0.5, 0.1]));
        assert_eq!(knob.travel, None);
    }
    #[test]
    fn double_click_resets_to_declared_default() {
        let mut h = Harness::builder()
            // Three default 250 ms steps would simulate two separate clicks.
            .with_step_dt(1.0 / 60.0)
            .with_size(egui::vec2(240., 180.))
            .with_context_setup(crate::theme::install)
            .build_ui_state(
                |ui, v| {
                    ui.add(Knob::new(v, -1.0..=1., "Balance").default_value(0.));
                },
                0.75,
            );
        h.run_steps(3);
        for _ in 0..2 {
            h.get_by_label("Balance").click();
            h.run_steps(3);
        }
        assert_eq!(*h.state(), 0.);
    }
}
