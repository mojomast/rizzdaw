//! UIW33 stereo header. Read the already published drain (peak maxima and
//! last engine RMS), never the strips' decaying, floor-limited moving bars.
use super::*;
use crate::workspace_ui::meter_detail::{
    MeterDetailAction, MeterDetailHost, MeterDetailIntent, MeterDetailModel, MeterDetailUi,
    MeterStatus, SideMeters, db_text, dispatch_meter_detail,
};
use rizz_core::engine_api::MeterTarget;

#[path = "detail/strip.rs"]
mod strip;
pub(super) use strip::{fit_card, strip_card};
#[path = "detail/narrow.rs"]
mod narrow;
pub(super) use narrow::{overview, pair};

#[cfg(test)]
#[path = "detail/tests.rs"]
mod tests;

#[derive(Default)]
pub(super) struct State {
    pub(super) open: bool,
    ui: MeterDetailUi,
    strip: rune::RetainedRegion,
    pairs: RefCell<HashMap<TrackId, rune::RetainedRegion>>,
}

fn toggle(s: &mut Studio, tx: &mut Tx) {
    s.mix.detail.open = !s.mix.detail.open;
    tx.focus("mix-bank", false);
    tx.instant();
}

pub(super) fn shortcut(s: &mut Studio, event: &rune::KeyEvent, tx: &mut Tx) -> bool {
    if event.mods.cmd
        || event.mods.alt
        || event.mods.ctrl
        || event.mods.logo
        || s.mix.entry.is_some()
        || s.mix.routing_entry.is_some()
        || !matches!(&event.key, Key::Text(k) if k.eq_ignore_ascii_case("d"))
    {
        return false;
    }
    toggle(s, tx);
    true
}

pub(super) fn trigger(t: Tokens, open: bool) -> El {
    route_text_button(
        "mix-detail-toggle".into(),
        "Selected strip meter detail (D)".into(),
        "Meters  D",
        open,
        [70., 24.],
        "Stereo peak and RMS in dBFS. In compact mixers, Select and Peak show channel pairs. Move to another control or press D to return to faders.".into(),
        t,
    )
    .focusable(false)
    .on_press(toggle)
}

fn db(amplitude: f32) -> Option<f32> {
    (amplitude.is_finite() && amplitude >= 0.).then(|| rizz_vm::forge::peak::dbfs(amplitude) as f32)
}

fn dbfs(value: Option<f32>) -> String {
    match value {
        None => "no reading".into(),
        Some(f32::NEG_INFINITY) => "-inf dBFS".into(),
        _ => db_text(value),
    }
}

fn bus(strip: MixerStrip) -> Option<TrackId> {
    match strip {
        MixerStrip::Master => None,
        MixerStrip::Track(id) => Some(id),
    }
}

struct Snapshot {
    model: MeterDetailModel,
    stereo: Option<Stereo>,
}

struct Stereo {
    peaks: [f32; 2],
    hold_db: [f32; 2],
    received: Instant,
}

impl Snapshot {
    fn read(s: &Studio, strip: MixerStrip) -> Self {
        let frame = s.frame.as_ref();
        let lost = s.lost || frame.is_some_and(|f| f.device_lost || f.status.fault_reset);
        let reading = frame.filter(|_| !lost).and_then(|f| match strip {
            MixerStrip::Master => f
                .master
                .as_ref()
                .filter(|m| m.target == MeterTarget::Master),
            MixerStrip::Track(id) => f
                .tracks
                .get(&id)
                .filter(|m| m.target == MeterTarget::Track(id)),
        });
        let serial = frame.map_or(0, |f| f.meter_serial);
        let meters = s.mix.meters.borrow();
        let peaks = reading
            .map(|m| [db(m.peak_l), db(m.peak_r)])
            .unwrap_or_default();
        let stereo = reading
            .filter(|_| peaks.iter().all(Option::is_some))
            .and_then(|m| {
                let (_, received) = meters.last.filter(|(n, _)| *n == serial)?;
                let meter = meters.buses.get(&bus(strip)).filter(|m| m.available())?;
                Some(Stereo {
                    peaks: [m.peak_l, m.peak_r],
                    hold_db: meter.hold_db(),
                    received,
                })
            });
        let side = |i: usize| SideMeters {
            peak_db: peaks[i],
            rms_db: reading.and_then(|m| db([m.rms_l, m.rms_r][i])),
            // Meter::hold_db cannot distinguish silence from sub-floor audio.
            hold_db: stereo.as_ref().map(|h| h.hold_db[i]).filter(|v| *v > -60.),
        };
        let key = strip.key_part();
        Self {
            model: MeterDetailModel {
                channel: key.clone(),
                key,
                status: if lost {
                    MeterStatus::DeviceLoss
                } else {
                    MeterStatus::Live
                },
                left: side(0),
                right: side(1),
                muted: bus(strip)
                    .and_then(|id| s.song.doc().track(id))
                    .is_some_and(|track| track.mute()),
                gain_reduction_db: None,
                revision: serial,
            },
            stereo,
        }
    }
}

// The actual latch and reset are stereo. A single typed action covers both
// sides; there is no independent per-side, RMS or gain-reduction reset.
struct Reset<'a> {
    model: &'a MeterDetailModel,
    ui: &'a mut MeterDetailUi,
    meter: &'a mut Meter,
}

