//! Mixer graduations. Gain and measured level have different
//! origins and tapers. Space each ruler in *screen* coordinates, keeping
//! unity/full-scale first when the bottom panel leaves little travel.
use super::*;

const SCALE: TextStyle = TextStyle::new(11.0, 650.0).mono().lh(14.0);
const SCALE_ADVANCE: f32 = 6.7;
const MARKS: [(f32, &str); 25] = [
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
    (-2.0, "-2"),
    (2.0, "+2"),
    (-4.0, "-4"),
    (4.0, "+4"),
    (-5.0, "-5"),
    (5.0, "+5"),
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
        let spacing = if travel < 160. { 6. } else { 4. };
        MARKS
            .into_iter()
            .enumerate()
            .filter_map(move |(i, (db, label))| {
                let y = match self {
                    Self::Gain => fader_y(db, g.fader_top, travel),
                    Self::Level if db.is_finite() => meter_y(db, g.fader_top, travel),
                    Self::Level => return None,
                };
                if marks[..i].iter().any(|prev| (y - prev).abs() < spacing) {
                    return None;
                }
                marks[i] = y;
                // Fill out single-dB ticks near unity on tall rails without
                // giving each tick the visual weight of a numbered landmark.
                let major = i < 9 || (i < 12 && travel >= 200.) || (i < 19 && travel >= 480.);
                let show = major
                    && travel >= 16.0
                    && labels[..i].iter().all(|prev| (y - prev).abs() >= 15.0);
                if show {
                    labels[i] = y;
                }
                Some((db, y, show.then_some(label)))
            })
    }
}

fn level_ink(db: f32, available: bool, t: Tokens) -> Option<Color> {
    // A ruler stays readable when the driver is silent. Reserve amber for
    // a measured signal's ceiling; don't light the wells on an empty drain.
    if !available {
        return matches!(db, 0. | -12. | -24. | -60.).then_some(t.secondary);
    }
    Some(if db == 0. { t.warning } else { t.secondary })
}

fn gain_mark_left(g: Geometry) -> f32 {
    // On a narrow strip shorten the tick, not the three-character label.
    (g.fader_x - 19.0_f32.max(g.cap_w * 0.5)).max(27.)
}

/// Short strips put the two existing footer actions alongside each other.
/// Fit once, before painting or binding the rail. Channel and master must
/// have identical travel regardless of width, peak availability or focus.
pub(super) struct Footer {
    pub gain: [f32; 4],
    pub peak_x: f32,
    pub peak_w: f32,
    paired: bool,
}

pub(super) fn footer(mut g: Geometry, height: f32) -> (Geometry, Footer) {
    let paired = WORKSPACE && g.sections.peak_visible && height < 520.;
    let (x, gain_w, peak_x, peak_w) = if paired {
        // Match the existing single-row footer inset. Do not change the
        // routing budget: resizing must not unexpectedly unmount a send.
        g.sections.bottom_h = 42.;
        g.sections.readout_y = height - 34.;
        g.sections.peak_y = g.sections.readout_y;
        g.fader_bottom = height - g.sections.bottom_h - FADER_FOOT;
        let inset = if g.width < 128. { 4. } else { 6. };
        let room = g.width - inset * 2. - 4.;
        // The channel hold shows both sides from 152 pt onward. Reserve
        // that column even when the current frame has no usable readings.
        let peak_w = if g.width >= 152. {
            82.
        } else {
            (room - 54.).clamp(38., 50.)
        };
        let gain_w = room - peak_w;
        (inset, gain_w, inset + gain_w + 4., peak_w)
    } else {
        let width = (g.width - 16.).max(54.);
        (8., width, 8., width)
    };
    let gain = [x, g.sections.readout_y, gain_w, 25.];
    (
        g,
        Footer {
            gain,
            peak_x,
            peak_w,
            paired,
        },
    )
}

