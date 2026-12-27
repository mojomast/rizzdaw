//! Relative controls receive cumulative Rune window points (already DPI
//! corrected). Identity, capture, history and descriptor conversion stay
//! with the owning editor. Absolute waveform/graph handles keep their axes.
use rizz_vm::forge::control::{FINE_STEP_RATIO, KNOB_DRAG_SPAN_POINTS};

pub(crate) const ROTARY: f64 = KNOB_DRAG_SPAN_POINTS as f64;
const LOCK: f64 = 2.;

/// Preserve physical detents even when the OS scales scroll lines. Shift
/// may route a vertical wheel onto x; its original dy is supplied by Rune.
pub(crate) fn wheel_ticks(mods: rune::Mods, dx: f32, dy: f32, ticks: Option<f32>) -> Option<f32> {
    if mods.ctrl
        || mods.cmd
        || mods.logo
        || mods.alt
        || !dx.is_finite()
        || !dy.is_finite()
        || (!mods.shift && dx.abs() > dy.abs())
    {
        return None;
    }
    let ticks = -ticks.unwrap_or(dy / 40.);
    (ticks.is_finite() && ticks != 0.).then_some(ticks)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Drag {
    travel: f64,
    axis: Option<usize>,
    last: [f64; 2],
    anchor: [f64; 2],
    suspended: bool,
    // Before lock keep both weighted displacements so changing Shift never
    // reinterprets motion between the press and the threshold.
    pending: [f64; 2],
    position: f64,
}

impl Drag {
    pub(crate) fn new(position: f64, travel: f64) -> Self {
        Self {
            travel,
            axis: None,
            last: [0.; 2],
            anchor: [0.; 2],
            suspended: false,
            pending: [0.; 2],
            position: position.clamp(0., 1.),
        }
    }

    pub(crate) fn position(&self) -> f64 {
        self.position
    }

    pub(crate) fn pointer(&mut self, dx: f32, dy: f32, mods: rune::Mods) -> Option<f64> {
        if !dx.is_finite() || !dy.is_finite() {
            return None;
        }
        let reserved = mods.ctrl || mods.alt || mods.cmd || mods.logo;
        if reserved || self.suspended {
            self.suspended = reserved;
            self.pending = [0.; 2];
            self.last = [f64::from(dx), -f64::from(dy)];
            self.anchor = self.last;
            return Some(self.position);
        }
        self.sample(dx, dy, mods.shift)
    }

    /// Vertical wins exact ties. Never reselect from the cumulative vector:
    /// a one-point diagonal crossing used to invert the whole gesture.
    pub(crate) fn sample(&mut self, dx: f32, dy: f32, fine: bool) -> Option<f64> {
        if !dx.is_finite()
            || !dy.is_finite()
            || !self.position.is_finite()
            || !self.travel.is_finite()
            || self.travel <= 0.
        {
            return None;
        }
        let now = [f64::from(dx), -f64::from(dy)];
        let scale = if fine { FINE_STEP_RATIO } else { 1. };
        for (i, coord) in now.iter().enumerate() {
            self.pending[i] += (coord - self.last[i]) * scale;
        }
        self.last = now;
        if self.axis.is_none() {
            let x = (now[0] - self.anchor[0]).abs();
            let y = (now[1] - self.anchor[1]).abs();
            if x.max(y) >= LOCK {
                self.axis = Some(usize::from(y >= x));
            }
        }
        if let Some(axis) = self.axis {
            // Discard overshoot so a reversal at a stop responds immediately.
            self.position = (self.position + self.pending[axis] / self.travel).clamp(0., 1.);
            self.pending = [0.; 2];
        }
        Some(self.position)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_motion_is_continuous_after_lock() {
        for x in [-1., 1.] {
            for y in [-1., 1.] {
                for horizontal in [false, true] {
                    let mut drag = Drag::new(0.5, ROTARY);
                    let mut previous = 0.5;
                    for i in 0..=400 {
                        let p = i as f32 / 8.;
                        let q = if p <= 10. { 0.5 * p } else { 1.5 * p - 10. };
                        let (a, b) = if horizontal { (p, q) } else { (q, p) };
                        let pos = drag.sample(x * a, y * b, false).unwrap();
                        let wanted = if p < 2. {
                            0.
                        } else {
                            f64::from(p * if horizontal { x } else { -y }) / 180.
                        };
                        assert!((pos - 0.5 - wanted).abs() < 1e-12);
                        assert!((pos - previous).abs() <= 2.01 / 180.);
                        previous = pos;
                    }
                    assert!((drag.sample(0., 0., false).unwrap() - 0.5).abs() < 1e-12);
                }
            }
        }
    }

    #[test]
    fn horizontal_lock_shift_and_reserved_reanchor() {
        use rune::Mods;
        let mut drag = Drag::new(0.5, ROTARY);
        assert_eq!(drag.pointer(45., 44., Mods::NONE), Some(0.75));
        assert_eq!(drag.pointer(45., 46., Mods::NONE), Some(0.75));
        assert_eq!(drag.pointer(45., 46., Mods::SHIFT), Some(0.75));
        assert_eq!(drag.pointer(63., 90., Mods::SHIFT), Some(0.76));
        assert_eq!(drag.pointer(-230., 80., Mods::CMD), Some(0.76));
        assert_eq!(drag.pointer(-222., 40., Mods::NONE), Some(0.76));
        assert_eq!(drag.pointer(-240., 90., Mods::NONE), Some(0.66));
    }

    #[test]
    fn shift_only_weights_new_motion_and_stops_do_not_store_overshoot() {
        let mut drag = Drag::new(0.5, ROTARY);
        assert_eq!(drag.sample(0., 0., false), Some(0.5));
        assert_eq!(drag.sample(18., 18., false), Some(0.4));
        assert_eq!(drag.sample(18., 18., true), Some(0.4));
        assert_eq!(drag.sample(200., 36., true), Some(0.39));
        assert_eq!(drag.sample(200., 36., false), Some(0.39));
        assert_eq!(drag.sample(f32::NAN, 5., false), None);
        assert_eq!(drag.sample(1., f32::INFINITY, false), None);
        assert_eq!(drag.sample(0., 1000., false), Some(0.));
        assert_eq!(drag.sample(0., 982., false), Some(0.1));
        assert_eq!(drag.sample(0., -1000., false), Some(1.));
        assert_eq!(drag.sample(0., -982., false), Some(0.9));
    }
}