impl MeterDetailHost for Reset<'_> {
    fn meter_detail_ui(&self) -> &MeterDetailUi {
        self.ui
    }
    fn meter_detail_ui_mut(&mut self) -> &mut MeterDetailUi {
        self.ui
    }
    fn meter_detail_model(&self, key: &str) -> Option<&MeterDetailModel> {
        (self.model.key == key).then_some(self.model)
    }
    fn emit_meter_detail(&mut self, _: MeterDetailIntent) {
        self.meter.reset();
    }
}

fn reset_meter(s: &mut Studio, strip: MixerStrip) -> bool {
    if !s.mix.detail.open
        || resolve_mixer_cursor(s, &bank::Projection::for_view(s).order) != Some(strip)
    {
        return false;
    }
    // Recheck availability on press, including loss between paint and input.
    let snapshot = Snapshot::read(s, strip);
    if snapshot.stereo.is_none() {
        return false;
    }
    let Some(meter) = s.mix.meters.get_mut().buses.get_mut(&bus(strip)) else {
        return false;
    };
    let model = &snapshot.model;
    dispatch_meter_detail(
        &mut Reset {
            model,
            ui: &mut s.mix.detail.ui,
            meter,
        },
        MeterDetailAction::Reset {
            meter: model.key.clone(),
            revision: model.revision,
        },
    );
    true
}

fn reset(s: &mut Studio, strip: MixerStrip, tx: &mut Tx) {
    if reset_meter(s, strip) {
        tx.focus("mix-bank", false);
        tx.instant();
    }
}

pub(super) fn view(s: &Studio, strip: MixerStrip, width: f32, t: Tokens) -> El {
    let snapshot = Snapshot::read(s, strip);
    let name = match strip {
        MixerStrip::Master => "Master",
        MixerStrip::Track(id) => s
            .song
            .doc()
            .track(id)
            .map_or("Channel", |track| track.name()),
    };
    let expanded = width >= 608.;
    let x = (width - if expanded { 524. } else { 232. }).min(190.);
    let mut panel = el()
        .key("mix-detail")
        .role("group")
        .label(if snapshot.model.muted {
            format!("{name} stereo measurements · muted, output intentionally silent")
        } else {
            format!("{name} stereo measurements")
        })
        .size(width, 32.)
        .child(
            text(name)
                .key("mix-detail-name")
                .font(LABEL)
                .color(t.text)
                .w(x - 6.)
                .truncate_fade()
                .help_when_truncated(name.to_owned())
                .absolute(0., 0.),
        )
        .child(
            text(if snapshot.model.muted {
                "MUTED · dBFS"
            } else {
                "METER · dBFS"
            })
            .key("mix-detail-status")
            .font(MICRO)
            .color(t.secondary)
            .absolute(0., 18.),
        );
    if snapshot.model.status == MeterStatus::DeviceLoss {
        return panel.child(
            text("Audio lost · no readings")
                .key("mix-detail-loss")
                .font(CAPTION)
                .color(t.danger)
                .absolute(x, 8.),
        );
    }
    for (i, (side, model)) in [("L", &snapshot.model.left), ("R", &snapshot.model.right)]
        .into_iter()
        .enumerate()
    {
        let y = 1. + 16. * i as f32;
        panel = panel.child(text(side).font(SMALL_NUMBER).color(t.accent).absolute(x, y));
        let cell = |key: &str, title: &str, value: String, dx: f32| {
            text(format!("{title} {value}"))
                .key(format!("mix-detail-{key}-{side}"))
                .font(SMALL_NUMBER)
                .color(t.text)
                .w(108.)
                .truncate_fade()
                .absolute(x + dx, y)
        };
        panel = panel
            .child(cell("peak", "Peak", dbfs(model.peak_db), 14.))
            .child(cell("rms", "RMS", dbfs(model.rms_db), 124.));
        if expanded {
            let hold = if snapshot.stereo.is_some() && model.hold_db.is_none() {
                "≤-60 dBFS".into()
            } else {
                dbfs(model.hold_db)
            };
            panel = panel.child(cell("hold", "Hold", hold, 234.));
        }
    }
    if expanded {
        panel = panel.child(
            text(format!(
                "GR {}",
                snapshot
                    .model
                    .gain_reduction_db
                    .map_or_else(|| "no reading".to_owned(), |db| format!("{db:+.1} dB"))
            ))
            .key("mix-detail-gr")
            .font(SMALL_NUMBER)
            .color(t.secondary)
            .help("No gain reduction reading for this strip.")
            .absolute(x + 344., 9.),
        );
        if snapshot.stereo.is_some() {
            let session = s.session_id;
            let revision = s.song.ctl.document_revision();
            // Rune resolves a held press by path on release. A new strip at
            // the same coordinates must not inherit it. Keep the path stable
            // across ordinary meter drains so reset uses the latest baseline.
            let owner = format!(
                "mix-detail-owner-{session}-{revision}-{}",
                snapshot.model.key
            );
            let reset_button = route_text_button(
                "mix-detail-reset".into(),
                format!("Reset {name} stereo peak hold"),
                "Reset hold",
                false,
                [78., 22.],
                "Restart the peak hold and clip latch at the current measurement.".into(),
                t,
            )
            .focusable(false)
            .on_press(move |s: &mut Studio, tx: &mut Tx| {
                if session == s.session_id && revision == s.song.ctl.document_revision() {
                    reset(s, strip, tx);
                }
            });
            panel = panel.child(
                el().key(owner)
                    .size(78., 22.)
                    .absolute(x + 446., 5.)
                    .child(reset_button),
            );
        }
    }
    panel
}
