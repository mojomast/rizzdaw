//! Numeric value field: drag to change, double-click to type an exact value
//! (R-UI-04), arrow keys when focused.

use std::ops::RangeInclusive;

use egui::{
    Align2, CursorIcon, Id, Key, Rect, Response, Role, Sense, Stroke, StrokeKind, TextEdit, Ui,
    Vec2, Widget, WidgetInfo,
};

use super::InteractState;
use crate::theme::{
    self, ACCENT_A, BG, DANGER, RADIUS_CONTROL, STROKE, TEXT, TEXT_DIM, lerp_color,
};

/// State of an in-progress exact entry.
#[derive(Debug, Clone, Default)]
struct EditState {
    text: String,
    opened: String,
    focus_requested: bool,
    invalid: bool,
    rejected_invalid: bool,
}

/// Opens exact entry for widget `id` with the current value.
pub fn begin_exact_entry(ui: &Ui, id: Id, value: f64, decimals: usize) {
    let mut text = format!("{value:.decimals$}");
    if text.contains('.') {
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
    }
    ui.data_mut(|d| {
        d.insert_temp(
            id.with("exact"),
            EditState {
                opened: text.clone(),
                text,
                focus_requested: false,
                invalid: false,
                rejected_invalid: false,
            },
        );
    });
}

/// Whether exact entry is active for `id`.
#[must_use]
pub fn exact_entry_active(ui: &Ui, id: Id) -> bool {
    ui.data(|d| d.get_temp::<EditState>(id.with("exact")).is_some())
}

/// Terminal state for one exact-entry frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ExactEntryOutcome {
    /// Entry remains open without a terminal input.
    Open,
    /// Valid input was confirmed and clamped to the widget range.
    Commit(f64),
    /// Valid input was confirmed after a malformed retry; callers should clear transient parse feedback.
    CommitInvalid(f64),
    /// Escape, unchanged confirmation, or focus loss ended input without mutation.
    Cancelled,
    /// Cancellation ended input after a malformed retry; callers should clear the transient parse error.
    CancelledInvalid,
    /// Entered text was malformed. Retry-aware callers keep the text open for correction.
    Invalid,
}

/// Shows the exact-entry text field over `rect` if active. Returns
/// `Some(value)` when the user commits a valid number (Enter or focus loss).
/// Escape cancels. The value is clamped to `range`.
pub fn exact_entry(ui: &mut Ui, id: Id, rect: Rect, range: &RangeInclusive<f64>) -> Option<f64> {
    entry_with(ui, id, rect, range, |s| super::units::number(s, None))
}

pub fn entry_with(
    ui: &mut Ui,
    id: Id,
    rect: Rect,
    range: &RangeInclusive<f64>,
    parse: impl FnOnce(&str) -> Option<f64>,
) -> Option<f64> {
    match entry_with_mode(ui, id, rect, range, parse, false) {
        ExactEntryOutcome::Commit(value) => Some(value),
        _ => None,
    }
}

/// Exact-entry variant that keeps malformed Enter input open for correction.
/// Valid input commits through the same parser; Escape and focus loss remain
/// non-mutating cancellation. The malformed frame is marked invalid in paint
/// and AccessKit state until the text changes.
pub fn entry_with_retry(
    ui: &mut Ui,
    id: Id,
    rect: Rect,
    range: &RangeInclusive<f64>,
    parse: impl FnOnce(&str) -> Option<f64>,
) -> ExactEntryOutcome {
    entry_with_mode(ui, id, rect, range, parse, true)
}

