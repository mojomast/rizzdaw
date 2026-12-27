//! Static string geometry and accepted keyboard gestures. Neither is a meter.
use super::super::{PITCH_CLASSES, PREVIEW_KEYS, pitch_name};
use super::{Attack, BODY, CAPTION, El, StringsModel, Studio, Tokens, controls, readout, slider};
use rune::{Shape, TextStyle, canvas, el, text};

pub(super) fn excitation(m: &StringsModel) -> String {
    let value = |index: usize| {
        let next = readout(index, m.values[index]);
        if m.values[index] == m.saved[index] {
            next
        } else {
            format!("{} → {next}", readout(index, m.saved[index]))
        }
    };
    format!("Pick {} · Bow {}", value(2), value(4))
}

// Fixed-end schematic at the instant of picking. Height is illustrative.
fn displacement(x: f32, pick: f32) -> f32 {
    (x / pick).min((1. - x) / (1. - pick))
}

fn shape(t: Tokens, m: &StringsModel, attack: Attack, w: f32, h: f32) -> Shape {
    let [_, _, pick, _, pressure, ..] = m.values;
    let plucked = attack == Attack::Pluck;
    let mid = if plucked { (h * 0.62).round() } else { 8. };
    let reach = h - mid - 5.;
    let mut plot = Shape::new().rect([0., mid - 0.5, w, 1.], t.secondary);
    for i in 1..20 {
        let x = w * i as f32 / 20.;
        if i % 5 == 0 {
            plot = plot.rect([x, 4., 1., h - 8.], t.raised);
        }
        plot = plot.rect([x, mid - 3., 1., 6.], t.secondary);
    }
    // Pressure is a setting, independent of the pick position and of note
    // velocity. The band has no minimum fill; zero removes its edge too.
    if pressure > 0. {
        let ink = t.tracks[1];
        plot = plot
            .rect([4., mid, w - 8., reach * pressure], ink.alpha(0.2))
            .rect([4., mid + reach * pressure, w - 8., 2.], ink);
    }
    if m.saved[4] != pressure {
        for i in 0..32 {
            let x = w * i as f32 / 32.;
            plot = plot.rect([x, mid + reach * m.saved[4], w / 64., 1.], t.secondary);
        }
    }
    if plucked {
        let count = (w / 8.).min(128.) as usize;
        for i in 1..count {
            let fraction = i as f32 / count as f32;
            let height = displacement(fraction, pick) * (mid - 8.);
            plot = plot.rect(
                [w * fraction, mid - height, 2., height],
                t.accent.alpha(0.18),
            );
        }
        let pluck = vec![[0., mid], [w * pick, 8.], [w, mid]];
        plot = plot
            .stroke(pluck.clone(), 6., t.accent.alpha(0.12))
            .stroke(pluck, 2., t.accent);
    }
    for x in [4., w - 4.] {
        plot = plot.rounded_rect([x - 3., mid - 8., 6., 16.], 3., t.secondary);
    }
    if m.saved[2] != pick {
        let x = m.saved[2] * w;
        for i in 0..(h / 8.) as usize {
            plot = plot.rect([x - 1., i as f32 * 8., 2., 4.], t.secondary);
        }
    }
    let x = w * pick;
    let ink = if plucked { t.accent } else { t.secondary };
    plot.rect([x - 1., 0., 2., mid], ink.alpha(0.64))
        .rounded_rect([x - 8., 0., 16., 16.], 8., ink.alpha(0.24))
        .rounded_rect([x - 5., 3., 10., 10.], 5., ink)
        .rounded_rect([x - 2., 6., 4., 4.], 2., t.background)
}

