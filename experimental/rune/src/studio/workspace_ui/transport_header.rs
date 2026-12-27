//! UIW313–324: Studio transport + record header. Passive per refresh —
//! every state is host truth, missing measurements explicit, unsupported
//! states suppressed by capability flags rather than rendered empty.
//! Intents carry session + revision so a stale change-of-session is
//! refused host-side, never applied.

use crate::design::{CAPTION, Tokens};
use rune::{Cx, El, Key, col, row, text};

/// 313/314 + stalled-clock fallback: the clock truth is exact — queued
/// play (counted in, not yet rolling) is never a running clock.
#[derive(Clone, Debug, PartialEq)]
pub enum ClockState {
    Unavailable,
    Stopped,
    Paused {
        beats: f64,
    },
    /// Queued — play was pressed, count-in in progress, clock NOT rolling.
    Queued {
        count_in_remaining: Option<u32>,
    },
    Running {
        beats: f64,
    },
    /// Fallback: clock should be rolling but frames stopped advancing —
    /// distinct from paused, actionable.
    Stalled {
        beats: f64,
    },
}

/// 315/320: armed is NOT capturing; a finished take waits for commit
/// explicitly.
#[derive(Clone, Debug, PartialEq)]
pub enum RecordState {
    Unarmed,
    Armed,
    Opening {
        beats_left: u8,
    },
    Capturing,
    Finalizing,
    Unimportable,
    /// Take complete, waiting for the host commit decision.
    TakePending {
        take_label: String,
    },
}

