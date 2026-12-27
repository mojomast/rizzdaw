//! Oscillator morph stack + position scrub (UIW20): every waveform slice
//! is externally supplied PCM — the module never builds or evaluates
//! wavetables in the view. The current slice draws as supplied, the morph
//! stack draws exactly the supplied neighbor slices at their supplied
//! positions, and the position scrubs in exact 0..=1 parameter units.
//! No supplied slice is the honest no-data state. Self-contained behind
//! `OscillatorHost`.

use crate::design::{CAPTION, Tokens};
use rune::tok::space::S1;
use rune::{Cx, El, Key, Phase, Shape, canvas, col, text};

pub const OSC_WIDTH: f32 = 480.0;
pub const OSC_HEIGHT: f32 = 160.0;

#[derive(Clone, Debug, PartialEq)]
pub struct OscillatorModel {
    pub key: String,
    /// Wavetable position 0..=1 — host truth.
    pub position: f32,
    /// The current frame's samples, externally supplied. Empty is the
    /// honest no-data state — nothing is synthesized.
    pub slice: Vec<f32>,
    /// Morph stack context: (position, samples) pairs at host-chosen
    /// positions, externally supplied. May be empty — the stack simply
    /// doesn't render; the current slice still does.
    pub stack: Vec<(f32, Vec<f32>)>,
    pub revision: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct OscillatorUi {
    pub drag: bool,
    pub gesture_seq: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum OscillatorAction {
    /// Absolute position set — the view converts pixels.
    SetPosition {
        oscillator: String,
        position: f32,
        revision: u64,
    },
    /// Ratio-free keyboard nudge in exact parameter steps.
    Nudge {
        oscillator: String,
        delta: f32,
        revision: u64,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum OscillatorIntent {
    SetPosition {
        oscillator: String,
        position: f32,
        gesture_id: u64,
    },
}

pub trait OscillatorHost {
    fn oscillator_ui(&self) -> &OscillatorUi;
    fn oscillator_ui_mut(&mut self) -> &mut OscillatorUi;
    fn oscillator_model(&self, key: &str) -> Option<&OscillatorModel>;
    fn emit_oscillator(&mut self, intent: OscillatorIntent);
}

pub fn reduce<S: OscillatorHost>(s: &mut S, action: OscillatorAction) -> Vec<OscillatorIntent> {
    let (oscillator, position, revision) = match action {
        OscillatorAction::SetPosition {
            oscillator,
            position,
            revision,
        } => (oscillator, position, revision),
        OscillatorAction::Nudge {
            oscillator,
            delta,
            revision,
        } => {
            let Some(model) = s.oscillator_model(&oscillator) else {
                return vec![];
            };
            (oscillator, model.position + delta, revision)
        }
    };
    let Some(model) = s.oscillator_model(&oscillator) else {
        return vec![];
    };
    if model.revision != revision {
        return vec![];
    }
    // No-data honesty: without a supplied slice there is nothing to scrub
    // — the position cannot dispatch.
    if model.slice.is_empty() {
        return vec![];
    }
    let position = if position.is_finite() {
        position.clamp(0.0, 1.0)
    } else {
        model.position
    };
    let ui = s.oscillator_ui_mut();
    ui.gesture_seq += 1;
    let id = ui.gesture_seq;
    vec![OscillatorIntent::SetPosition {
        oscillator,
        position,
        gesture_id: id,
    }]
}

pub fn dispatch_oscillator<S: OscillatorHost>(s: &mut S, action: OscillatorAction) {
    for intent in reduce(s, action) {
        s.emit_oscillator(intent);
    }
}

fn wave_shape(
    mut shape: Shape,
    samples: &[f32],
    y0: f32,
    w: f32,
    h: f32,
    color: rune::Color,
    axis: rune::Color,
) -> Shape {
    if samples.len() < 2 {
        return shape;
    }
    shape = shape.rect([0.0, y0 + h * 0.5 - 0.5, w, 1.0], axis);
    let n = samples.len();
    for i in 0..n - 1 {
        let xa = i as f32 / (n - 1) as f32 * w;
        let xb = (i + 1) as f32 / (n - 1) as f32 * w;
        let ya = y0 + (1.0 - (samples[i] * 0.5 + 0.5)) * h;
        let yb = y0 + (1.0 - (samples[i + 1] * 0.5 + 0.5)) * h;
        shape = shape.line([xa, ya], [xb, yb], 1.0, rune::LineCap::Round, color);
    }
    shape
}

fn osc_shape(model: &OscillatorModel, t: Tokens, width: f32, height: f32) -> Shape {
    let mut shape = Shape::new();
    let axis = t.stroke.alpha(0.45);
    // Morph stack: exactly the supplied neighbor slices, dimmed, at their
    // vertical stack positions (earliest at top).
    let stack_h = height * 0.55;
    let row_h = stack_h / model.stack.len().max(1) as f32;
    for (i, (_pos, samples)) in model.stack.iter().enumerate() {
        shape = wave_shape(
            shape,
            samples,
            4.0 + i as f32 * row_h,
            width,
            (row_h - 4.0).max(4.0),
            t.secondary.alpha(0.4),
            axis,
        );
    }
    // Current slice, full intensity, in the lower region.
    let y0 = stack_h + 8.0;
    let h = height - y0 - 4.0;
    shape = wave_shape(shape, &model.slice, y0, width, h, t.accent, axis);
    // Position marker across the morph dimension.
    let mx = model.position.clamp(0.0, 1.0) * width;
    let left = (mx - 0.5).clamp(0.0, width - 1.0);
    shape.rect([left, 0.0, 1.0, stack_h], t.accent.alpha(0.7))
}

pub fn view<S: OscillatorHost + 'static>(
    _s: &S,
    cx: &mut Cx<S>,
    t: Tokens,
    model: &OscillatorModel,
) -> El {
    let key = format!("wui-osc-{}", model.key);
    if model.slice.is_empty() {
        return col()
            .key(format!("{key}-nodata"))
            .role("alert")
            .label("No oscillator data")
            .child(
                text("No waveform data supplied — position editing is unavailable.")
                    .font(CAPTION)
                    .color(t.secondary),
            );
    }
    let revision = model.revision;
    let okey = model.key.clone();
    let okey2 = model.key.clone();

    // Measure the fixed scroll viewport, independent of the content we size.
    // The host reserves 60 logical points for tabs, gaps and the readout.
    let [w, h] = cx.layout_size("forge-oscillator").unwrap_or_default();
    let panel_width = w.max(OSC_WIDTH);
    let gutter = if panel_width >= 680. { 100. } else { 72. };
    let width = panel_width - gutter - 12.;
    let height = (h - 60.0).max(OSC_HEIGHT);
    let surface = canvas(osc_shape(model, t, width, height).view_box(width, height))
        .key(format!("{key}-surface"))
        .size(width, height)
        .focusable(true)
        .label("oscillator morph position")
        .help("Drag horizontally or use Left and Right. Hold Shift for fine adjustment.")
        .a11y_value(format!("{:.3}", model.position))
        .range_value(model.position as f64, 0.0, 1.0)
        .role("slider")
        .on_drag(move |s: &mut S, d: &mut rune::Drag, _tx| {
            if !matches!(d.phase, Phase::Down | Phase::Move) || d.w <= 0.0 {
                return;
            }
            let position = (d.x / d.w).clamp(0.0, 1.0);
            let live = match s.oscillator_model(&okey) {
                Some(m) => m.revision,
                None => return,
            };
            dispatch_oscillator(
                s,
                OscillatorAction::SetPosition {
                    oscillator: okey.clone(),
                    position,
                    revision: live,
                },
            );
        })
        .on_key_preview(move |s: &mut S, ev, _tx| {
            let fine = ev.mods.shift;
            let step = if fine { 1.0 / 1024.0 } else { 1.0 / 64.0 };
            let delta = match ev.key {
                Key::Right => step,
                Key::Left => -step,
                _ => return false,
            };
            dispatch_oscillator(
                s,
                OscillatorAction::Nudge {
                    oscillator: okey2.clone(),
                    delta,
                    revision,
                },
            );
            true
        });

    // Keep the labels outside the slider. Its hit box and plotted width
    // must use the same coordinates, including both sweep endpoints.
    let mut plot = rune::el()
        .size(panel_width, height)
        .child(surface.absolute(gutter, 0.));
    let stack_height = height * 0.55;
    let row_height = stack_height / model.stack.len().max(1) as f32;
    if row_height >= 18. {
        for (index, (at, _)) in model.stack.iter().enumerate() {
            let label = if gutter >= 100. {
                format!("Slice {at:.3}")
            } else {
                format!("{at:.3}")
            };
            plot = plot.child(
                text(label)
                    .key(format!("{key}-slice-{index}"))
                    .font(CAPTION)
                    .color(t.secondary)
                    .absolute(12., (index as f32 + 0.5) * row_height - 6.),
            );
        }
    }
    plot = plot.child(
        text("Current")
            .key(format!("{key}-current"))
            .font(CAPTION)
            .color(t.accent)
            .absolute(12., (stack_height + height) * 0.5 - 6.),
    );
    col()
        .key(key.clone())
        .role("group")
        .label("Oscillator morph")
        .gap(S1)
        .child(plot)
        .child(
            text(format!(
                "Position {:.3}   ·   Drag or ← → to change   ·   Shift for fine control",
                model.position
            ))
            .font(CAPTION)
            .color(t.secondary)
            .w(panel_width - 24.)
            .truncate()
            .key(format!("{key}-readout")),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, KeyEvent, Runtime, el};

    struct Host {
        model: OscillatorModel,
        ui: OscillatorUi,
        requested: Option<f32>,
    }

    impl OscillatorHost for Host {
        fn oscillator_ui(&self) -> &OscillatorUi {
            &self.ui
        }

        fn oscillator_ui_mut(&mut self) -> &mut OscillatorUi {
            &mut self.ui
        }

        fn oscillator_model(&self, key: &str) -> Option<&OscillatorModel> {
            (key == self.model.key).then_some(&self.model)
        }

        fn emit_oscillator(
            &mut self,
            OscillatorIntent::SetPosition { position, .. }: OscillatorIntent,
        ) {
            self.requested = Some(position);
        }
    }

    #[test]
    fn mounted_oscillator_fits_viewport_and_scrubs_in_local_points() {
        let host = Host {
            model: OscillatorModel {
                key: "test".into(),
                position: 0.5,
                slice: vec![-0.25, 0.5, 0.0],
                stack: vec![(0.0, vec![0.0, 1.0]), (1.0, vec![0.0, -1.0])],
                revision: 1,
            },
            ui: OscillatorUi::default(),
            requested: None,
        };
        let mut rt = Runtime::new(
            host,
            |s: &Host, cx: &mut Cx<Host>| {
                let (w, h) = cx.window_size();
                let body = view(
                    s,
                    cx,
                    crate::design::Direction::Precision.tokens(),
                    &s.model,
                );
                // Leave the panel offset within a larger window, like a Compose split.
                let panel = col()
                    .key("forge-oscillator")
                    .size(w - 60., h - 40.)
                    .scroll(rune::ScrollSpec::default())
                    .child(col().gap(6.).child(el().h(28.)).child(body));
                el().w_full().h_full().child(panel.absolute(30., 20.))
            },
            (1500., 735.),
            Env::new(true, 1.),
        );
        const SURFACE: &str = "wui-osc-test-surface";
        for (window, scale, expected) in [
            ((1500., 735.), 1., [1328., 635.]),
            ((1500., 290.), 1.25, [1328., 190.]),
            ((540., 260.), 1.5, [396., 160.]),
        ] {
            rt.set_viewport(window, scale);
            rt.frame(0.016);
            rt.settle_all();
            let [x, y, w, h] = rt.presented(SURFACE).unwrap().0;
            assert_eq!([w, h], expected);
            for label in ["slice-0", "slice-1", "current"] {
                let [left, top, width, height] =
                    rt.presented(&format!("wui-osc-test-{label}")).unwrap().0;
                assert!(left >= 30. && left + width <= x);
                assert!(top >= y && top + height <= y + h);
            }
            let [_, top, _, height] = rt.presented("wui-osc-test-readout").unwrap().0;
            assert!(top >= y + h && top + height <= window.1 - 20.);
            let mid = y + h * 0.5;
            rt.pointer_down(x + w * 0.25, mid);
            rt.frame(0.016);
            assert_eq!(rt.state.requested, Some(0.25));
            rt.pointer_move(x + w * 0.75, mid);
            rt.frame(0.016);
            rt.pointer_up(x + w * 0.75, mid);
            rt.frame(0.016);
            assert_eq!(rt.state.requested, Some(0.75));
        }
        rt.update(|_, tx| tx.focus(SURFACE, true));
        rt.frame(0.016);
        let mut fine = KeyEvent::from(Key::Right);
        fine.mods.shift = true;
        rt.key(fine);
        rt.frame(0.016);
        assert_eq!(rt.state.requested, Some(0.5 + 1.0 / 1024.0));
    }
}
