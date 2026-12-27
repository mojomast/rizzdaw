//! Static schematic of the draft's base settings. The string has a fixed
//! drawing height; neither displacement nor audio samples are measured here.

use super::descriptor::{PARAMS, position};
use rizzdaw_rune::design::{CAPTION, LABEL, NUMBER, Tokens};
use rune::tok::space::{S1, S2, S3};
use rune::{El, LineCap, Shape, canvas, col, row, spacer, text};

const WIDTH: f32 = 640.0;
const HEIGHT: f32 = 72.0;
const END: f32 = 8.0;

// pickPosition is already a fraction of the whole string. Normalizing to
// the slider's travel would incorrectly put 0.05 and 0.95 on the supports.
fn along_string(fraction: f32) -> f32 {
    END + (WIDTH - 2.0 * END) * fraction
}

fn drawing(pick: f32, brightness: f32, t: Tokens) -> Shape {
    let x = along_string(pick);
    let left = [END, 52.0];
    let right = [WIDTH - END, 52.0];
    let mut shape = Shape::new();
    for tick in 0..=20 {
        let at = along_string(tick as f32 / 20.0);
        let major = tick % 5 == 0;
        if major {
            shape = shape.rect([at, 4.0, 1.0, 52.0], t.stroke.alpha(0.45));
        }
        shape = shape.rect(
            [at, 60.0, 1.0, if major { 8.0 } else { 4.0 }],
            if major { t.secondary } else { t.stroke },
        );
    }
    // A fan of fine lines shades the space between the resting string and
    // the pick. Brightness controls the tint, never the geometry.
    let tint = t.accent.alpha(0.05 + 0.18 * brightness);
    for step in 1..=9 {
        let tip = [x, 52.0 - step as f32 * 4.0];
        shape = shape.segment(left, tip, 1.0, LineCap::Butt, tint);
        shape = shape.segment(tip, right, 1.0, LineCap::Butt, tint);
    }
    shape = shape
        .segment(left, right, 1.0, LineCap::Butt, t.secondary)
        .segment(left, [x, 12.0], 2.0, LineCap::Round, t.accent)
        .segment([x, 12.0], right, 2.0, LineCap::Round, t.accent)
        .rect([x - 0.75, 12.0, 1.5, 56.0], t.accent)
        .rounded_rect([x - 10.0, 2.0, 20.0, 20.0], 10.0, t.accent.alpha(0.18))
        .rounded_rect([x - 5.0, 7.0, 10.0, 10.0], 5.0, t.accent)
        .rounded_rect([x - 2.0, 10.0, 4.0, 4.0], 2.0, t.background);
    for at in [left[0], right[0]] {
        shape = shape
            .rounded_rect([at - 5.0, 36.0, 10.0, 24.0], 3.0, t.stroke)
            .rect([at - 1.0, 40.0, 2.0, 16.0], t.text);
    }
    shape.view_box(WIDTH, HEIGHT)
}

pub(super) fn view(draft: &[f32; 7], t: Tokens) -> Option<El> {
    map(draft, t, false)
}

pub(super) fn condensed(draft: &[f32; 7], t: Tokens) -> Option<El> {
    map(draft, t, true)
}

fn map(draft: &[f32; 7], t: Tokens, condensed: bool) -> Option<El> {
    let setting = |key| {
        let slot = position(key)?;
        let param = &PARAMS[slot];
        let value = draft[slot];
        param
            .in_range(value)
            .then(|| (value, param.readout(value), param.max))
    };
    let (pick, location, _) = setting("pickPosition")?;
    let (brightness, tone, _) = setting("brightness")?;
    let (decay, duration, max) = setting("decay")?;
    let span = WIDTH * decay / max;
    let mut ruler = Shape::new()
        .rect([0.0, 5.0, WIDTH, 2.0], t.stroke)
        .rect([0.0, 5.0, span, 2.0], t.accent);
    for second in 1..max as usize {
        let height = if second % 5 == 0 { 12.0 } else { 6.0 };
        let at = WIDTH * second as f32 / max;
        ruler = ruler.rect([at, (12.0 - height) / 2.0, 1.0, height], t.secondary);
    }
    ruler = ruler.rect([(span - 1.0).min(WIDTH - 2.0), 0.0, 2.0, 12.0], t.accent);

    let label =
        format!("Base settings: pick position {location}, brightness {tone}, decay {duration}");
    let title = row()
        .center_y()
        .gap(S2)
        .child(text("Pick position").font(LABEL).color(t.text))
        .child(text(location).font(NUMBER).color(t.accent))
        .child(spacer())
        .child(text("Base settings").font(CAPTION).color(t.secondary));
    let diagram = canvas(drawing(pick, brightness, t))
        .key("manifold-string-diagram")
        .fill(t.background)
        .radius(4.0)
        .a11y_hidden();
    let scale = row()
        .center_y()
        .gap(S2)
        .child(text("Decay").font(CAPTION).color(t.secondary))
        .child(text(duration).font(NUMBER).color(t.accent))
        .child(
            canvas(ruler.view_box(WIDTH, 12.0))
                .key("manifold-decay-ruler")
                .grow(1.0)
                .h(S3)
                .a11y_hidden(),
        )
        .child(text(format!("{max} s")).font(CAPTION).color(t.secondary));
    let map = if condensed {
        row()
            .center_y()
            .gap(S3)
            .py(S1)
            .child(diagram.grow(1.0).h(40.0))
            .child(col().gap(S1).w(268.0).child(title).child(scale))
    } else {
        col()
            .gap(S1)
            .py(S2)
            .child(title)
            .child(diagram.w_full().h(HEIGHT))
            .child(scale)
    };
    Some(
        map.key("manifold-string-map")
            .role("group")
            .label(label)
            .help("The marker shows where the pick meets the string. Brightness tints the string. The lower scale shows decay in seconds.")
            .px(S3)
            .fill(t.panel)
            .border(1.0, t.stroke)
            .radius(8.0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rizzdaw_rune::design::Direction;

    #[test]
    fn pick_extremes_remain_inside_the_string() {
        assert!((along_string(0.05) - 39.2).abs() < 0.001);
        assert_eq!(along_string(0.5), 320.0);
        assert!((along_string(0.95) - 600.8).abs() < 0.001);
    }

    #[test]
    fn invalid_settings_never_generate_a_diagram() {
        let t = Direction::Precision.tokens();
        let draft = PARAMS.map(|p| p.default);
        assert!(view(&draft, t).is_some());
        for key in ["pickPosition", "brightness", "decay"] {
            let mut invalid = draft;
            invalid[position(key).unwrap()] = f32::NAN;
            assert!(view(&invalid, t).is_none());
        }
    }
}
