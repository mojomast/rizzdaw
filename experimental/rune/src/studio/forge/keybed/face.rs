//! Shared piano key artwork. The caller supplies its own pitch mapping,
//! accessible name, geometry, and input handlers. A pointer-only preview
//! must leave `typing` empty.
use crate::Palette;
use rune::{Color, El, col, el};

pub(crate) struct Face<'a> {
    pub black: bool,
    pub held: bool,
    pub sustained: bool,
    pub note: &'a str,
    pub typing: Option<&'a str>,
}

fn ink(fill: Color) -> Color {
    // Rune uses linear-light luminance. Pick the higher contrast ink even
    // when the musician has changed accent or switched to a light theme.
    if fill.luminance() > 0.179 {
        Color::BLACK
    } else {
        Color::WHITE
    }
}

pub(crate) fn colors(
    panel: Color,
    accent: Color,
    black: bool,
    held: bool,
    sustained: bool,
) -> (Color, Color) {
    let fill = if held {
        accent
    } else if sustained {
        accent.mix(panel, 0.5)
    } else if black {
        Color::BLACK.mix(panel, 0.12)
    } else {
        Color::WHITE.mix(panel, 0.18)
    };
    (fill, ink(fill))
}

impl Face<'_> {
    pub(crate) fn paint(&self, p: &Palette, id: &str, width: f32, height: f32) -> El {
        let u = p.scale;
        let (fill, ink) = colors(p.panel, p.accent, self.black, self.held, self.sustained);
        let key = el()
            .key(id.to_owned())
            .size(width, height)
            .fill(fill)
            .hover_fill(fill.mix(p.accent, 0.22))
            .radius(p.tokens.control_radius.min(3.) * u)
            .border(u, if self.sustained { p.accent } else { p.grid });

        // Only the lower portion of a natural is clear of both neighbours.
        // On very short preview strips prioritise the playable shortcut.
        let room = if self.black { height } else { height * 0.38 };
        let show_letter = self.typing.is_some() && room >= 18. * u;
        let show_note = room >= if show_letter { 35. * u } else { 16. * u }
            && width >= (self.note.chars().count() as f32 * 7.5 + 2.) * u;
        if !show_letter && !show_note {
            return key;
        }
        let mut labels = col()
            .size(width, room)
            .center()
            .absolute(0., height - room)
            .a11y_hidden();
        if show_letter && let Some(letter) = self.typing {
            labels = labels.child(
                p.label(letter, 15., 700., ink)
                    .key(format!("{id}-typing"))
                    .max_lines(1),
            );
        }
        if show_note {
            labels = labels.child(
                p.label(self.note, 12., 500., ink)
                    .key(format!("{id}-note"))
                    .max_lines(1),
            );
        }
        key.child(labels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rizzdaw_rune::design::Direction;

    #[test]
    fn typing_labels_stay_on_the_visible_part_of_each_key() {
        let mut rt = rune::Runtime::new(
            (),
            |_: &(), _: &mut rune::Cx<()>| {
                let p = Palette::new(crate::art::Style::Precision, 992., 186., 1.);
                let natural = Face {
                    black: false,
                    held: false,
                    sustained: false,
                    note: "C4",
                    typing: Some("A"),
                };
                let sharp = Face {
                    black: true,
                    note: "C#4",
                    typing: Some("W"),
                    ..natural
                };
                el().size(100., 115.)
                    .child(natural.paint(&p, "natural", 65., 115.).absolute(0., 0.))
                    .child(sharp.paint(&p, "sharp", 40., 71.).absolute(45., 0.))
            },
            (100., 115.),
            rune::Env::new(true, 1.),
        );
        rt.frame(0.);
        for (id, top) in [("natural", 71.), ("sharp", 0.)] {
            let [x, _, w, h] = rt.presented(id).unwrap().0;
            let mut last = top;
            for label in ["typing", "note"] {
                let [left, y, width, height] = rt.presented(&format!("{id}-{label}")).unwrap().0;
                assert!(left >= x && left + width <= x + w && width > 0.);
                assert!(y >= last && height > 0. && y + height <= h);
                last = y + height;
            }
        }
    }

    #[test]
    fn letters_keep_contrast_on_held_and_sustained_keys() {
        for t in Direction::ALL.map(|direction| direction.tokens()) {
            for fill in [t.accent, t.accent.mix(t.panel, 0.5)] {
                let (a, b) = (ink(fill).luminance(), fill.luminance());
                assert!((a.max(b) + 0.05) / (a.min(b) + 0.05) >= 4.5);
            }
        }
    }
}