// The parameter bank and this legend show manual bases even when lanes
// supply different values. Use the same logarithmic scale for T60.
pub(super) fn damping(t: Tokens, m: &StringsModel, w: f32) -> El {
    let decay = format!("Decay {}", readout(0, m.values[0]));
    let title = if w < 360. { "Filter" } else { "Damping filter" };
    let filter = format!("{title} · {} open", readout(1, m.values[1]));
    let mut legend = el().key("strings-damping").size(w, 16.)
        .role("note")
        .label(format!("Base settings: {decay}, {filter}"))
        .help("Decay is the time to lose 60 dB. Brightness opens the damping filter to preserve high harmonics. Score lanes can override these base settings.");
    for (index, key, caption, start, offset, end) in [
        (0, "strings-decay", decay, 0., 108., w * 0.43 - 12.),
        (1, "strings-filter", filter, w * 0.43, 196., w),
    ] {
        legend = legend.child(
            text(caption)
                .key(key)
                .font(CAPTION)
                .color(t.secondary)
                .absolute(start, 0.),
        );
        let width = end - start - offset;
        if width >= 48. {
            let value = controls::position(index, m.values[index]);
            let saved = controls::position(index, m.saved[index]);
            let mut rail = Shape::new().rect([0., 3., width, 2.], t.stroke);
            if value > 0. {
                rail = rail.rect([0., 2., width * value, 4.], t.tracks[0]);
            }
            if value != saved {
                rail = rail.rect([(width - 2.) * saved, 0., 2., 8.], t.secondary);
            }
            legend = legend.child(
                canvas(rail.view_box(width, 8.))
                    .size(width, 8.)
                    .a11y_hidden()
                    .absolute(start + offset, 4.),
            );
        }
    }
    legend
}

pub(super) const DAMPING_HEIGHT: f32 = 104.;

pub(super) fn diagram(t: Tokens, m: &StringsModel, attack: Attack, w: f32, h: f32) -> El {
    // The endpoints of the physical string lie outside the calibrated
    // 5–95% pick travel. Keep the old full-range inverse drag transform.
    let graph_w = w - 16.;
    let tight = h < 110.;
    let graph_y = if tight { 20. } else { 28. };
    let show_damping = h >= DAMPING_HEIGHT;
    let graph_h = h - graph_y - if show_damping { 22. } else { 4. };
    let compact = w < 480.;
    let caption = if tight || compact { CAPTION } else { BODY };
    let top = if tight { 2. } else { 8. };
    let travel = graph_w * 0.9;
    let x = 8. + graph_w * 0.05;
    let help = format!(
        "Drag or use arrows to move the pick. Shift for fine adjustment. Enter recalls the applied value: {}. The triangle shows pluck position. The band below the string shows bow pressure. Dashed marks show applied settings. Bow attacks skip the pluck.",
        readout(2, m.saved[2])
    );
    let face = el()
        .size(travel, graph_h)
        .label(format!("Pick position · {}", excitation(m)))
        .a11y_value(controls::comparison(m, 2))
        .focus_ring(2., 1., t.accent)
        .hover_border(t.accent)
        .help(help);
    let id = format!("wui-strings-{}-strip", m.key);
    let graphic = canvas(shape(t, m, attack, graph_w, graph_h).view_box(graph_w, graph_h))
        .size(graph_w, graph_h)
        .a11y_hidden();
    let prompt = if attack == Attack::Bow {
        if compact {
            "No pluck"
        } else {
            "Bow attack · No pluck"
        }
    } else if compact {
        "Drag pick"
    } else {
        "Drag pick · Arrows adjust"
    };
    let mut diagram = el()
        .key("strings-instrument")
        .size(w, h)
        .radius(8.)
        .fill(t.background)
        .border(1., t.stroke)
        .child(
            text(format!("Pick {}", readout(2, m.values[2])))
                .key("strings-position")
                .font(caption)
                .color(if attack == Attack::Pluck {
                    t.accent
                } else {
                    t.secondary
                })
                .absolute(12., top),
        )
        .child(
            el().size(w, 16.)
                .center()
                .child(
                    text(prompt)
                        .key("strings-pick-hint")
                        .font(caption)
                        .color(t.secondary),
                )
                .absolute(0., top),
        )
        .child(
            text(format!("Bow {}", readout(4, m.values[4])))
                .key("strings-bow-pressure")
                .font(caption)
                .color(if m.values[4] > 0. {
                    t.tracks[1]
                } else {
                    t.secondary
                })
                .absolute(w - if compact { 104. } else { 116. }, top),
        )
        .child(graphic.absolute(8., graph_y))
        .child(slider(face, m, 2, id, travel, super::Surface::Pick).absolute(x, graph_y));
    if show_damping {
        diagram = diagram.child(damping(t, m, w - 24.).absolute(12., h - 20.));
    }
    diagram
}

