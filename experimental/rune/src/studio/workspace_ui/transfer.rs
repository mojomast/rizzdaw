//! Wavefolder transfer display (UIW25): two DISTINCT supplied datasets —
//! the static analytical transfer curve and the measured fixed-experiment
//! capture. They are never conflated: the active mode is host truth,
//! switching is a typed intent, each mode renders its own dataset with an
//! exact distinct label, and a dataset that was never supplied renders the
//! honest empty state rather than borrowing the other mode's curve. The
//! dry reference (y = x) is always drawn as a reference, labelled as such.
//! Axis labels exact; supplied coordinates clamp to the ±1 display range,
//! and static analytical curves disclose the stages they omit. Self-contained
//! behind `TransferHost`.

use crate::design::{CAPTION, Tokens};
use rune::tok::space::S1;
use rune::{Cx, El, LineCap, Shape, canvas, col, row, text};

pub const TRANSFER_WIDTH: f32 = 240.0;
pub const TRANSFER_HEIGHT: f32 = 240.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferMode {
    /// Static analytical curve — host-supplied, exact math output.
    Analytical,
    /// Measured fixed-experiment capture — host-supplied real
    /// measurements, a different kind of truth, never interchangeable.
    Measured,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TransferModel {
    pub key: String,
    pub mode: TransferMode,
    /// Static analytical transfer curve as (input, output) pairs in
    /// -1..=1, host-supplied and display-clamped. Empty = not supplied.
    pub analytical: Vec<(f32, f32)>,
    /// Measured fixed-experiment capture, same units, host-supplied.
    /// Empty = not supplied.
    pub measured: Vec<(f32, f32)>,
    pub revision: u64,
}

impl TransferModel {
    pub fn active_curve(&self) -> &[ (f32, f32) ] {
        match self.mode {
            TransferMode::Analytical => &self.analytical,
            TransferMode::Measured => &self.measured,
        }
    }
    pub fn active_label(&self) -> &'static str {
        match self.mode {
            TransferMode::Analytical => "analytical (static)",
            TransferMode::Measured => "measured (experiment)",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TransferUi {
    pub gesture_seq: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TransferAction {
    SelectMode { transfer: String, mode: TransferMode, revision: u64 },
}

#[derive(Clone, Debug, PartialEq)]
pub enum TransferIntent {
    ModeSelect { transfer: String, mode: TransferMode, gesture_id: u64 },
}

pub trait TransferHost {
    fn transfer_ui(&self) -> &TransferUi;
    fn transfer_ui_mut(&mut self) -> &mut TransferUi;
    /// Owned because hosts such as Studio derive the curve from live device
    /// parameters rather than caching a stale precomputed dataset.
    fn transfer_model(&self, key: &str) -> Option<TransferModel>;
    fn emit_transfer(&mut self, intent: TransferIntent);
}

pub fn reduce<S: TransferHost>(s: &mut S, action: TransferAction) -> Vec<TransferIntent> {
    let TransferAction::SelectMode { transfer, mode, revision } = action;
    let Some(model) = s.transfer_model(&transfer) else { return vec![] };
    if model.revision != revision {
        return vec![];
    }
    // Cannot select a mode whose dataset was never supplied — the user
    // would be looking at nothing while believing otherwise.
    let available = match mode {
        TransferMode::Analytical => !model.analytical.is_empty(),
        TransferMode::Measured => !model.measured.is_empty(),
    };
    if !available || mode == model.mode {
        return vec![];
    }
    let ui = s.transfer_ui_mut();
    ui.gesture_seq += 1;
    let id = ui.gesture_seq;
    vec![TransferIntent::ModeSelect { transfer, mode, gesture_id: id }]
}

pub fn dispatch_transfer<S: TransferHost>(s: &mut S, action: TransferAction) {
    for intent in reduce(s, action) {
        s.emit_transfer(intent);
    }
}

fn transfer_point((xi, yi): (f32, f32)) -> [f32; 2] {
    let x = if xi.is_finite() { xi.clamp(-1.0, 1.0) } else { 0.0 };
    let y = if yi.is_finite() { yi.clamp(-1.0, 1.0) } else { 0.0 };
    [
        (x * 0.5 + 0.5) * TRANSFER_WIDTH,
        (1.0 - (y * 0.5 + 0.5)) * TRANSFER_HEIGHT,
    ]
}

fn transfer_shape(model: &TransferModel, t: Tokens) -> Shape {
    let mut shape = Shape::new();
    let to_xy = transfer_point;
    // Dry reference y = x, always present, visually distinct (dim).
    let steps = 16;
    for i in 0..steps {
        let a = -1.0 + 2.0 * i as f32 / steps as f32;
        let b = -1.0 + 2.0 * (i + 1) as f32 / steps as f32;
        shape = shape.line(to_xy((a, a)), to_xy((b, b)), 1.0, LineCap::Round, t.secondary.alpha(0.5));
    }
    // Active dataset, exactly as supplied.
    let curve = model.active_curve();
    for pair in curve.windows(2) {
        shape = shape.line(to_xy(pair[0]), to_xy(pair[1]), 1.5, LineCap::Round, t.accent);
    }
    shape
}

pub fn view<S: TransferHost + 'static>(_s: &S, _cx: &mut Cx<S>, t: Tokens, model: &TransferModel) -> El {
    view_embedded::<S>(t, model)
}

/// Cx-free entry point for embedding the transfer display inside a host
/// layout such as a Studio pedal inspector. Interaction still flows through
/// [`TransferHost`]; the caller supplies the already-derived model.
pub fn view_embedded<S: TransferHost + 'static>(t: Tokens, model: &TransferModel) -> El {
    let key = format!("wui-tf-{}", model.key);
    let tkey = model.key.clone();

    let mut panel = col()
        .key(key.clone())
        .role("group")
        .label("Transfer curve")
        .w(TRANSFER_WIDTH)
        .gap(S1);

    if model.active_curve().is_empty() {
        return panel.child(
            text(format!("{} — no data supplied", model.active_label()))
                .font(CAPTION)
                .color(t.secondary)
                .w(TRANSFER_WIDTH)
                .wrap()
                .key(format!("{key}-nodata")),
        );
    }

    // Mode switcher: distinct honest choices, unavailable modes disabled.
    let other = match model.mode {
        TransferMode::Analytical => TransferMode::Measured,
        TransferMode::Measured => TransferMode::Analytical,
    };
    let other_available = match other {
        TransferMode::Analytical => !model.analytical.is_empty(),
        TransferMode::Measured => !model.measured.is_empty(),
    };
    let other_label = match other {
        TransferMode::Analytical => "analytical (static)",
        TransferMode::Measured => "measured (experiment)",
    };
    let mut switcher = row()
        .key(format!("{key}-switch"))
        .role("button")
        .label(format!("switch to {other_label}"));
    if other_available {
        switcher = switcher
            .focusable(true)
            .on_press(move |s: &mut S, _tx: &mut rune::Tx| {
                let live = match s.transfer_model(&tkey) {
                    Some(m) => m.revision,
                    None => return,
                };
                dispatch_transfer(s, TransferAction::SelectMode {
                    transfer: tkey.clone(),
                    mode: other,
                    revision: live,
                });
            });
    } else {
        switcher = switcher.disabled(true);
    }
    panel = panel.child(switcher.child(
        text(if other_available {
            format!("show {other_label}")
        } else {
            format!("{other_label} unavailable — no data")
        })
        .font(CAPTION)
        .color(if other_available { t.accent } else { t.secondary })
        .w(TRANSFER_WIDTH)
        .wrap()
        .key(format!("{key}-switch-label")),
    ));

    panel = panel.child(
        canvas(transfer_shape(model, t).view_box(TRANSFER_WIDTH, TRANSFER_HEIGHT))
            .key(format!("{key}-canvas"))
            .w(TRANSFER_WIDTH)
            .h(TRANSFER_HEIGHT),
    );
    panel.child(
        text(transfer_axes_caption(model))
            .font(CAPTION)
            .color(t.secondary)
            .w(TRANSFER_WIDTH)
            .wrap()
            .key(format!("{key}-axes")),
    )
}

/// Exact axis labels and mode disclosure. Every drawn curve uses the same
/// ±1 display clamp; static analytical curves additionally disclose the
/// processing stages this memoryless map omits, while a measured capture
/// makes no such analytical claim.
fn transfer_axes_caption(model: &TransferModel) -> String {
    let mut axes = format!(
        "{} · input −1..+1 × output −1..+1 · dry reference (y = x) · display clamp ±1",
        model.active_label(),
    );
    if model.mode == TransferMode::Analytical {
        axes.push_str(" · omits oversampling FIR, DC blocker, latency, smoothing");
    }
    axes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Host {
        ui: TransferUi,
        model: Option<TransferModel>,
        emitted: Vec<TransferIntent>,
    }

    impl Host {
        fn with(model: TransferModel) -> Self {
            Self {
                ui: TransferUi::default(),
                model: Some(model),
                emitted: Vec::new(),
            }
        }
    }

    impl TransferHost for Host {
        fn transfer_ui(&self) -> &TransferUi {
            &self.ui
        }
        fn transfer_ui_mut(&mut self) -> &mut TransferUi {
            &mut self.ui
        }
        fn transfer_model(&self, key: &str) -> Option<TransferModel> {
            self.model
                .as_ref()
                .filter(|model| model.key == key)
                .cloned()
        }
        fn emit_transfer(&mut self, intent: TransferIntent) {
            self.emitted.push(intent);
        }
    }

    fn model(
        mode: TransferMode,
        analytical: &[(f32, f32)],
        measured: &[(f32, f32)],
    ) -> TransferModel {
        TransferModel {
            key: "tf".into(),
            mode,
            analytical: analytical.to_vec(),
            measured: measured.to_vec(),
            revision: 7,
        }
    }

    #[test]
    fn transfer_points_clamp_out_of_range_and_non_finite_values() {
        assert_eq!(transfer_point((-2.0, 5.0)), [0.0, 0.0]);
        assert_eq!(
            transfer_point((2.0, -5.0)),
            [TRANSFER_WIDTH, TRANSFER_HEIGHT]
        );
        assert_eq!(
            transfer_point((f32::NAN, f32::INFINITY)),
            [TRANSFER_WIDTH * 0.5, TRANSFER_HEIGHT * 0.5]
        );
        assert_eq!(
            transfer_point((-0.5, 0.5)),
            [TRANSFER_WIDTH * 0.25, TRANSFER_HEIGHT * 0.25]
        );
    }

    #[test]
    fn axes_caption_discloses_common_clamp_for_both_modes() {
        let analytical = model(TransferMode::Analytical, &[(-1.0, -0.5), (1.0, 0.5)], &[]);
        let caption = transfer_axes_caption(&analytical);
        assert!(caption.contains("display clamp ±1"), "{caption}");
        assert!(
            caption.contains("omits oversampling FIR, DC blocker, latency, smoothing"),
            "{caption}"
        );
        assert!(!caption.contains("measured (experiment)"), "{caption}");

        let measured = model(TransferMode::Measured, &[], &[(-1.0, -0.5), (1.0, 0.5)]);
        let caption = transfer_axes_caption(&measured);
        assert!(caption.contains("measured (experiment)"), "{caption}");
        assert!(caption.contains("display clamp ±1"), "{caption}");
        assert!(!caption.contains("omits oversampling"), "{caption}");
    }

    #[test]
    fn measured_unavailable_is_never_selected_or_aliased() {
        let analytical = [(-1.0, -0.8), (0.0, 0.0), (1.0, 0.8)];
        let mut host = Host::with(model(TransferMode::Analytical, &analytical, &[]));
        {
            let active = host.model.as_ref().unwrap();
            assert_eq!(active.active_curve(), analytical.as_slice());
            assert_eq!(active.active_label(), "analytical (static)");
            assert!(active.measured.is_empty());
        }
        let action = TransferAction::SelectMode {
            transfer: "tf".into(),
            mode: TransferMode::Measured,
            revision: 7,
        };
        assert!(reduce(&mut host, action.clone()).is_empty());
        assert_eq!(host.ui.gesture_seq, 0);
        dispatch_transfer(&mut host, action);
        assert!(
            host.emitted.is_empty(),
            "unavailable measured dataset emits no intent"
        );
        let active = host.model.as_ref().unwrap();
        assert_eq!(active.mode, TransferMode::Analytical);
        assert!(
            active.measured.is_empty(),
            "analytical data never aliases into measured"
        );
    }

    #[test]
    fn selecting_measured_requires_real_data_and_keeps_series_separate() {
        let analytical = [(-1.0, -0.8), (0.0, 0.0), (1.0, 0.8)];
        let measured = [(-1.0, -0.7), (0.0, 0.0), (1.0, 0.7)];
        let mut host = Host::with(model(TransferMode::Analytical, &analytical, &measured));
        assert_ne!(analytical.as_slice(), measured.as_slice());
        let intents = reduce(
            &mut host,
            TransferAction::SelectMode {
                transfer: "tf".into(),
                mode: TransferMode::Measured,
                revision: 7,
            },
        );
        assert_eq!(
            intents,
            vec![TransferIntent::ModeSelect {
                transfer: "tf".into(),
                mode: TransferMode::Measured,
                gesture_id: 1,
            }]
        );
        host.emitted = intents;
        host.model.as_mut().unwrap().mode = TransferMode::Measured;
        {
            let active = host.model.as_ref().unwrap();
            assert_eq!(active.active_curve(), measured.as_slice());
            assert_ne!(active.active_curve(), analytical.as_slice());
            assert_eq!(active.active_label(), "measured (experiment)");
        }
        // Same dataset, stale revision and unknown key are all no-ops.
        assert!(reduce(
            &mut host,
            TransferAction::SelectMode {
                transfer: "tf".into(),
                mode: TransferMode::Measured,
                revision: 7,
            },
        )
        .is_empty());
        assert!(reduce(
            &mut host,
            TransferAction::SelectMode {
                transfer: "tf".into(),
                mode: TransferMode::Analytical,
                revision: 6,
            },
        )
        .is_empty());
        assert!(reduce(
            &mut host,
            TransferAction::SelectMode {
                transfer: "other".into(),
                mode: TransferMode::Analytical,
                revision: 7,
            },
        )
        .is_empty());
        let back = reduce(
            &mut host,
            TransferAction::SelectMode {
                transfer: "tf".into(),
                mode: TransferMode::Analytical,
                revision: 7,
            },
        );
        assert_eq!(back.len(), 1);
        assert!(matches!(
            &back[0],
            TransferIntent::ModeSelect {
                transfer,
                mode: TransferMode::Analytical,
                gesture_id: 2,
            } if transfer == "tf"
        ));
        assert_eq!(host.ui.gesture_seq, 2);
    }

    #[test]
    fn empty_active_dataset_is_honest_and_never_borrows_the_other_mode() {
        let measured = [(-1.0, -0.7), (1.0, 0.7)];
        let mut host = Host::with(model(TransferMode::Analytical, &[], &measured));
        {
            let active = host.model.as_ref().unwrap();
            assert!(active.active_curve().is_empty());
            assert_eq!(active.active_label(), "analytical (static)");
        }
        // Selecting analytical again is a no-op; measured is genuinely supplied.
        assert!(reduce(
            &mut host,
            TransferAction::SelectMode {
                transfer: "tf".into(),
                mode: TransferMode::Analytical,
                revision: 7,
            },
        )
        .is_empty());
        assert_eq!(
            reduce(
                &mut host,
                TransferAction::SelectMode {
                    transfer: "tf".into(),
                    mode: TransferMode::Measured,
                    revision: 7,
                },
            )
            .len(),
            1
        );

        // Measured mode with no measured capture shows no curve, never analytical.
        let mut measured_empty =
            Host::with(model(TransferMode::Measured, &[(-1.0, -0.8), (1.0, 0.8)], &[]));
        {
            let active = measured_empty.model.as_ref().unwrap();
            assert!(active.active_curve().is_empty());
            assert_eq!(active.active_label(), "measured (experiment)");
        }
        assert!(reduce(
            &mut measured_empty,
            TransferAction::SelectMode {
                transfer: "tf".into(),
                mode: TransferMode::Measured,
                revision: 7,
            },
        )
        .is_empty());
    }
}
