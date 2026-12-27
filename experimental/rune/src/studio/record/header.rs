//! Audio, MIDI and the project transport have independent clocks.
use super::{Length, Page, Palette, Phase, Studio, cancel, commit, controls};
use crate::midiin;
use crate::workspace_ui::transport_header::{
    self, ClockState, DriverState, InputSignal, RecordState, TransportAction, TransportHeaderHost,
    TransportModel,
};
use rune::{El, col};

#[cfg(test)]
#[path = "header_tests.rs"]
mod tests;

fn beats(ticks: i64) -> f64 {
    ticks as f64 / rizz_core::PPQ as f64
}

pub(super) fn configured_punch(s: &Studio) -> Option<(f64, f64)> {
    if s.record.settings.length != Length::PunchLoop {
        return None;
    }
    let (start, end) = s.song.doc().loop_range()?;
    Some((beats(start.get()), beats(end.get())))
}

fn displayed_punch(s: &Studio, phase: Phase) -> Option<(f64, f64)> {
    // Once admitted, the interval belongs to the take through finalization
    // and replacement. The loop may have moved on another page.
    if matches!(phase, Phase::Idle | Phase::Armed) && s.record.previous.is_none() {
        configured_punch(s)
    } else {
        s.record.punch
    }
}

fn key(s: &Studio) -> String {
    // A new take retires old controls even at the same tick on the same
    // input. Also retire them when a decision changes hands without a new
    // arm (e.g. both pending, then audio dismissed). Exclude telemetry.
    let audio = match s.record.take.phase() {
        Phase::Idle => "idle",
        Phase::Armed => "armed",
        Phase::Opening | Phase::Recording | Phase::Finalizing => "running",
        Phase::Ready => "ready",
        Phase::Unimportable => "recovery",
    };
    let midi = if s.midiin.input.recording() {
        "recording"
    } else if s.midiin.pending_notes().is_some() {
        "pending"
    } else {
        "idle"
    };
    format!(
        "record-{}-{}-{audio}-{midi}",
        s.session_id, s.record.generation
    )
}

// The shared header has one pair of decision buttons. Only offer a named
// target, never a choice inferred from the selected track or last input.
#[derive(Clone, Copy)]
enum Decision {
    Audio,
    Midi(usize),
}

fn decision(phase: Phase, recording_midi: bool, notes: Option<usize>) -> Option<Decision> {
    match phase {
        _ if recording_midi => None,
        Phase::Ready => Some(Decision::Audio),
        Phase::Idle | Phase::Armed => notes.map(Decision::Midi),
        _ => None,
    }
}

fn record_state(phase: Phase, beats_left: u8, passes: u16) -> RecordState {
    match phase {
        Phase::Idle => RecordState::Unarmed,
        Phase::Armed => RecordState::Armed,
        Phase::Opening => RecordState::Opening { beats_left },
        Phase::Recording => RecordState::Capturing,
        Phase::Finalizing => RecordState::Finalizing,
        Phase::Ready => RecordState::TakePending {
            take_label: if passes > 1 {
                format!("Audio pending · {passes} passes")
            } else {
                "Audio pending".into()
            },
        },
        Phase::Unimportable => RecordState::Unimportable,
    }
}

fn model(s: &Studio) -> TransportModel<Option<f64>> {
    let take = &s.record.take;
    let phase = take.phase();
    let cfg = &s.record.settings;
    let frame = s
        .frame
        .as_ref()
        .filter(|f| !s.lost && !f.device_lost && !f.status.fault_reset && f.status.sample_rate > 0);
    let clock = match frame {
        None => ClockState::Unavailable,
        Some(f) if f.status.playing => ClockState::Running {
            beats: beats(f.position_ticks),
        },
        Some(_) => ClockState::Stopped,
    };
    let driver = if s.lost {
        DriverState::Disconnected {
            reason: "audio unavailable".into(),
        }
    } else if s.null {
        DriverState::Silent
    } else {
        DriverState::Connected
    };
    let device = super::device_name(&s.record);
    let first = cfg.channel + 1;
    let route = if cfg.stereo {
        format!("stereo {first} + {}", first + 1)
    } else {
        format!("mono {first}")
    };
    // Trace bins are measured input maxima, clipped to unity for display.
    // Never substitute a master meter, empty history, or another phase.
    let input_signal = if phase == Phase::Recording {
        take.progress()
            .and_then(|(_, peaks)| peaks.last().copied())
            .map_or(InputSignal::NoMeasurement, |linear| InputSignal::Trace {
                linear,
            })
    } else {
        InputSignal::NoMeasurement
    };
    let recording_midi = s.midiin.input.recording();
    let notes = s.midiin.pending_notes();
    let record = match decision(phase, recording_midi, notes) {
        Some(Decision::Midi(n)) => RecordState::TakePending {
            take_label: format!("MIDI pending · {n} notes"),
        },
        _ if recording_midi => RecordState::Capturing,
        _ => record_state(phase, take.beats_left(), take.pass()),
    };
    let audio = match phase {
        Phase::Idle => "Audio input",
        Phase::Armed => "Audio armed",
        Phase::Opening => "Audio opening",
        Phase::Recording => "Audio recording",
        Phase::Finalizing => "Audio finalizing",
        Phase::Ready => "Audio pending",
        Phase::Unimportable => "Audio WAV recovery",
    };
    let midi = if recording_midi {
        Some("MIDI recording")
    } else {
        notes.map(|_| "MIDI pending")
    };
    let midi_only = midi.is_some() && phase == Phase::Idle;
    let input_label = match midi {
        Some(label) if midi_only => label.into(),
        Some(label) => format!("{label} · {audio} · {device} · {route}"),
        None => format!("{audio} · {device} · {route}"),
    };
    TransportModel {
        key: key(s),
        session: s.session_id.as_uuid().as_u64_pair().0,
        revision: s.song.ctl.document_revision(),
        clock,
        seconds: frame.map(|f| f.status.position_samples as f64 / f64::from(f.status.sample_rate)),
        record,
        driver,
        punch: displayed_punch(s, phase),
        count_in_bars: (cfg.count_bars > 0).then_some(u32::from(cfg.count_bars)),
        supports_punch: !midi_only,
        supports_count_in: !midi_only,
        input_label: Some(input_label),
        input_signal,
        // Capture has no monitor path. MIDI monitoring is a separate control.
        monitor_muted: false,
    }
}

