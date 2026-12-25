//! Workspace mixer graduations. Gain and measured level have different
//! origins and tapers. Space each ruler in *screen* coordinates, keeping
//! unity/full-scale first when the bottom panel leaves little travel.
use super::*;

const SCALE: TextStyle = TextStyle::new(10.0, 550.0).mono().lh(12.0);
const MARKS: [(f32, &str); 19] = [
    (0.0, "0"),
    (-24.0, "-24"),
    (f32::NEG_INFINITY, "-∞"),
    (-60.0, "-60"),
    (-12.0, "-12"),
    (6.0, "+6"),
    (-6.0, "-6"),
    (-36.0, "-36"),
    (-48.0, "-48"),
    (-18.0, "-18"),
    (-3.0, "-3"),
    (3.0, "+3"),
    (-9.0, "-9"),
    (-30.0, "-30"),
    (-42.0, "-42"),
    (-1.0, "-1"),
    (1.0, "+1"),
    (-15.0, "-15"),
    (-21.0, "-21"),
];

#[derive(Clone, Copy)]
enum Scale {
    Gain,
    Level,
}

impl Scale {
    fn ticks(self, g: Geometry) -> impl Iterator<Item = (f32, f32, Option<&'static str>)> {
        // Keep tick and label collision tests independent: a short tick is
        // still useful at a detent where the number would overlap its peer.
        let mut marks = [f32::NEG_INFINITY; MARKS.len()];
        let mut labels = [f32::NEG_INFINITY; MARKS.len()];
        let travel = g.travel();
        MARKS
            .into_iter()
            .enumerate()
            .filter_map(move |(i, (db, label))| {
                let y = match self {
                    Self::Gain => fader_y(db, g.fader_top, travel),
                    Self::Level if db.is_finite() => meter_y(db, g.fader_top, travel),
                    Self::Level => return None,
                };
                if marks[..i].iter().any(|prev| (y - prev).abs() < 4.0) {
                    return None;
                }
                marks[i] = y;
                // Reserve the finer numbered divisions for wide strips.
                let major = i < 9 || g.width >= 145.0;
                let show = major
                    && travel >= 16.0
                    && labels[..i].iter().all(|prev| (y - prev).abs() >= 14.0);
                if show {
                    labels[i] = y;
                }
                Some((db, y, show.then_some(label)))
            })
    }
}

fn gain_mark_left(g: Geometry) -> f32 {
    // On a narrow strip shorten the tick, not the three-character label.
    (g.fader_x - 19.0_f32.max(g.cap_w * 0.5)).max(6.0 + 18.0 + 3.0)
}

pub(super) fn rulers(mut shape: Shape, g: Geometry, height: f32, t: Tokens) -> (Shape, El) {
    let mut overlay = el().absolute(0.0, 0.0).size(g.width, height).a11y_hidden();
    let right = g.fader_x - 7.0;
    for (db, y, label) in Scale::Gain.ticks(g) {
        let unity = db == 0.0;
        let left = if label.is_some() {
            gain_mark_left(g)
        } else {
            right - 6.0
        };
        let color = if unity { t.accent } else { t.secondary };
        if unity && label.is_some() {
            shape = shape.rounded_rect([left - 13., y - 6., 13., 12.], 3., t.accent.alpha(0.17));
        }
        shape = shape.line(
            [left, y],
            [
                if unity {
                    g.fader_x + g.cap_w * 0.5 + 3.0
                } else {
                    right
                },
                y,
            ],
            if unity { 2.0 } else { 1.0 },
            LineCap::Butt,
            if unity {
                color
            } else if label.is_some() {
                color.alpha(0.72)
            } else {
                t.secondary.alpha(0.42)
            },
        );
        if let Some(label) = label {
            let x = left - 3.0 - label.chars().count() as f32 * 6.0;
            overlay = overlay.child(text(label).font(SCALE).color(color).absolute(x, y - 6.0));
        }
    }
    for (db, y, label) in Scale::Level.ticks(g) {
        let color = if db == 0.0 { t.warning } else { t.secondary };
        if let Some(label) = label {
            overlay = overlay.child(
                text(label)
                    .font(SCALE)
                    .color(color)
                    .absolute(g.meter_label_x, y - 6.0),
            );
        }
        shape = shape.line(
            [g.meter_x - 5.0, y],
            [g.meter_x - 1.0, y],
            1.0,
            LineCap::Butt,
            color.alpha(0.65),
        );
    }
    if g.travel() >= 24.0 {
        for (side, label) in ["L", "R"].into_iter().enumerate() {
            let x = g.meter_x + side as f32 * (g.meter_w + g.meter_gap) + g.meter_w * 0.5;
            overlay = overlay.child(
                text(label)
                    .font(MICRO)
                    .color(t.secondary)
                    .absolute(x - 2.75, g.fader_bottom + 2.0),
            );
        }
    }
    (shape, overlay)
}

