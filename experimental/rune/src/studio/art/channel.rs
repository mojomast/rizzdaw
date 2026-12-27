//! Visible lanes share the existing UI-side telemetry drain. A missing
//! channel never reuses a reading from a previous plan or track.
use super::{Palette, Studio, Track, TrackId};
use rizz_core::engine_api::MeterTarget;
use rizzdaw_rune::controller::Telemetry;
use rune::{El, Live, LiveText, Phase, Tx, el};
use std::cell::RefCell;

struct Stereo {
    id: TrackId,
    height: f32,
    bars: [Live<[f32; 2]>; 2],
}

fn peaks(frame: &Telemetry, id: TrackId) -> Option<[f32; 2]> {
    if frame.null_audio || frame.device_lost || frame.status.fault_reset {
        return None;
    }
    let m = frame.tracks.get(&id)?;
    let pair = [m.peak_l, m.peak_r];
    (m.target == MeterTarget::Track(id) && pair.iter().all(|v| v.is_finite() && *v >= 0.))
        .then_some(pair)
}

fn offset(peak: f32, height: f32) -> [f32; 2] {
    [
        0.,
        height * (-20. * peak.max(0.001).log10() / 60.).clamp(0., 1.),
    ]
}

#[derive(Default)]
pub(crate) struct Meters(RefCell<Vec<Stereo>>);

impl Meters {
    pub(super) fn begin_frame(&self) {
        self.0.borrow_mut().clear();
    }

    pub(crate) fn publish(&self, frame: &Telemetry) {
        for lane in self.0.borrow().iter() {
            let values = peaks(frame, lane.id).unwrap_or_default();
            for (bar, peak) in lane.bars.iter().zip(values) {
                bar.set(offset(peak, lane.height));
            }
        }
    }
}

fn caption(value: f32, pan: bool) -> String {
    if !pan {
        if value <= rizz_engine::VOLUME_FLOOR_DB {
            return "−∞ dB".into();
        }
        return format!("{value:+.1} dB");
    }
    if value.abs() < 0.005 {
        return "C".into();
    }
    format!(
        "{} {:.0}",
        if value < 0. { "L" } else { "R" },
        value.abs() * 100.
    )
}

impl Palette {
    pub(super) fn lane_meter(&self, s: &Studio, id: TrackId, h: f32) -> El {
        let u = self.scale;
        let height = (h - 8. * u).min(64. * u);
        let values = s.frame.as_ref().and_then(|f| peaks(f, id));
        let mut meter = el()
            .size(5. * u, height)
            .absolute(4. * u, (h - height) / 2.)
            .clip_soft(0.)
            .a11y_hidden();
        if s.null || s.lost {
            return meter;
        }
        let bars = values
            .unwrap_or_default()
            .map(|v| Live::new(offset(v, height)));
        for (i, bar) in bars.iter().enumerate() {
            meter = meter.child(
                el().size(2. * u, height)
                    .absolute(i as f32 * 3. * u, 0.)
                    .fill(self.tokens.ok)
                    .live_offset(bar),
            );
        }
        s.lane_meters
            .0
            .borrow_mut()
            .push(Stereo { id, height, bars });
        meter
    }