fn entry_with_mode(
    ui: &mut Ui,
    id: Id,
    rect: Rect,
    range: &RangeInclusive<f64>,
    parse: impl FnOnce(&str) -> Option<f64>,
    retry_invalid: bool,
) -> ExactEntryOutcome {
    let key = id.with("exact");
    let Some(mut st) = ui.data(|d| d.get_temp::<EditState>(key)) else {
        return ExactEntryOutcome::Cancelled;
    };
    let mut outcome = ExactEntryOutcome::Open;
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    let edit = TextEdit::singleline(&mut st.text)
        .id(key.with("te"))
        .font(theme::mono(theme::FONT_MONO))
        .align(egui::Align2::CENTER_CENTER)
        .desired_width(rect.width())
        .min_size(rect.size())
        .margin(egui::Margin::symmetric(4, 2));
    let r = child.add(edit);
    if r.changed() {
        st.invalid = false;
    }
    if !st.focus_requested {
        r.request_focus();
        st.focus_requested = true;
    }
    let (enter, esc) = ui.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
    let mut done = false;
    if esc {
        done = true;
        outcome = if st.rejected_invalid {
            ExactEntryOutcome::CancelledInvalid
        } else {
            ExactEntryOutcome::Cancelled
        };
    } else if enter || r.lost_focus() {
        // The opened text is rounded for display. Confirming it unchanged is
        // a cancellation, not a request to quantize the underlying value.
        if st.text == st.opened {
            done = true;
            outcome = if st.rejected_invalid {
                ExactEntryOutcome::CancelledInvalid
            } else {
                ExactEntryOutcome::Cancelled
            };
        } else if let Some(v) = parse(&st.text).filter(|v| v.is_finite()) {
            if enter || !retry_invalid {
                let value = v.clamp(*range.start(), *range.end());
                outcome = if st.rejected_invalid {
                    ExactEntryOutcome::CommitInvalid(value)
                } else {
                    ExactEntryOutcome::Commit(value)
                };
            } else {
                outcome = if st.rejected_invalid {
                    ExactEntryOutcome::CancelledInvalid
                } else {
                    ExactEntryOutcome::Cancelled
                };
            }
            done = true;
        } else if enter && retry_invalid {
            st.invalid = true;
            st.rejected_invalid = true;
            r.request_focus();
            outcome = ExactEntryOutcome::Invalid;
        } else {
            done = true;
            outcome = if st.rejected_invalid {
                ExactEntryOutcome::CancelledInvalid
            } else {
                ExactEntryOutcome::Cancelled
            };
        }
    }
    if st.invalid {
        ui.ctx().accesskit_node_builder(r.id, |node| {
            node.set_invalid(egui::accesskit::Invalid::True);
        });
        ui.painter().rect_stroke(
            rect.expand(1.),
            RADIUS_CONTROL,
            Stroke::new(1.5, DANGER),
            StrokeKind::Inside,
        );
    }
    ui.data_mut(|d| {
        if done {
            d.remove::<EditState>(key);
        } else {
            d.insert_temp(key, st);
        }
    });
    if done {
        ui.memory_mut(|m| m.request_focus(id));
    }
    outcome
}

/// A compact numeric field.
#[must_use = "add it with `ui.add(...)`"]
pub struct ValueField<'a> {
    value: &'a mut f64,
    range: RangeInclusive<f64>,
    label: String,
    suffix: String,
    default: Option<f64>,
    decimals: usize,
    speed: f64,
    width: f32,
    enabled: bool,
}

impl<'a> ValueField<'a> {
    /// A field editing `value` within `range`.
    pub fn new(value: &'a mut f64, range: RangeInclusive<f64>) -> Self {
        Self {
            value,
            range,
            label: String::new(),
            suffix: String::new(),
            default: None,
            decimals: 2,
            speed: 0.01,
            width: 80.0,
            enabled: true,
        }
    }
    /// Fields with no natural default keep double-click entry.
    pub fn default_value(mut self, value: f64) -> Self {
        self.default = Some(value);
        self
    }
    /// Accessible name (and tooltip).
    pub fn label(mut self, l: impl Into<String>) -> Self {
        self.label = l.into();
        self
    }
    /// Unit suffix, e.g. `" BPM"`.
    pub fn suffix(mut self, s: impl Into<String>) -> Self {
        self.suffix = s.into();
        self
    }
    /// Decimal places shown.
    pub fn decimals(mut self, d: usize) -> Self {
        self.decimals = d;
        self
    }
    /// Value change per dragged point.
    pub fn speed(mut self, s: f64) -> Self {
        self.speed = s;
        self
    }
    /// Width in points.
    pub fn width(mut self, w: f32) -> Self {
        self.width = w;
        self
    }
    /// Enables or disables the field.
    pub fn enabled(mut self, e: bool) -> Self {
        self.enabled = e;
        self
    }
}

