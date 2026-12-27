//! Manual bases stay editable when a score lane supplies a separate value.
use super::{BODY, CAPTION, El, StringsModel, Studio, Surface, Tokens, hints, slider, strip, ui};
use rune::{Shape, canvas, el, text};

pub(super) fn value_at(index: usize, fraction: f32) -> f32 {
    let (_, _, min, max, ..) = strip::STRING_PARAMS[index];
    let x = fraction.clamp(0., 1.);
    if index == 0 {
        min * (max / min).powf(x)
    } else {
        min + (max - min) * x
    }
}

pub(super) fn position(index: usize, value: f32) -> f32 {
    let (_, _, min, max, ..) = strip::STRING_PARAMS[index];
    if index == 0 {
        (value / min).ln() / (max / min).ln()
    } else {
        (value - min) / (max - min)
    }
}

pub(super) fn units(index: usize) -> (f32, &'static str) {
    if hints::load().is_none() {
        return (1., "");
    }
    match index {
        0 => (1., "s"),
        6 => (1., "x"),
        _ => (100., "%"),
    }
}

pub(in super::super) fn readout(index: usize, value: f32) -> String {
    let (factor, unit) = units(index);
    if unit == "%" && value > 0. && value * factor < 0.001 {
        return "<0.001 %".into();
    }
    let number = format!("{:.3}", value * factor);
    let number = number.trim_end_matches('0').trim_end_matches('.');
    format!("{number} {unit}")
}

pub(super) fn comparison(m: &StringsModel, index: usize) -> String {
    let current = readout(index, m.values[index]);
    if m.saved[index] == m.values[index] {
        current
    } else {
        format!(
            "Draft {current}, applied {}",
            readout(index, m.saved[index])
        )
    }
}

fn rail(t: Tokens, m: &StringsModel, index: usize, w: f32) -> El {
    let saved = position(index, m.saved[index]);
    let value = position(index, m.values[index]);
    let ink = if index == 4 { t.tracks[1] } else { t.accent };
    let x = 4. + (w - 8.) * value;
    let mut shape = Shape::new()
        .rounded_rect([0., 2., w, 4.], 2., t.stroke)
        .rounded_rect([0., 2., x, 4.], 2., ink.alpha(0.7));
    if m.saved[index] != m.values[index] {
        shape = shape.rect([3. + (w - 8.) * saved, 0., 2., 8.], t.secondary);
    }
    shape = shape.rounded_rect([x - 4., 0., 8., 8.], 4., ink);
    canvas(shape.view_box(w, 8.)).size(w, 8.).a11y_hidden()
}