pub(super) fn value_font(pan: bool, width: f32, readout: &str) -> TextStyle {
    if pan {
        if width < 52. && readout.len() > 5 {
            SMALL_NUMBER
        } else {
            STRIP_VALUE
        }
    } else if width < 64. {
        TextStyle::new(9.0, 650.).mono().lh(14.)
    } else if width < 80. {
        SMALL_NUMBER
    } else {
        STRIP_VALUE
    }
}

impl Footer {
    /// The two labels stay in the same button, with the same status/value
    /// keys and the same stereo latch as the full-height console.
    pub fn peak_caption(
        &self,
        key: &str,
        status: &'static str,
        value: String,
        stereo: bool,
        meter: Meter,
        t: Tokens,
    ) -> El {
        let status_font = if self.paired {
            TextStyle::new(if self.peak_w < 50. { 9. } else { 10. }, 600.).lh(11.)
        } else {
            STRIP_META
        };
        let value_font = if self.paired {
            TextStyle::new(if stereo { 10. } else { 11. }, 600.)
                .mono()
                .lh(13.)
        } else if self.peak_w < 104. || (stereo && self.peak_w < 176.) {
            SMALL_NUMBER
        } else {
            NUMBER
        };
        let status = text(status)
            .key(format!("mix-peak-status-{key}"))
            .font(status_font)
            .color(if meter.clipped() {
                t.danger
            } else {
                t.secondary
            });
        let [left, right] = meter.hold_db();
        let ink = if meter.clipped() {
            t.danger
        } else if !meter.available() {
            t.secondary
        } else if left.max(right) >= -6. {
            t.warning
        } else {
            t.text
        };
        let value = text(value)
            .key(format!("mix-peak-value-{key}"))
            .font(value_font)
            .color(ink);
        if self.paired {
            let line = |caption, y, h| {
                el().size(self.peak_w, h)
                    .absolute(0., y)
                    .center()
                    .child(caption)
            };
            el().size(self.peak_w, 24.)
                .child(line(status, 0., 11.))
                .child(line(value, 11., 13.))
        } else {
            row().center().gap(4.).child(status).child(value)
        }
    }
}