fn level(db: f32, available: bool) -> String {
    if !available {
        "N/A".into()
    } else if db <= -60.0 {
        "—".into()
    } else {
        format!("{db:+.1}")
    }
}

/// Only the pinned output gets a numeric stereo bridge. Use held peaks for
/// the first line so transients and asymmetric clipping remain inspectable.
pub(super) fn bridge(meter: Meter, width: f32, t: Tokens) -> El {
    let mut panel = el()
        .size(width, 56.0)
        .radius(4.0)
        .fill(t.background)
        .a11y_hidden();
    let column = (width - 40.0) * 0.5;
    for (i, label) in ["dBFS", "HOLD", "RMS"].into_iter().enumerate() {
        panel = panel.child(
            text(label)
                .font(MICRO)
                .color(t.secondary)
                .absolute(6.0, 5.0 + i as f32 * 17.0),
        );
    }
    let hold = meter.hold_db();
    for (side, label) in ["L", "R"].into_iter().enumerate() {
        let x = 38.0 + side as f32 * column;
        panel = panel.child(text(label).font(MICRO).color(t.secondary).absolute(x, 5.0));
        for (row, db) in [hold[side], meter.rms_db[side]].into_iter().enumerate() {
            let color = if !meter.available() || db <= -60.0 {
                t.secondary
            } else if db > 0.0 {
                t.danger
            } else if db >= -12.0 {
                t.warning
            } else {
                t.text
            };
            panel = panel.child(
                text(level(db, meter.available()))
                    .font(SMALL_NUMBER)
                    .color(color)
                    .w(column - 2.0)
                    .truncate_fade()
                    .absolute(x, 20.0 + row as f32 * 17.0),
            );
        }
    }
    panel
}

#[cfg(all(test, feature = "workspace-experimental"))]
mod tests {
    use super::*;

    #[test]
    fn independent_rulers_preserve_unity_and_thin_colliding_numbers() {
        for height in [
            118.0, 148.0, 178.0, 181.0, 220.0, 240.0, 358.0, 620.0, 1300.0,
        ] {
            for (width, master) in [
                (104.0, false),
                (128.0, false),
                (156.0, false),
                (138.0, true),
                (200.0, true),
            ] {
                let g = Geometry::routed(width, height, master, routing_budget(height).min(98.0));
                assert!(gain_mark_left(g) - 3.0 - 18.0 >= 6.0);
                assert!(gain_mark_left(g) - 3.0 <= g.fader_x - g.cap_w * 0.5 - 3.0);
                assert!(g.meter_label_x + 18.0 <= width - 6.0);
                assert!(g.meter_label_x >= g.meter_x + g.meter_pair_w() + 4.0);
                assert!(g.meter_x >= g.fader_x + g.cap_w * 0.5 + 5.0);
                for scale in [Scale::Gain, Scale::Level] {
                    let mut labels = Vec::new();
                    for (_, y, label) in scale.ticks(g) {
                        if let Some(label) = label {
                            assert!(labels.iter().all(|prev: &f32| (y - prev).abs() >= 14.0));
                            if labels.is_empty() {
                                assert_eq!(label, "0");
                            }
                            labels.push(y);
                        }
                    }
                    assert!(!labels.is_empty());
                }
            }
        }
        let g = Geometry::new(156.0, 620.0, false);
        let labeled_y = |scale: Scale, label| {
            scale
                .ticks(g)
                .find(|(_, _, text)| *text == Some(label))
                .expect("full scale mark")
                .1
        };
        assert_eq!(labeled_y(Scale::Gain, "-∞"), g.fader_bottom);
        assert_eq!(labeled_y(Scale::Level, "-60"), g.fader_bottom);
        let gain = labeled_y(Scale::Gain, "0") - g.fader_top;
        let level = labeled_y(Scale::Level, "0") - g.fader_top;
        assert!((gain / g.travel() - 0.158605).abs() < 0.0001);
        assert!((level / g.travel() - 1.0 / 11.0).abs() < 0.0001);
    }
}