fn control(t: Tokens, m: &StringsModel, index: usize, w: f32, h: f32) -> El {
    let (key, fallback, ..) = strip::STRING_PARAMS[index];
    let id = format!("wui-strings-{}-param-{key}", m.key);
    let hint = hints::load().map(|h| &h.params[index]);
    let label = hint.map_or(fallback, |h| h.label.as_str());
    let description = if index == 4 {
        "At zero, Bow attacks are silent."
    } else {
        hint.map_or("Raw value.", |h| h.help.as_str())
    };
    let changed = m.values[index] != m.saved[index];
    let value = readout(index, m.values[index]);
    let saved = readout(index, m.saved[index]);
    // Preserve both focus targets: relative editing on the caption and
    // absolute positioning on the pressure rail.
    let split = index == 4;
    // On a short row the rail sits beside the readout. Use the same bounds
    // for painting and the press test, so a label click only focuses.
    let inline = h < 28.;
    let font = if inline { CAPTION } else { BODY };
    let (rx, ry, rw, rh) = if inline {
        (168., 0., w - 172., h)
    } else {
        let rh = if split { (h * 0.4).clamp(12., 24.) } else { 8. };
        (8., h - rh, w - 16., rh)
    };
    let value_w = if split && inline { rx - 4. } else { w };
    let value_h = if split && !inline { ry } else { h };
    let top = if inline {
        (h - 16.) * 0.5
    } else if value_h < 20. {
        0.
    } else {
        4.
    };
    let mut face = el()
        .size(value_w, value_h)
        .radius(4.)
        .hover_border(t.accent)
        .focus_ring(2., 1., t.accent)
        .label(format!("Strings {label}"))
        .a11y_value(comparison(m, index))
        .help(format!(
            "{description} Drag or use arrows. Shift for fine steps. Enter or double-click recalls the applied value: {saved}. Delete resets. Home/End: limits. Escape cancels a drag."
        ))
        .child(
            text(format!("{}", index + 1))
                .font(font)
                .color(t.secondary)
                .absolute(if inline { 4. } else { 8. }, top)
                .a11y_hidden(),
        )
        .child(
            text(label.to_owned())
                .font(font)
                .color(t.text)
                .absolute(if inline { 18. } else { 24. }, top),
        )
        .child(
            text(value)
                .font(font)
                .color(if changed { t.warning } else { t.text })
                .absolute(if inline { 108. } else { w - 72. }, top),
        );
    if !split {
        face = face.child(rail(t, m, index, rw).absolute(rx, ry + (rh - 8.) * 0.5));
    }
    if h >= 48. && value_h >= 36. {
        let detail = if changed {
            format!("Applied {saved}")
        } else {
            [
                "Time to decay by 60 dB",
                "Higher means less damping",
                "Where the string is plucked",
                "Add a metallic edge",
                "Zero silences bowed notes",
                "Spread the pickups",
                "Output multiplier",
            ][index]
                .to_owned()
        };
        face = face.child(
            text(detail)
                .font(BODY)
                .color(t.secondary)
                .w(w - 32.)
                .truncate_fade()
                .absolute(24., 20.),
        );
    }
    let face = slider(
        face,
        m,
        index,
        id,
        value_w,
        Surface::Parameter { rail: [rx, ry, rw] },
    );
    let mut item = el()
        .size(w, h)
        .radius(4.)
        .fill(if changed {
            t.accent.alpha(0.1)
        } else {
            t.raised
        })
        .child(face.absolute(0., 0.));
    if split {
        item = item.child(pressure(t, m, rw, rh).absolute(rx, ry));
    }
    item
}

pub(super) fn bank(t: Tokens, m: &StringsModel, editor: &ui::Editor, w: f32, h: f32) -> El {
    let mut bank = el().key(format!("wui-strings-{}-params", m.key)).size(w, h);
    let lanes: Vec<_> = [0, 1]
        .into_iter()
        .filter_map(|index| {
            let (key, name, ..) = strip::STRING_PARAMS[index];
            let value = editor.lanes.get(key)?.supplied_value?;
            Some(format!("{name} {}", readout(index, value)))
        })
        .collect();
    let headers = h >= 228.;
    let heading = if h >= 384. { 28. } else { 20. };
    let reserved = if headers {
        3. * heading
    } else if lanes.is_empty() {
        0.
    } else {
        heading
    };
    let stride = if h < 284. {
        ((h - reserved) / 7.).floor()
    } else {
        ((h - reserved) / 28.).floor() * 4.
    };
    let gap = if stride < 32. { 2. } else { 4. };
    let mut y = 0.;
    for (name, params) in [
        ("Touch", &[2, 4][..]),
        ("Tone", &[0, 1, 3][..]),
        ("Output", &[5, 6][..]),
    ] {
        let show_lanes = name == "Tone" && !lanes.is_empty();
        let header = if headers || show_lanes { heading } else { 0. };
        let height = header + params.len() as f32 * stride;
        let mut group = el()
            .key(format!("strings-group-{name}"))
            .role("group")
            .label(name)
            .size(w, height);
        if header > 0. {
            group = group.child(
                text(name)
                    .font(BODY)
                    .color(t.accent)
                    .absolute(4., header - 20.),
            );
            if show_lanes {
                let summary = format!("Lane · {}", lanes.join(" · "));
                group = group.child(
                    text(summary.clone())
                        .key("strings-lanes")
                        .font(BODY)
                        .color(t.warning)
                        .help(summary.clone())
                        .label(summary)
                        .w(w - 52.)
                        .truncate_fade()
                        .absolute(48., header - 20.),
                );
            }
        }
        for (row, &index) in params.iter().enumerate() {
            group = group.child(
                control(t, m, index, w, stride - gap).absolute(0., header + stride * row as f32),
            );
        }
        bank = bank.child(group.absolute(0., y));
        y += height;
    }
    bank
}