pub(super) fn rulers(
    mut shape: Shape,
    g: Geometry,
    height: f32,
    available: bool,
    t: Tokens,
) -> (Shape, El) {
    let mut overlay = el().absolute(0.0, 0.0).size(g.width, height).a11y_hidden();
    let right = g.fader_x - 7.0;
    for (db, y, label) in Scale::Gain.ticks(g) {
        let unity = db == 0.0;
        let left = if label.is_some() || unity {
            gain_mark_left(g)
        } else {
            right - 4.0
        };
        let landmark = matches!(db, 6. | -6. | -12. | -24.) || db == f32::NEG_INFINITY;
        let color = if unity {
            t.accent
        } else if landmark {
            t.text
        } else {
            t.secondary
        };
        if unity {
            if label.is_some() {
                shape = shape.rounded_rect([left - 18., y - 7., 16., 14.], 3., t.accent);
            }
            // A fixed pointer remains visible when the grip covers the tick.
            shape = shape.fill(
                [[left - 3., y - 4.], [left + 2., y], [left - 3., y + 4.]],
                t.accent,
            );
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
            if unity || label.is_some() {
                color
            } else {
                t.secondary.alpha(0.60)
            },
        );
        if let Some(label) = label {
            let x = if unity {
                left - 10. - SCALE_ADVANCE * 0.5
            } else {
                left - 3. - label.chars().count() as f32 * SCALE_ADVANCE
            };
            let ink = if unity { t.background } else { color };
            overlay = overlay.child(text(label).font(SCALE).color(ink).absolute(x, y - 7.0));
        }
    }
    for (db, y, label) in Scale::Level.ticks(g) {
        let Some(color) = level_ink(db, available, t) else {
            continue;
        };
        if let Some(label) = label {
            overlay = overlay.child(
                text(label)
                    .font(SCALE)
                    .color(color)
                    .absolute(g.meter_label_x, y - 7.0),
            );
        }
        // The narrow strip has only five points between grip and meter.
        // Leave that gap clear so level ticks cannot look like gain marks.
        if g.meter_x - (g.fader_x + g.cap_w * 0.5) >= 8. {
            shape = shape.line(
                [g.meter_x - 6.0, y],
                [g.meter_x - 2.0, y],
                1.0,
                LineCap::Butt,
                if label.is_some() {
                    color
                } else {
                    color.alpha(0.60)
                },
            );
        }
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

pub(super) fn held_level(db: f32) -> String {
    if !db.is_finite() {
        "n/a".into()
    } else if db <= -60.0 {
        "≤−60".into()
    } else {
        format!("{db:+.1}")
    }
}

pub(super) fn clip_label(hold: [f32; 2]) -> &'static str {
    match hold.map(|db| db > 0.) {
        [true, false] => "CLIP L",
        [false, true] => "CLIP R",
        [true, true] => "CLIP LR",
        _ => "CLIP",
    }
}

/// Shared surface for the two selected-channel actions. Keep the outline
/// subdued at rest; the strip name and active controls carry the accent.
#[cfg(feature = "workspace-experimental")]
pub(super) fn action_surface(key: &'static str, width: f32, t: Tokens) -> El {
    el().key(key)
        .role("button")
        .size(width, 32.)
        .radius(4.)
        .fill(t.panel)
        .border(HAIRLINE, t.stroke)
        .hover_fill(t.accent.alpha(0.12))
        .hover_border(t.accent)
}

/// Only the pinned output gets a numeric stereo bridge. Use held peaks for
/// the first line so transients and asymmetric clipping remain inspectable.
pub(super) fn bridge(meter: Meter, width: f32, t: Tokens) -> El {
    let mut panel = el()
        .key("mix-master-bridge")
        .size(width, 56.0)
        .radius(4.0)
        .fill(t.background);
    if !meter.available() {
        return panel.center().child(
            text("No meter data")
                .key("mix-master-meter-empty")
                .font(CAPTION)
                .color(t.secondary),
        );
    }
    panel = panel
        .role("group")
        .label("Stereo peak hold and RMS in dBFS");
    let column = (width - 40.0) * 0.5;
    for (i, label) in ["dBFS", "Hold", "RMS"].into_iter().enumerate() {
        panel = panel.child(
            text(label)
                .font(STRIP_META)
                .color(t.secondary)
                .absolute(6.0, 4.0 + i as f32 * 17.0),
        );
    }
    let hold = meter.hold_db();
    for (side, label) in ["L", "R"].into_iter().enumerate() {
        let x = 38.0 + side as f32 * column;
        panel = panel.child(
            text(label)
                .font(STRIP_META)
                .color(t.secondary)
                .absolute(x, 4.0),
        );
        for (row, db) in [hold[side], meter.rms_db[side]].into_iter().enumerate() {
            let color = if db <= -60.0 {
                t.secondary
            } else if db > 0.0 {
                t.danger
            } else if db >= -12.0 {
                t.warning
            } else {
                t.text
            };
            panel = panel.child(
                text(held_level(db))
                    .key(format!("mix-master-{}-{label}", ["hold", "rms"][row]))
                    .font(if column >= 48. { NUMBER } else { SMALL_NUMBER })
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
    fn ux11_compact_gain_landmarks_and_stereo_lanes_clear_the_grip() {
        for (width, master, min_lane) in [
            (104., false, 6.),
            (138., true, 11.),
            (128., false, 10.),
            (140., false, 18.),
            (172., true, 17.),
            (204., false, 18.),
            (264., false, 22.),
        ] {
            let (g, footer) = footer(Geometry::routed(width, 383., master, 60.), 383.);
            assert_eq!(g.travel(), 128.);
            assert!(footer.gain[2] >= 54. && footer.peak_w >= 38.);
            assert!(footer.gain[0] + footer.gain[2] + 4. <= footer.peak_x);
            assert!(footer.peak_x + footer.peak_w <= width - 4.);
            assert_eq!(footer.gain[1], g.sections.peak_y);
            assert!(g.fader_bottom + 14. <= footer.gain[1]);
            assert!(g.meter_w >= min_lane);
            assert!(g.meter_x - 2. > g.fader_x + g.cap_w * 0.5);
            assert!(g.fader_hit_width() >= g.cap_w + 8.);
            assert!(g.fader_x + g.fader_hit_width() * 0.5 < g.meter_x);
            let left = gain_mark_left(g) - 3. - 3. * SCALE_ADVANCE;
            let right = width - g.meter_label_x - 3. * SCALE_ADVANCE;
            assert!(left >= 3. && right >= 3.);
            assert!((left - right).abs() <= 1., "{width}: {left} vs {right}");
            let mut marks = Vec::new();
            let mut labels = Vec::new();
            for (_, y, label) in Scale::Gain.ticks(g) {
                assert!(marks.iter().all(|prev: &f32| (prev - y).abs() >= 6.));
                marks.push(y);
                labels.extend(label);
            }
            for landmark in ["+6", "0", "-12", "-24", "-60", "-∞"] {
                assert!(labels.contains(&landmark), "{width}: {labels:?}");
            }
        }
    }

    #[test]
    fn short_footers_keep_both_controls_and_leave_tall_and_minimal_docks_alone() {
        for height in [118., 178., 181., 240., 383., 519., 520., 677.] {
            let routing = routing_budget(height).min(84.);
            let mut rail = None;
            for width in [104., 128., 138., 140., 152., 172., 204.] {
                let g = Geometry::routed(width, height, width == 138. || width == 172., routing);
                let (fitted, controls) = footer(g, height);
                let bounds = (fitted.fader_top, fitted.fader_bottom);
                assert_eq!(*rail.get_or_insert(bounds), bounds);
                assert_eq!(fitted.fader_top, g.fader_top);
                assert_eq!(fitted.sections.peak_visible, g.sections.peak_visible);
                if (181.0..520.).contains(&height) {
                    assert_eq!(fitted.travel(), g.travel() + 26.);
                    assert!(controls.peak_x + controls.peak_w <= width - 4.);
                    assert!(controls.gain[1] + controls.gain[3] <= height);
                    assert!(controls.gain[0] + controls.gain[2] + 4. <= controls.peak_x);
                    if width >= 152. {
                        assert!(controls.peak_w >= 82.);
                    }
                } else {
                    assert_eq!(fitted.travel(), g.travel());
                    assert_eq!(controls.gain[1], g.sections.readout_y);
                    assert_eq!(controls.peak_x, 8.);
                }
            }
        }
    }

    #[test]
    fn missing_meter_retains_neutral_reference_marks_without_a_warning() {
        let g = Geometry::routed(140., 383., false, 60.);
        for direction in [
            Direction::Precision,
            Direction::Technical,
            Direction::Instrument,
        ] {
            let t = direction.tokens();
            let mut marks = Vec::new();
            for (db, _, label) in Scale::Level.ticks(g) {
                if let Some(ink) = level_ink(db, false, t) {
                    assert_eq!(ink, t.secondary);
                    marks.extend(label);
                }
            }
            for reference in ["0", "-12", "-24", "-60"] {
                assert!(marks.contains(&reference));
            }
            assert_eq!(level_ink(0., true, t), Some(t.warning));
        }
    }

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
                assert!(gain_mark_left(g) - 3.0 - 3. * SCALE_ADVANCE >= 3.0);
                assert!(gain_mark_left(g) - 3.0 <= g.fader_x - g.cap_w * 0.5 - 3.0);
                assert!(g.meter_label_x + 3. * SCALE_ADVANCE <= width - 3.0);
                assert!(g.meter_label_x >= g.meter_x + g.meter_pair_w() + 4.0);
                assert!(g.meter_x >= g.fader_x + g.cap_w * 0.5 + 5.0);
                for scale in [Scale::Gain, Scale::Level] {
                    let mut labels = Vec::new();
                    for (_, y, label) in scale.ticks(g) {
                        if let Some(label) = label {
                            assert!(labels.iter().all(|prev: &f32| (y - prev).abs() >= 15.0));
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
