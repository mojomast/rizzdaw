//! Master peaks by UI receipt time. Each drain is already a pair of maxima;
//! it carries neither sample timestamps nor a duration to backfill.

use super::{MICRO, Studio, Telemetry, Tokens};
use crate::{Page, layout::BottomTab};
use rizz_core::{ProjectId, engine_api::MeterTarget};
use rune::{El, Shape, canvas, el, text};
use std::{
    cell::Cell,
    time::{Duration, Instant},
};

const BINS: usize = 60;
const STEP: Duration = Duration::from_millis(50);
const HEIGHT: f32 = 24.;

struct Window {
    start: Instant, // leading edge of the newest bin
    peaks: [Option<[f32; 2]>; BINS],
}

#[derive(Default)]
pub(super) struct History {
    room: Cell<bool>,
    last: Option<(ProjectId, u32, u64)>,
    window: Option<Window>,
    available: bool,
    repaint: bool,
}

pub(super) fn measure(s: &mut Studio, frame: Option<&Telemetry>) {
    let visible = s.layout.float_mixer
        || (s.welcome.is_none()
            && (s.page == Page::Mixer || s.bottom_tab_visible(BottomTab::Mixer)));
    let history = &mut s.mix.history;
    history.observe(
        s.session_id,
        frame.filter(|_| !s.lost),
        visible && history.room.get(),
        Instant::now(),
    );
}

impl History {
    pub(super) fn reset(&mut self) {
        // Keep the serial: clearing while a batch is cached cannot replay it.
        self.repaint |= self.window.take().is_some();
        self.available = false;
    }

    pub(super) fn take_repaint(&mut self) -> bool {
        std::mem::take(&mut self.repaint)
    }

    fn observe(
        &mut self,
        session: ProjectId,
        frame: Option<&Telemetry>,
        visible: bool,
        now: Instant,
    ) {
        let Some(frame) = frame.filter(|f| !f.device_lost && !f.status.fault_reset) else {
            self.reset();
            return;
        };
        let token = (session, frame.status.sample_rate, frame.meter_serial);
        let previous = self.last.replace(token);
        if !visible
            || previous.is_some_and(|(id, rate, serial)| {
                id != session || rate != token.1 || serial > token.2
            })
        {
            self.reset();
        }
        if !visible {
            return;
        }

        // Even a repeated drain can age old observations out. Never draw a
        // continuous line through a sparse idle poll or a missing master.
        if let Some(window) = &mut self.window {
            let steps = now.saturating_duration_since(window.start).as_millis() / STEP.as_millis();
            if steps >= BINS as u128 {
                self.reset();
            } else if steps > 0 {
                let n = steps as usize;
                window.start += STEP * n as u32;
                window.peaks.rotate_left(n);
                window.peaks[BINS - n..].fill(None);
                self.repaint = true;
                if window.peaks.iter().all(Option::is_none) {
                    self.reset();
                }
            }
        }
        if previous == Some(token) {
            return;
        }
        let Some(master) = frame.master.filter(|m| {
            m.target == MeterTarget::Master
                && [m.peak_l, m.peak_r]
                    .iter()
                    .all(|&p| p.is_finite() && p >= 0.)
        }) else {
            self.repaint |= self.available;
            self.available = false;
            return;
        };
        let window = self.window.get_or_insert_with(|| Window {
            start: now,
            peaks: [None; BINS],
        });
        let bin = &mut window.peaks[BINS - 1];
        let [l, r] = bin.unwrap_or_default();
        let peaks = [l.max(master.peak_l), r.max(master.peak_r)];
        self.repaint |= !self.available || *bin != Some(peaks);
        *bin = Some(peaks);
        self.available = true;
    }