    pub(super) fn channel_value(
        &self,
        s: &Studio,
        track: &Track,
        pan: bool,
        [width, height]: [f32; 2],
    ) -> El {
        let id = track.id();
        let u = self.scale;
        let session = s.session_id;
        let revision = s.song.ctl.document_revision();
        let (scope, base, lo, hi, step) = if pan {
            ("Pan", track.pan(), -1., 1., 0.01)
        } else {
            (
                "Volume",
                track.volume_db().get(),
                rizz_engine::VOLUME_FLOOR_DB,
                rizz_core::document::MAX_VOLUME_DB,
                1.,
            )
        };
        let ready = move |s: &Studio| {
            s.session_id == session
                && s.song.ctl.document_revision() == revision
                && !s.record.active()
                && !s.performance_take.active()
                && !s.midiin.active()
                && !s.automation.active()
                && !crate::forge::pending(s)
                && !crate::mix::busy(s)
                && !s.song.ctl.undo_stack().in_gesture()
                && !s.lost
        };
        let original = caption(base, pan);
        let output = LiveText::new(original.as_str());
        let change = move |s: &mut Studio, value: f32| {
            if ready(s) && value != base {
                s.run(|ctl| {
                    if pan {
                        ctl.set_pan(id, value)
                    } else {
                        ctl.set_volume(id, value)
                    }
                });
            }
        };
        el().key(format!("lane-{scope}-{id}"))
            .size(width, height).center().radius(3. * u)
            .fill(self.bg)
            .role("slider").focusable(true).focus_ring(2., -2., self.accent)
            .label(format!("{scope} · {}", track.name())).a11y_value(&original)
            .range_value(f64::from(base.max(lo)), f64::from(lo), f64::from(hi))
            .help(format!("{scope} · Drag horizontally or use arrows. Shift for fine adjustment. Double-click to reset."))
            .hover_fill(self.control_hover())
            .child(self.label(&original, 11., 600., self.ink).live_text(&output))
            .on_step(move |s: &mut Studio, delta, tx| {
                let amount = if tx.mods().shift { step * 0.1 } else { step };
                change(s, (base.max(lo) + delta as f32 * amount).clamp(lo, hi));
            })
            .on_press(move |s: &mut Studio, tx: &mut Tx| {
                if tx.press_clicks() == 2 { change(s, 0.); }
            })
            .on_drag(move |s: &mut Studio, d, _| {
                if d.phase == Phase::Down { d.data = if ready(s) { 1. } else { 0. }; }
                if d.cancelled() || d.data != 1. || !ready(s) || d.dx.abs() < 2. {
                    output.set(original.clone());
                    return;
                }
                let stride = if pan { 100. } else { 4. } * if d.press_mods().shift { 10. } else { 1. };
                let value = (base.max(lo) + d.dx / (stride * u)).clamp(lo, hi);
                if d.phase == Phase::Up {
                    output.set(original.clone());
                    change(s, value);
                } else {
                    output.set(caption(value, pan));
                }
            })
    }
}

#[test]
fn lane_meter_rejects_unavailable_invalid_or_unrelated_channels() {
    use rizz_core::engine_api::MeterFrame;
    let id = TrackId::new();
    let other = TrackId::new();
    let mut frame = Telemetry::default();
    let reading = MeterFrame {
        target: MeterTarget::Track(id),
        peak_l: 0.125,
        peak_r: 1.2,
        rms_l: 0.,
        rms_r: 0.,
    };
    frame.tracks.insert(id, reading);
    assert_eq!(peaks(&frame, id), Some([0.125, 1.2]));
    assert_eq!(peaks(&frame, other), None);
    frame.null_audio = true;
    assert_eq!(peaks(&frame, id), None);
    frame.null_audio = false;
    frame.device_lost = true;
    assert_eq!(peaks(&frame, id), None);
    frame.device_lost = false;
    frame.status.fault_reset = true;
    assert_eq!(peaks(&frame, id), None);
    frame.status.fault_reset = false;
    frame.tracks.get_mut(&id).unwrap().target = MeterTarget::Track(other);
    assert_eq!(peaks(&frame, id), None);
    frame.tracks.get_mut(&id).unwrap().target = MeterTarget::Track(id);
    for value in [f32::NAN, -0.01, f32::INFINITY] {
        frame.tracks.get_mut(&id).unwrap().peak_r = value;
        assert_eq!(peaks(&frame, id), None);
    }
}

#[test]
fn level_projection_and_pan_labels() {
    assert_eq!(offset(0., 60.), [0., 60.]);
    assert_eq!(offset(0.1, 60.), [0., 20.]);
    assert_eq!(offset(1.2, 60.), [0., 0.]);
    assert_eq!(caption(-0.4, true), "L 40");
    assert_eq!(caption(0., true), "C");
}
