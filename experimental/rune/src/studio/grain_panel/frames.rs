//! Native, absolute, half-open source coordinates. The cloud surface alone
//! uses normalized positions relative to the already verified clip window.
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Start,
    End,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: u64,
    pub end: u64,
}

impl Span {
    pub fn frames(self) -> u64 {
        self.end - self.start
    }

    pub fn value(self, edge: Edge) -> u64 {
        match edge {
            Edge::Start => self.start,
            Edge::End => self.end,
        }
    }

    pub fn normalized(self, bounds: Self) -> (f32, f32) {
        let offset = |frame| ((frame - bounds.start) as f64 / bounds.frames() as f64) as f32;
        (offset(self.start), offset(self.end))
    }

    pub fn from_cloud(self, start: f32, end: f32) -> Option<Self> {
        let frame = |x: f32| {
            if !(0.0..=1.0).contains(&x) {
                return None;
            }
            self.start
                .checked_add((f64::from(x) * self.frames() as f64).round() as u64)
        };
        let span = Self {
            start: frame(start)?,
            end: frame(end)?,
        };
        self.contains(span).then_some(span)
    }

    fn contains(self, span: Self) -> bool {
        span.start >= self.start && span.end <= self.end && span.end.saturating_sub(span.start) >= 2
    }
}

pub struct History {
    pub bounds: Span,
    pub current: Span,
    undo: VecDeque<Span>,
}

impl History {
    pub fn new(bounds: Span) -> Self {
        Self {
            bounds,
            current: bounds,
            undo: VecDeque::new(),
        }
    }

    pub fn limits(&self, edge: Edge) -> (u64, u64) {
        match edge {
            Edge::Start => (
                self.bounds.start,
                self.current.end.saturating_sub(2).max(self.bounds.start),
            ),
            Edge::End => (
                self.current.start.saturating_add(2).min(self.bounds.end),
                self.bounds.end,
            ),
        }
    }

    pub fn replace(&self, edge: Edge, value: u64) -> Option<Span> {
        let next = match edge {
            Edge::Start => Span {
                start: value,
                ..self.current
            },
            Edge::End => Span {
                end: value,
                ..self.current
            },
        };
        self.bounds.contains(next).then_some(next)
    }

    pub fn parse(&self, edge: Edge, text: &str) -> Option<Span> {
        let digits = text.trim();
        if !digits.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        self.replace(edge, digits.parse().ok()?)
    }

    pub fn set(&mut self, next: Span) -> bool {
        if !self.bounds.contains(next) || next == self.current {
            return false;
        }
        if self.undo.len() == 32 {
            self.undo.pop_front();
        }
        self.undo.push_back(self.current);
        self.current = next;
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        let Some(previous) = self.undo.pop_back() else {
            return false;
        };
        self.current = previous;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_entry_uses_absolute_native_frames_and_exclusive_end() {
        let mut history = History::new(Span {
            start: 250,
            end: 480,
        });
        assert_eq!(history.limits(Edge::Start), (250, 478));
        for bad in [
            "0",
            "249",
            "479",
            "480",
            "250.0",
            "NaN",
            "",
            "-1",
            "1e3",
            "18446744073709551616",
        ] {
            assert_eq!(history.parse(Edge::Start, bad), None);
        }
        let two = history.parse(Edge::Start, " 478 ").unwrap();
        assert_eq!(two.frames(), 2);
        assert!(history.set(two));
        assert_eq!(history.limits(Edge::End), (480, 480));
        assert_eq!(history.parse(Edge::End, "479"), None);
        assert_eq!(history.parse(Edge::End, "481"), None);
        assert_eq!(history.parse(Edge::End, "480"), Some(two));
    }

    #[test]
    fn one_frame_offsets_survive_the_largest_verified_region() {
        let bounds = Span {
            start: 10_560_000,
            end: 12_000_000,
        };
        for start in [10_560_001, 11_280_001, 11_999_998] {
            let span = Span {
                start,
                end: start + 2,
            };
            let (a, b) = span.normalized(bounds);
            assert_eq!(bounds.from_cloud(a, b), Some(span));
        }
        for (a, b) in [(0., f32::NAN), (0.4, 0.2), (0., 1.1), (0., 1. / 1_440_000.)] {
            assert!(bounds.from_cloud(a, b).is_none());
        }
    }

    #[test]
    fn reset_is_reversible_invalid_and_duplicate_changes_consume_no_history() {
        let bounds = Span {
            start: 60,
            end: 860,
        };
        let mut h = History::new(bounds);
        assert!(!h.can_undo());
        for start in 61..=100 {
            let next = Span { start, ..bounds };
            assert!(h.set(next));
            assert!(!h.set(next));
            assert!(!h.set(Span {
                start: 859,
                ..bounds
            }));
        }
        assert!(h.set(bounds));
        for start in (69..=100).rev() {
            assert!(h.undo());
            assert_eq!(h.current.start, start);
        }
        assert!(!h.undo());
    }

    #[test]
    fn one_frame_bounds_do_not_underflow_and_refuse_every_edit() {
        let bounds = Span { start: 0, end: 1 };
        let mut h = History::new(bounds);
        assert_eq!(h.limits(Edge::Start), (0, 0));
        assert_eq!(h.limits(Edge::End), (1, 1));
        for v in ["0", "1", "2"] {
            assert_eq!(h.parse(Edge::Start, v), None);
            assert_eq!(h.parse(Edge::End, v), None);
        }
        assert!(!h.set(Span { start: 0, end: 1 }));
        assert!(!h.set(Span { start: 0, end: 2 }));
    }
}