    pub(super) fn view(&self, width: f32, compact: bool, t: Tokens) -> Option<El> {
        // Only the full master has free space between the ceiling caption
        // (ends at y=74) and the clip counter row (starts at y=103).
        self.room.set(!compact && width >= 120.);
        if !self.room.get() {
            return None;
        }
        let w = width - 18.;
        let mut shape = Shape::with_capacity(2 * BINS);
        let dx = (w - 39.) / BINS as f32;
        if let Some(window) = &self.window {
            for (i, bin) in window.peaks.iter().enumerate() {
                let Some(pair) = bin else { continue };
                for (side, &amp) in pair.iter().enumerate() {
                    // One pixel marks even measured silence. No mark = gap.
                    let level = (20. * amp.max(0.001).log10() + 60.).clamp(0., 60.);
                    let h = 1. + level * (9. / 60.);
                    let color = if amp > 1. {
                        t.danger
                    } else if side == 0 {
                        t.accent
                    } else {
                        t.text
                    };
                    shape = shape.rect(
                        [13. + i as f32 * dx, 11. + side as f32 * 12. - h, dx, h],
                        color,
                    );
                }
            }
        }
        let label = if self.available {
            "Master stereo peak history, last three seconds"
        } else {
            "Master stereo peak history, current measurement unavailable"
        };
        let help = "Master L/R peaks at receipt time · 3 s · −60 to 0 dBFS. Red exceeds 0 dBFS. Blanks are unmeasured. Clear with master peak hold.";
        Some(
            el().key("mix-master-history")
                .role("img")
                .label(label)
                .help(help)
                .size(w, HEIGHT)
                .fill(t.background)
                .radius(3.)
                .child(canvas(shape).size(w, HEIGHT).a11y_hidden())
                .child(text("L").font(MICRO).color(t.accent).absolute(3., 0.))
                .child(text("R").font(MICRO).color(t.text).absolute(3., 12.))
                .child(
                    text("3 s")
                        .font(MICRO)
                        .color(t.secondary)
                        .absolute(w - 22., 6.),
                )
                .absolute(9., 77.),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rizz_core::engine_api::MeterFrame;

    fn batch(serial: u64, l: f32, r: f32) -> Telemetry {
        Telemetry {
            meter_serial: serial,
            master: Some(MeterFrame {
                target: MeterTarget::Master,
                peak_l: l,
                peak_r: r,
                rms_l: 0.,
                rms_r: 0.,
            }),
            ..Telemetry::default()
        }
    }

    #[test]
    fn stopped_transport_maxima_are_independent_and_gaps_are_not_silence() {
        let mut h = History::default();
        let id = ProjectId::new();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        h.observe(id, Some(&batch(1, 1.2, 0.3)), true, start);
        h.observe(id, Some(&batch(2, 0.1, 0.8)), true, at(49));
        h.observe(id, Some(&batch(2, 9., 9.)), true, at(50));
        let missing = Telemetry {
            meter_serial: 3,
            ..Default::default()
        };
        h.observe(id, Some(&missing), true, at(100));
        assert!(!h.available);
        h.observe(id, Some(&batch(4, f32::NAN, 1.)), true, at(150));
        h.observe(id, Some(&batch(5, 0., 0.)), true, at(250));
        let bins = &h.window.as_ref().unwrap().peaks;
        assert_eq!(bins[54], Some([1.2, 0.8]));
        assert!(bins[55..59].iter().all(Option::is_none));
        assert_eq!(bins[59], Some([0., 0.]));
        assert!(h.available);
        for ms in (300..=3250).step_by(50) {
            h.observe(id, Some(&batch(5, 0., 0.)), true, at(ms));
        }
        assert!(h.window.is_none());
        assert!(!h.available);
    }

    #[test]
    fn hidden_clear_and_loss_cannot_replay_the_cached_drain() {
        let mut h = History::default();
        let id = ProjectId::new();
        let now = Instant::now();
        let mut f = batch(9, 0.1, 0.6);
        h.observe(id, Some(&f), false, now);
        h.observe(id, Some(&f), true, now);
        assert!(h.window.is_none());
        f.meter_serial += 1;
        h.observe(id, Some(&f), true, now);
        assert!(h.available);
        h.reset();
        h.observe(id, Some(&f), true, now);
        assert!(h.window.is_none());
        for (device_lost, fault) in [(true, false), (false, true)] {
            f.meter_serial += 1;
            h.observe(id, Some(&f), true, now);
            assert!(h.available);
            let mut lost = f.clone();
            lost.device_lost = device_lost;
            lost.status.fault_reset = fault;
            h.observe(id, Some(&lost), true, now);
            h.observe(id, Some(&f), true, now);
            assert!(h.window.is_none());
        }
        h.observe(id, Some(&batch(50, 1.2, 0.5)), true, now);
        h.observe(id, Some(&batch(1, 0., 0.)), true, now);
        assert_eq!(h.window.as_ref().unwrap().peaks[59], Some([0., 0.]));
        h.observe(id, None, true, now);
        assert!(!h.available);
    }

    #[test]
    fn repeated_views_do_not_sample_and_compact_strips_suspend() {
        let mut h = History::default();
        let t = super::super::Direction::Precision.tokens();
        let id = ProjectId::new();
        let now = Instant::now();
        h.observe(id, Some(&batch(1, 0.5, 0.25)), true, now);
        let before = h.window.as_ref().unwrap().peaks;
        assert!(h.take_repaint());
        for _ in 0..8 {
            assert!(h.view(150., false, t).is_some());
        }
        assert!(!h.take_repaint());
        assert_eq!(h.window.as_ref().unwrap().peaks, before);
        assert!(h.view(150., true, t).is_none());
        h.observe(id, Some(&batch(2, 1., 1.)), h.room.get(), now);
        assert!(h.window.is_none());
        assert!(h.view(100., false, t).is_none());
    }
}