/// 318: no measured input vs measured silence — never conflated.
#[derive(Clone, Debug, PartialEq)]
pub enum InputSignal {
    NoMeasurement,
    MeasuredSilence,
    Live {
        peak_dbfs: f32,
    },
    /// The recorder exposes a binned, full-scale-clamped history, not a
    /// timestamped live meter. A zero bin is distinct from an empty trace.
    Trace {
        linear: f32,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum DriverState {
    Connected,
    Silent,
    /// 319: disconnection is actionable — the reason and next step.
    Disconnected {
        reason: String,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct TransportModel<Seconds = f64> {
    pub key: String,
    pub clock: ClockState,
    pub record: RecordState,
    /// 316: punch interval in beats + count-in bars — only if supplied.
    pub punch: Option<(f64, f64)>,
    pub count_in_bars: Option<u32>,
    /// 317: active input identity — exact device/channel label.
    pub input_label: Option<String>,
    pub input_signal: InputSignal,
    /// 321: monitor muted is DISTINCT from unarmed.
    pub monitor_muted: bool,
    pub driver: DriverState,
    /// Position in seconds for unit-bearing readback (323).
    pub seconds: Seconds,
    /// 324: capabilities — unsupported states are suppressed, never
    /// rendered as empty placeholders.
    pub supports_punch: bool,
    pub supports_count_in: bool,
    /// Session identity — stale change-of-session refusal.
    pub session: u64,
    pub revision: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TransportAction {
    /// 322: safe stop — always available, always the first keyboard target.
    Stop {
        key: String,
        session: u64,
        revision: u64,
    },
    CommitTake {
        key: String,
        session: u64,
        revision: u64,
    },
    DiscardTake {
        key: String,
        session: u64,
        revision: u64,
    },
}

pub trait TransportHeaderHost {
    fn transport_intent(&mut self, _action: TransportAction) {}
}

fn clock_text(clock: &ClockState) -> String {
    match clock {
        ClockState::Unavailable => "transport unavailable".to_owned(),
        ClockState::Stopped => "stopped".to_owned(),
        ClockState::Paused { beats } => format!("paused at {beats:.2} beats"),
        ClockState::Queued { count_in_remaining } => match count_in_remaining {
            Some(n) => format!("queued — count-in {n} remaining, clock not rolling"),
            None => "queued — clock not rolling".to_owned(),
        },
        ClockState::Running { beats } => format!("playing {beats:.2} beats"),
        ClockState::Stalled { beats } => {
            format!("stalled at {beats:.2} beats — clock not advancing")
        }
    }
}

pub fn view<S: TransportHeaderHost + 'static>(
    s: &S,
    _cx: &mut Cx<S>,
    t: Tokens,
    model: &TransportModel,
    width: f32,
) -> El {
    header(s, t, model, width)
}

/// Hosts without a view context can also supply an absent clock reading.
pub fn header<S: TransportHeaderHost + 'static>(
    _s: &S,
    t: Tokens,
    model: &TransportModel<impl Copy + Into<Option<f64>>>,
    width: f32,
) -> El {
    let key = format!("wui-tsp-{}", model.key);
    let revision = model.revision;
    let session = model.session;
    let pkey = model.key.clone();

    let record_text = match &model.record {
        RecordState::Unarmed => "unarmed".to_owned(),
        RecordState::Armed => "armed — not capturing".to_owned(),
        RecordState::Opening { beats_left: 0 } => "opening input".to_owned(),
        RecordState::Opening { beats_left } => format!("count-in · {beats_left} beats left"),
        RecordState::Capturing => "capturing".to_owned(),
        RecordState::Finalizing => "finalizing audio".to_owned(),
        RecordState::Unimportable => "No clips added · Check WAV recovery".to_owned(),
        RecordState::TakePending { take_label } => format!("Review · {take_label}"),
    };
    let input_text = match &model.input_signal {
        InputSignal::NoMeasurement => "no measured input".to_owned(),
        InputSignal::MeasuredSilence => "measured silence".to_owned(),
        InputSignal::Live { peak_dbfs } => format!("input peak {peak_dbfs:+.1} dBFS"),
        InputSignal::Trace { linear } if !linear.is_finite() || *linear < 0. => {
            "no measured input".to_owned()
        }
        InputSignal::Trace { linear: 0. } => "last bin: measured silence".to_owned(),
        InputSignal::Trace { linear } if *linear >= 1. => "last bin: ≥0 dBFS".to_owned(),
        InputSignal::Trace { linear } => format!("last bin: {:+.1} dBFS", 20. * linear.log10()),
    };
    let clock = clock_text(&model.clock);
    let seconds: Option<f64> = model.seconds.into();
    let seconds =
        seconds.filter(|v| v.is_finite() && !matches!(model.clock, ClockState::Unavailable));
    let time = seconds.map_or_else(String::new, |v| format!(" · {v:.1} s"));
    let spoken = seconds.map_or_else(String::new, |v| format!(", {v:.1} seconds"));

    let mut root = col()
        .key(key.clone())
        .w(width)
        .role("group")
        .label(format!(
            "transport — {clock}, {record_text}{spoken}{}{}",
            if model.monitor_muted {
                ", monitor muted"
            } else {
                ""
            },
            match model.driver {
                DriverState::Disconnected { .. } => ", driver disconnected",
                DriverState::Silent => ", silent driver",
                DriverState::Connected => "",
            },
        ))
        .gap(2.0);

    // First focus target, even while a take is waiting. Scope the row to
    // prevent a held press from following a replacement session/revision.
    let mut controls = row()
        .key(format!("{key}-actions-{session}-{revision}"))
        .gap(6.)
        .child(button::<S>(
            t,
            format!("{key}-stop"),
            "Stop",
            "stop — safe transport stop",
            62.,
            TransportAction::Stop {
                key: pkey.clone(),
                session,
                revision,
            },
        ));
    if matches!(model.record, RecordState::TakePending { .. }) {
        controls = controls
            .child(button::<S>(
                t,
                format!("{key}-commit"),
                "Keep take",
                "keep take",
                100.,
                TransportAction::CommitTake {
                    key: pkey.clone(),
                    session,
                    revision,
                },
            ))
            .child(button::<S>(
                t,
                format!("{key}-discard"),
                "Discard take",
                "discard take",
                100.,
                TransportAction::DiscardTake {
                    key: pkey,
                    session,
                    revision,
                },
            ));
    }
    root = root.child(controls);

    // 313/314/323: clock state + unit-bearing time.
    root = root.child(
        text(format!("{clock}{time}"))
            .w(width)
            .truncate()
            .font(CAPTION)
            .color(match model.clock {
                ClockState::Running { .. } => t.accent,
                ClockState::Stalled { .. } => t.danger,
                _ => t.text,
            })
            .key(format!("{key}-clock")),
    );

    // 315/320/321: record state + monitor distinction.
    root = root.child(
        text(format!(
            "{record_text}{}",
            if model.monitor_muted {
                " · monitor muted"
            } else {
                ""
            },
        ))
        .font(CAPTION)
        .w(width)
        .truncate()
        .color(if matches!(model.record, RecordState::Capturing) {
            t.danger
        } else {
            t.text
        })
        .key(format!("{key}-record")),
    );

    // 316/324: punch + count-in — only when supported AND supplied.
    let punch = model.punch.filter(|_| model.supports_punch);
    let count = model.count_in_bars.filter(|_| model.supports_count_in);
    if punch.is_some() || count.is_some() {
        let mut timing = row().w(width).gap(8.);
        if let Some((start, end)) = punch {
            timing = timing.child(
                text(format!("punch {start:.1}–{end:.1} beats"))
                    .font(CAPTION)
                    .truncate()
                    .color(t.secondary)
                    .key(format!("{key}-punch")),
            );
        }
        if let Some(bars) = count {
            timing = timing.child(
                text(format!("count-in {bars} bars"))
                    .font(CAPTION)
                    .color(t.secondary)
                    .key(format!("{key}-countin")),
            );
        }
        root = root.child(timing);
    }

    // 317/318: input identity + measurement truth.
    if let Some(label) = &model.input_label {
        let line = format!("{input_text} — {label}");
        root = root.child(
            text(line.clone())
                .w(width)
                .truncate_middle()
                .label(line.clone())
                .help(line)
                .font(CAPTION)
                .color(t.text)
                .key(format!("{key}-input")),
        );
    }

    // 319: driver disconnection actionable.
    let warning = match &model.driver {
        DriverState::Disconnected { reason } => Some(format!(
            "driver disconnected: {reason} — reconnect or choose another output"
        )),
        DriverState::Silent => {
            Some("Silent driver · select live audio in Settings to record".to_owned())
        }
        DriverState::Connected => None,
    };
    if let Some(warning) = warning {
        root = root.child(
            text(warning)
                .w(width)
                .wrap()
                .font(CAPTION)
                .color(t.danger)
                .key(format!("{key}-driver")),
        );
    }

    root
}

fn button<S: TransportHeaderHost + 'static>(
    t: Tokens,
    key: String,
    face: &'static str,
    label: &'static str,
    width: f32,
    action: TransportAction,
) -> El {
    let keyboard = action.clone();
    row()
        .key(key)
        .size(width, 26.)
        .role("button")
        .focusable(true)
        .label(label)
        .center()
        .fill(t.raised)
        .hover_fill(t.stroke)
        .radius(t.control_radius)
        .focus_ring(2., -2., t.accent)
        .child(text(face).font(CAPTION).color(t.text))
        .on_press(move |s: &mut S, tx: &mut rune::Tx| {
            s.transport_intent(action.clone());
            tx.instant();
        })
        .on_key(move |s: &mut S, ev, tx| {
            if ev.mods != rune::Mods::NONE
                || !(ev.key == Key::Enter || matches!(&ev.key, Key::Text(k) if k == " "))
            {
                return false;
            }
            if !tx.key_repeat() {
                s.transport_intent(keyboard.clone());
                tx.instant();
            }
            true
        })
}

// 324 adapter example — suppressing unsupported states:
//
//   transport_header::view(s, cx, t, &TransportModel {
//       clock: host.clock(), record: host.record_state(),
//       punch: if caps.punch { host.punch() } else { None },
//       count_in_bars: if caps.count_in { host.count_in() } else { None },
//       supports_punch: caps.punch, supports_count_in: caps.count_in,
//       input_label: host.active_input(), input_signal: host.signal(),
//       monitor_muted: host.monitor_muted(), driver: host.driver(),
//       seconds: host.position_seconds(),
//       session: host.session_id(), revision: host.revision(), ..
//   }, width)
// Unsupported capabilities never mount rows — nothing empty is rendered.
