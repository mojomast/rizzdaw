//! A ruler selection is view state. Only explicit Loop writes the transport map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Span {
    pub start: i64,
    pub end: i64,
}

impl Span {
    pub fn new(a: i64, b: i64) -> Option<Self> {
        (a >= 0 && b >= 0 && a != b).then_some(Self {
            start: a.min(b),
            end: a.max(b),
        })
    }

    pub fn inside(self, start: i64, end: i64) -> Option<Self> {
        let a = self.start.max(start);
        let b = self.end.min(end);
        (a < b).then_some(Self { start: a, end: b })
    }

    pub fn fit(self, song_end: f32) -> (usize, f32) {
        let width = (self.end - self.start) as f32;
        let mut zoom = 1;
        while zoom < 256 && song_end / (2 * zoom) as f32 >= width * 1.1 {
            zoom *= 2;
        }
        let window = song_end / zoom as f32;
        let left = (self.start as f32 - (window - width) / 2.).clamp(0., song_end - window);
        (zoom, left)
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Projection {
    pub left: f32,
    pub width: f32,
    pub pixels_per_tick: f32,
    pub grid: i64,
}

impl Projection {
    pub fn drag(self, from: f32, to: f32) -> Option<Span> {
        if ![self.left, self.width, self.pixels_per_tick, from, to]
            .iter()
            .all(|v| v.is_finite())
            || self.left < 0.
            || self.width <= 0.
            || self.pixels_per_tick <= 0.
            || self.grid <= 0
        {
            return None;
        }
        let step = self.grid as f64;
        let tick = |x: f32| {
            self.left as f64 + x.clamp(0., self.width) as f64 / self.pixels_per_tick as f64
        };
        let last = tick(self.width).round() as i64;
        let snap = |x| (((tick(x) / step).round() * step) as i64).min(last);
        Span::new(snap(from), snap(to))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reverse_ruler_drag_keeps_absolute_two_bar_window_after_scroll() {
        let p = Projection {
            left: 3840.,
            width: 960.,
            pixels_per_tick: 0.0625,
            grid: 240,
        };
        let range = p.drag(718., 241.).unwrap();
        assert_eq!((range.start, range.end), (7680, 15360));
        assert_eq!(range.inside(9000, 18000), Span::new(9000, 15360));
        assert_eq!(range.inside(0, 7680), None);
        assert_eq!(range.fit(61440.), (4, 3840.));
    }

    #[test]
    fn collapsed_or_invalid_gesture_cannot_become_a_loop() {
        let p = Projection {
            left: 0.,
            width: 800.,
            pixels_per_tick: 0.125,
            grid: 240,
        };
        assert_eq!(p.drag(118., 122.), None);
        assert_eq!(p.drag(f32::NAN, 122.), None);
        assert_eq!(p.drag(-30., 850.), Span::new(0, 6400));
        assert_eq!(Span::new(0, 1).unwrap().fit(61440.), (256, 0.));
    }
}
