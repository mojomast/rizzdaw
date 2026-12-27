//! A selected-track trim card in the unused end of the channel bank.
use super::*;
use crate::workspace_ui::{
    cue_meter::CueLevels,
    strip_meter::{self, StripMeterAction, StripMeterHost, StripMeterModel, StripOrientation},
};
use std::time::Duration;

const WIDTH: f32 = 264.;
const HEIGHT: f32 = 158.;
const FRESH: Duration = Duration::from_millis(120);

/// Only give back extra strip width if the trim card can actually fit.
/// Preserve dense scrolling and leave short meter overviews untouched.
pub(in crate::mix) fn fit_card(
    pitch: f32,
    minimum: f32,
    slots: usize,
    room: f32,
    height: f32,
) -> f32 {
    if slots == 0 || height < HEIGHT + 16. {
        return pitch;
    }
    let fit = ((room - WIDTH - 16.) / slots as f32).floor();
    if fit >= minimum {
        pitch.min(fit)
    } else {
        pitch
    }
}

fn free(s: &Studio) -> bool {
    s.mix.detail.open
        && s.mix.entry.is_none()
        && s.mix.routing_entry.is_none()
        && s.mix.popup.is_none()
        && !s.mix.navigator.is_open()
        && !s.mix.controls.borrow().values().any(Control::active)
        && !s
            .mix
            .routing_controls
            .borrow()
            .values()
            .any(Control::active)
}

pub(super) fn model(s: &Studio, id: TrackId) -> Option<StripMeterModel> {
    let track = s.song.doc().track(id)?;
    let revision = s.song.ctl.document_revision();
    // A press can span many telemetry drains but must not follow a document
    // edit, a new session or a different roving selection at the same spot.
    let key = format!("mix-{}-{revision}-{id}", s.session_id);
    let snapshot = Snapshot::read(s, MixerStrip::Track(id));
    let mut model = StripMeterModel {
        key,
        label: track.name().into(),
        levels: CueLevels::Unavailable,
        held_peaks: None,
        overload_latched: [false; 2],
        gain_db: track.volume_db().get(),
        pan: track.pan(),
        source_label: None,
        enabled: false,
        revision,
    };
    if let Some(stereo) = snapshot.stereo {
        model.levels = if stereo.received.elapsed() >= FRESH {
            CueLevels::Stale(stereo.peaks)
        } else if stereo.peaks == [0., 0.] {
            CueLevels::MeasuredSilence
        } else {
            CueLevels::Live(stereo.peaks)
        };
        // The same per-side maxima back the header and the stereo latch.
        // At the display floor we cannot recover the linear amplitude. The
        // shared widget takes a pair or nothing, so omit both marks then.
        model.held_peaks = stereo
            .hold_db
            .iter()
            .all(|&v| v > -60.)
            .then(|| stereo.hold_db.map(|v| 10_f32.powf(v / 20.)));
        model.overload_latched = stereo.hold_db.map(|v| v > 0.);
        model.enabled = free(s);
    }
    Some(model)
}

pub(super) fn expire(s: &Studio, cx: &rune::Cx<Studio>, levels: &CueLevels) {
    if matches!(levels, CueLevels::Live(_) | CueLevels::MeasuredSilence)
        && let Some((_, received)) = s.mix.meters.borrow().last
    {
        // A cached drain must age even if transport and GUI go idle.
        cx.wake_at_wall_time(
            std::time::SystemTime::now() + FRESH.saturating_sub(received.elapsed()),
        );
    }
}

impl StripMeterHost for Studio {
    fn strip_meter_intent(&mut self, action: StripMeterAction) {
        let Some(MixerStrip::Track(id)) =
            resolve_mixer_cursor(self, &bank::Projection::for_view(self).order)
        else {
            return;
        };
        let Some(m) = model(self, id).filter(|m| m.enabled) else {
            return;
        };
        match action {
            StripMeterAction::ResetOverload { key }
                if key == m.key && m.overload_latched.contains(&true) =>
            {
                reset_meter(self, MixerStrip::Track(id));
            }
            StripMeterAction::CenterPan { key } if key == m.key && m.pan != 0. => {
                Target::Pan(id).commit(self, Parameter::Pan.reset_value());
            }
            StripMeterAction::NudgeGain { key, delta_db }
                if key == m.key && delta_db.abs() == 0.1 =>
            {
                let (lo, hi) = Parameter::Volume.bounds();
                let db = (m.gain_db.max(lo) + delta_db).min(hi);
                let next = if db <= lo { f32::NEG_INFINITY } else { db };
                if next != m.gain_db {
                    Target::Volume(Some(id)).commit(self, next);
                }
            }
            _ => {}
        }
    }
}

pub(in crate::mix) fn strip_card(
    s: &Studio,
    strip: MixerStrip,
    room: f32,
    height: f32,
    t: Tokens,
) -> Option<El> {
    // Master has no pan; never supply a fictitious center position.
    let MixerStrip::Track(id) = strip else {
        return None;
    };
    if room < WIDTH + 16. || height < HEIGHT + 16. {
        return None;
    }
    // Rune supplies the real view context here, including in floating mixers.
    let card = s
        .mix
        .detail
        .strip
        .view("mix-detail-strip", move |s: &Studio, cx| {
            let Some(m) = model(s, id) else { return el() };
            expire(s, cx, &m.levels);
            let status = match m.levels {
                CueLevels::Unavailable => "No reading",
                CueLevels::MeasuredSilence => "Silence",
                CueLevels::Stale(_) => "Stale",
                CueLevels::Live(_) => "Peak",
            };
            let meter = strip_meter::view(s, cx, t, &m, StripOrientation::Horizontal, WIDTH - 32.);
            el().size(WIDTH, HEIGHT)
                .fill(t.raised)
                .radius(6.)
                .child(
                    text(format!("{status} · {}", m.label))
                        .font(LABEL)
                        .color(t.text)
                        .w(WIDTH - 24.)
                        .truncate_fade()
                        .absolute(12., 8.),
                )
                .child(meter.absolute(12., 32.))
        });
    Some(
        card.size(WIDTH, HEIGHT)
            .on_key_preview(|s: &mut Studio, event, tx| {
                if !free(s)
                    || event.mods.cmd
                    || event.mods.ctrl
                    || event.mods.logo
                    || event.mods.alt
                {
                    return false;
                }
                if event.key == Key::Escape {
                    tx.focus("mix-bank", false);
                    tx.instant();
                    return true;
                }
                shortcut(s, event, tx)
            }),
    )
}