impl Widget for ValueField<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let size = Vec2::new(self.width, 28.0);
        let sense = if self.enabled {
            Sense::click_and_drag()
        } else {
            Sense::hover()
        };
        let (rect, mut response) = ui.allocate_exact_size(size, sense);
        let id = response.id;
        let old = *self.value;

        if exact_entry_active(ui, id) {
            if let Some(v) = entry_with(ui, id, rect, &self.range, |s| {
                use rizz_core::params::ParamUnit as U;
                let suffix = self.suffix.trim();
                let unit = match suffix.to_ascii_lowercase().as_str() {
                    "db" => U::Db,
                    "hz" => U::Hz,
                    "ms" => U::Ms,
                    "%" => U::Percent,
                    _ => {
                        return super::units::number(
                            s.trim().strip_suffix(suffix).unwrap_or(s),
                            Some(U::None),
                        );
                    }
                };
                super::units::number(s, Some(unit))
            }) {
                *self.value = v;
            }
        } else if self.enabled {
            if response.double_clicked()
                && let Some(default) = self.default
            {
                *self.value = default;
            } else if response.double_clicked()
                || (response.clicked() && ui.input(|i| i.modifiers.command))
            {
                begin_exact_entry(ui, id, *self.value, self.decimals);
                ui.ctx().request_repaint();
            } else if response.dragged() {
                let d = response.drag_delta();
                let fine = if ui.input(|i| i.modifiers.shift) {
                    0.1
                } else {
                    1.0
                };
                *self.value += f64::from(d.x - d.y) * self.speed * fine;
            } else {
                *self.value += f64::from(super::knob::wheel(ui, &response)) * self.speed * 10.;
            }
            if response.has_focus() {
                super::lock_arrows(ui, id);
                let step = self.speed * 10.0;
                ui.input(|i| {
                    if i.key_pressed(Key::ArrowUp) || i.key_pressed(Key::ArrowRight) {
                        *self.value += step;
                    }
                    if i.key_pressed(Key::ArrowDown) || i.key_pressed(Key::ArrowLeft) {
                        *self.value -= step;
                    }
                });
                if ui.input(|i| i.key_pressed(Key::Enter)) {
                    begin_exact_entry(ui, id, *self.value, self.decimals);
                }
            }
            response = response.on_hover_cursor(CursorIcon::ResizeHorizontal);
        }
        *self.value = self.value.clamp(*self.range.start(), *self.range.end());
        if (*self.value - old).abs() > f64::EPSILON {
            response.mark_changed();
        }

        let value = *self.value;
        let label = self.label.clone();
        let enabled = self.enabled;
        response.widget_info(|| {
            let mut i = WidgetInfo::new(Role::SpinButton);
            i.enabled = enabled;
            i.label = Some(label.clone());
            i.value = Some(value);
            i
        });

        if ui.is_rect_visible(rect) && !exact_entry_active(ui, id) {
            let st = InteractState::new(ui, &response, self.enabled);
            paint_value_field(
                ui,
                rect,
                &format!("{value:.prec$}{}", self.suffix, prec = self.decimals),
                &st,
            );
        }
        if !self.label.is_empty() {
            response = response.on_hover_text(format!(
                "{} — drag to change, double-click to type",
                self.label
            ));
        }
        response
    }
}

/// Paints a value field body with `text` in state `st`.
pub fn paint_value_field(ui: &Ui, rect: Rect, text: &str, st: &InteractState) {
    let p = ui.painter();
    let stroke = if st.pressed {
        ACCENT_A
    } else {
        lerp_color(STROKE, ACCENT_A, 0.5 * st.hover)
    };
    p.rect(
        rect,
        RADIUS_CONTROL,
        if st.enabled {
            BG
        } else {
            BG.gamma_multiply(0.6)
        },
        Stroke::new(1.0, stroke),
        StrokeKind::Inside,
    );
    let col = if st.enabled {
        TEXT
    } else {
        TEXT_DIM.gamma_multiply(0.6)
    };
    p.text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        theme::mono(theme::FONT_MONO),
        col,
    );
    if st.focused {
        theme::paint_focus_ring(p, rect, RADIUS_CONTROL);
    }
}