/// One preview focus owner for the entire keyboard. The feedback follows
/// accepted typing gestures, including during cold monitor preparation.
pub(super) fn keyboard(s: &Studio, t: Tokens, w: f32, h: f32) -> El {
    let mut bed = el()
        .key("strings-keybed")
        .size(w, h)
        .help("Use Shift+Tab to reach dry preview or click the keyboard, then hold the matching letters. Left/Right bend pitch; Down centers it.")
        .on_press(|_: &mut Studio, tx: &mut rune::Tx| tx.focus("strings-keys", true));
    // Reserve two lines below the black keys. On shallow splits keep all
    // thirteen keys side by side so neither row of labels can be occluded.
    let piano = h >= 64.;
    let sharp_h = (h * 0.52).round();
    let available = if piano { h - sharp_h } else { h };
    let (line, letter_size) = if available >= 44. {
        (19., 18.)
    } else if available >= 34. {
        (16., 15.)
    } else {
        (14., 13.)
    };
    // In the one-row layout reserve space for three-character pitch labels
    // before dividing the remaining space among the eight naturals.
    let sharp_w = (w / 13.).max(24.);
    let natural_w = (w - 5. * sharp_w) / 8.;
    for black in [false, true] {
        for (i, &letter) in PREVIEW_KEYS.iter().enumerate() {
            let class = PITCH_CLASSES[i % 12];
            if class.ends_with('♯') != black {
                continue;
            }
            let pitch = 60 + i as u8;
            let held = crate::typing::held_pitch(s, pitch);
            let natural = [0., 1., 1., 2., 2., 3., 4., 4., 5., 5., 6., 6., 7.][i];
            let (x, width, height) = if piano {
                let slot = w / 8.;
                let edge = (natural * slot).round();
                if black {
                    let width = (0.6 * slot).round().max(24.);
                    (edge - width * 0.5, width, sharp_h)
                } else {
                    (edge, ((natural + 1.) * slot).round() - edge, h)
                }
            } else {
                let left = natural * natural_w + (i as f32 - natural) * sharp_w;
                let right = left + if black { sharp_w } else { natural_w };
                (left.round(), right.round() - left.round(), h)
            };
            let (face, ink) =
                crate::forge::keybed::face::colors(t.panel, t.accent, black, held, false);
            let free = if piano && !black { available } else { height };
            let top = (height - free * 0.5 - line).round();
            let note_size = if width < 28. {
                11.
            } else if width < 34. || line < 16. {
                12.
            } else {
                14.
            };
            let binding = text(char::from(letter).to_string())
                .key(format!("strings-letter-{pitch}"))
                .font(TextStyle::new(letter_size, 700.).lh(line))
                .color(ink);
            let pitch_label = text(pitch_name(pitch))
                .key(format!("strings-pitch-{pitch}"))
                .font(TextStyle::new(note_size, 550.).lh(line))
                .color(ink);
            let centered = |label: El, y| {
                el().size(width - 2., line)
                    .center()
                    .child(label)
                    .absolute(0., y)
            };
            bed = bed.child(
                el().key(format!("strings-key-{pitch}"))
                    .size(width - 2., height)
                    .radius(4.)
                    .fill(face)
                    .border(
                        if held { 2. } else { 1. },
                        if held { t.text } else { t.stroke },
                    )
                    .a11y_hidden()
                    .child(centered(binding, top))
                    .child(centered(pitch_label, top + line))
                    .absolute(x + 1., 0.),
            );
        }
    }
    bed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pluck_schematic_is_pinned_and_peaks_at_the_draft_position() {
        for pick in [0.05, 0.22, 0.5, 0.95] {
            assert!((displacement(pick, pick) - 1.).abs() < 1e-5);
            assert_eq!(displacement(0., pick), 0.);
            assert_eq!(displacement(1., pick), 0.);
            assert!((displacement(pick * 0.5, pick) - 0.5).abs() < 1e-5);
        }
    }
}