fn pressure(t: Tokens, m: &StringsModel, w: f32, h: f32) -> El {
    let face = el()
        .size(w, h)
        .radius(4.)
        .hover_border(t.tracks[1])
        .focus_ring(2., -2., t.tracks[1])
        .label("Bow pressure")
        .a11y_value(comparison(m, 4))
        .help(format!("Bow pressure, 0–100 %. Bow attacks are silent at zero. Drag or use arrows; hold Shift for fine control. Escape cancels a drag. Home/End: limits. Enter recalls applied pressure: {}. Delete resets.", readout(4, m.saved[4])))
        .child(rail(t, m, 4, w).absolute(0., (h - 8.) * 0.5));
    slider(face, m, 4, "strings-pressure".into(), w, Surface::Pressure)
}

pub(super) fn presets(t: Tokens, m: &StringsModel, open: bool, w: f32) -> El {
    let key = format!("wui-strings-{}", m.key);
    let revision = m.revision;
    let strings = m.key.clone();
    let caption = if open { "Close" } else { "Presets" };
    el().key(format!("{key}-preset-row"))
        .size(w, 28.)
        .child(
            text(m.preset.as_deref().unwrap_or("Custom").to_owned())
                .key("strings-preset-name")
                .w(w - 84.)
                .truncate_fade()
                .font(super::SECTION)
                .color(t.text)
                .absolute(4., 4.),
        )
        .child(
            el().key(format!("{key}-presets"))
                .role("button")
                .label(format!("{caption} · factory presets"))
                .focusable(true)
                .press_on_return()
                .focus_ring(2., 1., t.accent)
                .size(76., 28.)
                .center()
                .radius(4.)
                .fill(t.raised)
                .border(1., if open { t.accent } else { t.stroke })
                .hover_border(t.accent)
                .on_press(move |s: &mut Studio| {
                    if super::current(s).is_some_and(|(m, ..)| m.revision == revision) {
                        strip::dispatch_strings(
                            s,
                            strip::StringsAction::RequestPresets {
                                strings: strings.clone(),
                            },
                        );
                    }
                })
                .child(text(caption).font(BODY).color(t.text))
                .absolute(w - 76., 0.),
        )
}

pub(super) fn browser(t: Tokens, panel: &ui::State, m: &StringsModel, w: f32, h: f32) -> El {
    let start = if h >= 180. { 20. } else { 0. };
    let mut list = el()
        .key("strings-browser")
        .role("group")
        .label("Factory presets")
        .size(w, h);
    if start > 0. {
        list = list.child(text("Factory presets").font(BODY).color(t.accent));
    }
    for (i, p) in panel.presets.iter().enumerate() {
        let mut choice = super::button(
            t,
            &format!("strings-preset-{i}"),
            &p.name,
            w,
            m.revision,
            ui::Action::SelectPreset(i),
            true,
        );
        if p.values == m.values {
            choice = choice.border(1., t.accent);
        }
        list = list.child(choice.absolute(0., start + 32. * i as f32));
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_units_keep_fine_steps_and_distinguish_positive_pressure_from_zero() {
        assert_eq!(readout(4, 0.), "0 %");
        assert_eq!(readout(4, 0.000_001), "<0.001 %");
        assert_eq!(readout(4, 0.011), "1.1 %");
        assert_eq!(readout(2, 0.725), "72.5 %");
        assert_eq!(readout(1, 1.), "100 %");
        assert_eq!(readout(0, 0.05), "0.05 s");
        assert_eq!(readout(6, 1.2), "1.2 x");
    }

    #[test]
    fn positions_follow_factory_ranges_and_log_decay() {
        assert!((value_at(0, 0.5) - 1.).abs() < 1e-6);
        assert!((value_at(2, 0.75) - 0.725).abs() < 1e-6);
        assert_eq!(value_at(4, 0.25), 0.25);
        for i in 0..7 {
            for x in [0., 0.25, 0.5, 0.75, 1.] {
                assert!((position(i, value_at(i, x)) - x).abs() < 1e-5);
            }
        }
    }
}