fn available(s: &Studio) -> bool {
    s.page == Page::Record
        && s.welcome.is_none()
        && s.prompt.is_none()
        && !s.project_path.active()
        && !s.commands.is_open()
        && !s.dock.modal()
        && !s.menus.is_open()
        && !s.link.open
        && s.forge.replace.is_none()
        && s.tour.is_none()
}

impl TransportHeaderHost for Studio {
    fn transport_intent(&mut self, action: TransportAction) {
        let (target, session, revision) = match &action {
            TransportAction::Stop {
                key,
                session,
                revision,
            }
            | TransportAction::CommitTake {
                key,
                session,
                revision,
            }
            | TransportAction::DiscardTake {
                key,
                session,
                revision,
            } => (key, *session, *revision),
        };
        if !available(self)
            || session != self.session_id.as_uuid().as_u64_pair().0
            || revision != self.song.ctl.document_revision()
            || *target != key(self)
        {
            return;
        }
        let target = decision(
            self.record.take.phase(),
            self.midiin.input.recording(),
            self.midiin.pending_notes(),
        );
        match (action, target) {
            (TransportAction::Stop { .. }, _) => {
                // The audio writer delivers on poll. MIDI closes held notes
                // on its own clock and keeps its original placement tick.
                self.record.take.stop();
                let midi_notice = self.midiin.input.recording().then(|| {
                    midiin::stop(self);
                    std::mem::take(&mut self.notice)
                });
                self.stop_transport();
                if self.notice.is_empty()
                    && let Some(notice) = midi_notice
                {
                    self.notice = notice;
                }
            }
            (TransportAction::CommitTake { .. }, Some(Decision::Audio)) => commit(self),
            (TransportAction::DiscardTake { .. }, Some(Decision::Audio)) => cancel(self),
            (TransportAction::CommitTake { .. }, Some(Decision::Midi(_))) => midiin::commit(self),
            (TransportAction::DiscardTake { .. }, Some(Decision::Midi(_))) => midiin::discard(self),
            (_, None) => {}
        }
    }
}

pub(super) fn view(s: &Studio, p: &Palette, w: f32, h: f32) -> El {
    let model = model(s);
    let strip = transport_header::header(s, s.direction().tokens(), &model, (w - 24.).max(1.));
    // The strip remounts when the capture identity changes, e.g. when
    // Record disappears in favor of Stop. Meter/clock updates do not remount it.
    let identity = model.key.clone();
    let strip = strip.on_mount(move |s: &mut Studio, tx| {
        if available(s) && key(s) == identity {
            tx.focus_when_shown(format!("wui-tsp-{identity}-stop"), true);
        }
    });
    // Keep Stop above the scroll viewport. Allow room for the MIDI controls
    // and read-only timing review after the audio section, including when
    // its two columns stack.
    let width = w.max(456. * p.scale);
    let offset = super::section_offset(s.record.take.phase(), width < 860. * p.scale);
    let review_height = if width < 600. * p.scale { 872. } else { 772. };
    let height = (review_height + offset) * p.scale;
    let panel = controls(s, p, width, height)
        .key(format!("{}-controls-{}", model.key, model.revision))
        .min_w(width)
        .min_h(height);
    col()
        .size(w, h)
        .fill(p.panel)
        .child(col().w(w).padding(12.).child(strip))
        .child(
            col()
                .key("record-scroll")
                .w(w)
                .h(0.)
                .min_h(0.)
                .grow(1.)
                .scroll_xy()
                .child(panel),
        )
}
