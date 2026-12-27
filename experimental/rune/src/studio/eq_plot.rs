//! Shared drawing and pointer geometry. Input is a sampled response in Hz/dB.
use rune::{Color, El, Shape, TextStyle, canvas, el, text};

const LEFT: f32 = 44.;
const RIGHT: f32 = 18.;
const PAD: f32 = 20.;
const AXIS: TextStyle = TextStyle::new(10., 500.).lh(12.);

#[derive(Clone, Copy)]
pub(crate) struct Plot {
    pub width: f32,
    pub height: f32,
    top_hz: f32,
}

#[derive(Clone, Copy)]
pub(crate) struct Handle {
    pub hz: f32,
    pub db: f32,
    pub q: f32,
    pub gain: bool,
    pub editable: bool,
}

impl Plot {
    pub fn new(width: f32, height: f32, rate: f32) -> Self {
        Self {
            width,
            height,
            top_hz: (rate * 0.5).min(20_000.),
        }
    }

    fn x(self, hz: f32) -> f32 {
        LEFT + (self.width - LEFT - RIGHT) * (hz.clamp(20., self.top_hz) / 20.).ln()
            / (self.top_hz / 20.).ln()
    }

    fn y(self, db: f32) -> f32 {
        self.height * 0.5 - (self.height - 2. * PAD) * db.clamp(-18., 18.) / 36.
    }

    pub fn hit(self, bands: &[Handle], selected: Option<usize>, x: f32, y: f32) -> Option<usize> {
        bands
            .iter()
            .enumerate()
            .map(|(i, b)| (i, (x - self.x(b.hz)).hypot(y - self.y(b.db))))
            .filter(|&(_, d)| d <= 12.)
            .min_by(|(i, a), (j, b)| {
                a.total_cmp(b)
                    .then_with(|| (Some(*i) != selected).cmp(&(Some(*j) != selected)))
            })
            .map(|(i, _)| i)
    }

    /// Direct travel in plot coordinates, retaining the original grab offset.
    /// Zero travel on an axis must never materialize a missing parameter.
    pub fn moved(self, start: Handle, dx: f32, dy: f32, shift: bool) -> Handle {
        let mut next = start;
        if dx.is_finite() && dx != 0. {
            let span = self.width - LEFT - RIGHT;
            let fraction = ((self.x(start.hz) + dx - LEFT) / span).clamp(0., 1.);
            next.hz = (20. * (self.top_hz / 20.).powf(fraction)).min(self.top_hz);
        }
        if dy.is_finite() && dy != 0. {
            if shift {
                next.q = start.q * (-4. * dy / self.height).clamp(-10., 10.).exp2();
            } else if start.gain {
                next.db = (start.db - 36. * dy / (self.height - 2. * PAD)).clamp(-18., 18.);
            }
        }
        next
    }

    pub fn draw(
        self,
        key: &str,
        curve: &[(f32, f32)],
        bands: &[Handle],
        selected: Option<usize>,
        ink: Color,
        accent: Color,
    ) -> El {
        let (w, h) = (self.width, self.height);
        let mut grid = Shape::new();
        let mut labels = el().size(w, h).absolute(0., 0.);
        for db in [-18, -12, -6, 0, 6, 12, 18] {
            if h < 156. && db % 18 != 0 {
                continue;
            }
            let y = self.y(db as f32);
            let alpha = if db == 0 { 0.42 } else { 0.14 };
            grid = grid.rect([LEFT, y - 0.5, w - LEFT - RIGHT, 1.], ink.alpha(alpha));
            let label = if db == 0 {
                "0 dB".into()
            } else {
                format!("{db:+}")
            };
            labels = labels.child(text(label).font(AXIS).color(ink).absolute(6., y - 6.));
        }
        let mut previous = -100.;
        for hz in [
            20., 50., 100., 200., 500., 1000., 2000., 5000., 10000., 20000.,
        ] {
            if hz >= self.top_hz {
                break;
            }
            let x = self.x(hz);
            grid = grid.rect([x, PAD, 1., h - 2. * PAD], ink.alpha(0.13));
            if x - previous >= 34. && w - RIGHT - x >= 36. {
                labels = labels.child(tick(hz, x, h, ink));
                previous = x;
            }
        }
        labels = labels.child(tick(self.top_hz, w - RIGHT, h, ink));
        let points: Vec<_> = curve
            .iter()
            .map(|&(hz, db)| [self.x(hz), self.y(db)])
            .collect();
        let mut out = el()
            .key(key.to_owned())
            .size(w, h)
            .radius(7.)
            .fill(Color::BLACK.alpha(0.42))
            .child(
                canvas(grid.stroke(points, 2., accent).view_box(w, h))
                    .size(w, h)
                    .absolute(0., 0.),
            )
            .child(labels);
        // Paint the selection last so coincident handles can be disambiguated
        // from the numbered selectors or the keyboard readouts.
        for active in [false, true] {
            for (i, b) in bands.iter().enumerate() {
                if (Some(i) == selected) != active {
                    continue;
                }
                let edge = if active { accent } else { ink };
                let fill = if active { accent } else { Color::BLACK };
                let fg = if active { Color::BLACK } else { ink };
                let r = if active { 10. } else { 8. };
                let dot = el()
                    .key(format!("{key}-handle-{}", i + 1))
                    .size(2. * r, 2. * r)
                    .radius(if b.gain { r } else { 4. })
                    .fill(fill)
                    .border(1.4, edge)
                    .center()
                    .opacity(if b.editable || active { 1. } else { 0.5 })
                    .child(text((i + 1).to_string()).font(AXIS).color(fg))
                    .absolute(self.x(b.hz) - r, self.y(b.db) - r);
                out = out.child(dot);
            }
        }
        out
    }
}

fn tick(hz: f32, x: f32, height: f32, ink: Color) -> El {
    let label = if hz == 20. {
        "20 Hz".into()
    } else if hz >= 1000. && hz % 1000. == 0. {
        format!("{}k", hz / 1000.)
    } else {
        format!("{hz:.0}")
    };
    el().size(36., 12.)
        .center()
        .child(text(label).font(AXIS).color(ink))
        .absolute(x - 18., height - 12.)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_decade_and_six_db_follow_the_grid_without_rewriting_other_axes() {
        let plot = Plot::new(662., 220., 96_000.);
        let b = Handle {
            hz: 100.,
            db: 12.,
            q: 1.,
            gain: true,
            editable: true,
        };
        let next = plot.moved(b, 200., -30., false);
        assert!((next.hz - 1000.).abs() < 0.001);
        assert_eq!((next.db, next.q), (18., 1.));
        let q = plot.moved(b, 0., -55., true);
        assert_eq!((q.hz, q.db, q.q), (100., 12., 2.));
        assert_eq!(
            plot.hit(&[b, b], Some(1), plot.x(100.), plot.y(12.)),
            Some(1)
        );
        assert_eq!(plot.hit(&[b], None, 0., 0.), None);
        let low = Plot::new(662., 220., 16_000.);
        assert_eq!(low.moved(b, 700., 0., false).hz, 8000.);
    }
}
