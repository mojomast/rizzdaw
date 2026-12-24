//! One Mix Map breakpoint, pinned to the bank cursor and the tick at open.
//! The shared panel owns the apply/reset actions; only Studio edits the lane.
use super::*;
use crate::workspace_ui::{
    automation_precision::{
        self as shared, AutomationPrecisionAction as Intent, AutomationPrecisionHost,
        AutomationPrecisionModel, RecordingState,
    },
    automation_strip::PointValueKind as Kind,
};
use rizz_engine::mix::Point;
use rizzdaw_rune::controller::routing::MixAutomationLane as Lane;

const FIELD: &str = "mix-point-value";
const KEY: &str = "mix-point";
const LANES: [(Lane, &str); 3] = [
    (Lane::Volume, "Gain offset · dB"),
    (Lane::Pan, "Pan offset · −1…1"),
    (Lane::Filter, "Low-pass · Hz"),
];

#[derive(Default)]
pub(super) struct State {
    generation: u64,
    edit: Option<Edit>,
    retired: TextEdit,
    panel: rune::RetainedRegion,
}

struct Edit {
    binding: precision::Binding,
    track: TrackId,
    revision: u64,
    tick: i64,
    patch: v2::Patch,
    lane: Lane,
    draft: TextEdit,
    error: Option<String>,
}

impl Edit {
    fn point(&self) -> Option<Point> {
        let points = match self.lane {
            Lane::Volume => &self.patch.volume,
            Lane::Pan => &self.patch.pan,
            Lane::Filter => &self.patch.cutoff,
        };
        points
            .binary_search_by_key(&self.tick, |p| p.tick)
            .ok()
            .map(|i| points[i])
    }

    fn id(&self, s: &Studio) -> String {
        format!(
            "{}-{}-{:?}-{}",
            s.session_id, self.track, self.lane, self.tick
        )
    }

    fn kind(&self) -> Kind {
        match self.lane {
            Lane::Volume => Kind::Db,
            Lane::Pan => Kind::Plain,
            Lane::Filter => Kind::Hz,
        }
    }

    fn parse(&self, text: &str) -> Result<f32, &'static str> {
        let text = text.trim().replace('−', "-");
        // The native frequency parser scales kHz and also accepts lowercase units.
        if self.lane == Lane::Filter {
            return Parameter::Frequency
                .parse(&text)
                .map_err(|_| "Enter 20 Hz to 20 kHz");
        }
        let (lo, hi) = self.lane.range();
        shared::parse_within_bounds(self.kind(), &text, lo, hi)
    }

    fn unavailable(&self, s: &Studio) -> Option<&'static str> {
        if !self.binding.current(s) {
            Some("Mixer changed · close and reopen Point")
        } else if s.lost || s.frame.as_ref().is_some_and(|f| f.device_lost) {
            Some("Reconnect the audio device in Settings")
        } else if group::busy(s)
            || s.song.ctl.undo_stack().in_gesture()
            || s.song.ctl.plugin_changes_pending()
        {
            Some("Finish the current gesture or automation pass first")
        } else {
            None
        }
    }
}

fn cursor(s: &Studio) -> Option<MixerStrip> {
    resolve_mixer_cursor(s, &bank::Projection::for_view(s).order)
}

pub(super) fn counts(patch: &v2::Patch) -> [usize; 3] {
    [patch.volume.len(), patch.pan.len(), patch.cutoff.len()]
}

pub(super) fn trigger(s: &Studio, points: Option<[usize; 3]>, t: Tokens) -> El {
    let strip = cursor(s);
    let total = points.unwrap_or_default().iter().sum::<usize>();
    let help = match points {
        Some([gain, pan, filter]) => format!(
            "Stored points · Gain {gain} · Pan {pan} · Low-pass {filter}. Edit offsets or low-pass at tick {}. Base gain and pan stay fixed.",
            s.position.max(0)
        ),
        None if matches!(strip, Some(MixerStrip::Track(_))) => {
            "Mix Map unavailable · check the channel routing data".to_owned()
        }
        None => "Select a channel or bus · Master has no Mix Map lane".to_owned(),
    };
    let session = s.session_id;
    let revision = s.song.ctl.document_revision();
    route_text_button(
        "mix-point-open".into(),
        format!("Mix Map automation point (P) · {help}"),
        match total {
            0 => "Point · P".to_owned(),
            1..=999 => format!("Auto {total} · P"),
            _ => "Auto 999+ · P".to_owned(),
        },
        total > 0,
        [76., 24.],
        help,
        t,
    )
    .focusable(false)
    .on_press(move |s: &mut Studio, tx: &mut Tx| {
        if s.session_id == session
            && s.song.ctl.document_revision() == revision
            && cursor(s) == strip
        {
            open(s, tx);
        }
    })
}

pub(super) fn open(s: &mut Studio, tx: &mut Tx) {
    if s.mix.point.edit.is_some() {
        return;
    }
    let Some(MixerStrip::Track(track)) = cursor(s) else {
        s.notice = "Select a channel or bus · Master has no Mix Map lane".into();
        return;
    };
    if s.song.ctl.extensions().newer_schema.is_some() {
        s.notice = "Read-only project · open in a compatible version to edit automation".into();
        return;
    }
    match s.song.ctl.track_locked(track) {
        Ok(false) => (),
        Ok(true) => {
            s.notice = "Unlock this channel to edit Mix Map automation".into();
            return;
        }
        Err(error) => {
            s.notice = error.to_string();
            return;
        }
    }
    let Some(owner) = s.song.doc().track(track) else {
        return;
    };
    let patch = match v2::Patch::read(owner) {
        Ok(p) => p,
        Err(reason) => {
            s.notice = reason;
            return;
        }
    };
    let edit = Edit {
        binding: precision::Binding::capture(s, Target::Volume(Some(track))),
        track,
        revision: s.song.ctl.document_revision(),
        tick: s.position.max(0),
        patch,
        lane: if s.mix.control_row == MixerControlRow::Pan {
            Lane::Pan
        } else {
            Lane::Volume
        },
        draft: TextEdit::default(),
        error: None,
    };
    if let Some(reason) = edit.unavailable(s) {
        s.notice = reason.into();
        return;
    }
    s.mix.point.generation = s.mix.point.generation.wrapping_add(1);
    s.mix.point.edit = Some(edit);
    tx.focus(FIELD, false);
    tx.instant();
}

impl AutomationPrecisionHost for Studio {
    fn automation_precision_intent(&mut self, action: Intent) {
        let (key, id, text, session, revision) = match action {
            Intent::SubmitText {
                key,
                param_id,
                text,
                session,
                revision,
            } => (key, param_id, Some(text), session, revision),
            Intent::Reset {
                key,
                param_id,
                session,
                revision,
            } => (key, param_id, None, session, revision),
        };
        let Some(edit) = &self.mix.point.edit else {
            return;
        };
        if key != KEY
            || session != self.mix.point.generation
            || revision != edit.revision
            || revision != self.song.ctl.document_revision()
            || id != edit.id(self)
            || edit.unavailable(self).is_some()
        {
            return;
        }
        let old = edit.point();
        let value = match text {
            Some(text) if text == edit.draft.text => edit.parse(&text),
            None if edit.lane != Lane::Filter && old.is_some() => Ok(0.),
            _ => return,
        };
        let (track, lane, tick) = (edit.track, edit.lane, edit.tick);
        let error = match value {
            Err(message) => message.to_owned(),
            Ok(value) => {
                self.run(|ctl| {
                    ctl.edit_mix_automation(track, lane, old, Some(Point { tick, value }))
                });
                if self.notice.is_empty() {
                    self.mix.point.edit = None;
                    return;
                }
                self.notice.clone()
            }
        };
        if let Some(edit) = &mut self.mix.point.edit {
            edit.error = Some(error);
        }
    }
}

fn close(s: &mut Studio, generation: u64, tx: &mut Tx) {
    if s.mix.point.generation == generation {
        s.mix.point.edit = None;
        tx.focus("mix-bank", false);
        tx.instant();
    }
}

pub(super) fn editor(s: &Studio, w: f32, h: f32, t: Tokens) -> Option<El> {
    let state = &s.mix.point;
    let edit = state.edit.as_ref()?;
    let generation = state.generation;
    let width = (w - 8.).clamp(1., 460.);
    let inner = (width - 20.).max(1.);
    let height = (h - 8.).clamp(1., 262.);
    let name = s
        .song
        .doc()
        .track(edit.track)
        .map_or("Missing channel", |t| t.name());
    let title = format!("Mix Map · tick {} · {name}", edit.tick);
    let mut dialog = el()
        .key(format!("mix-point-dialog-{}-{generation}", s.session_id))
        .role("dialog")
        .label(title.clone())
        .focus_return("mix-bank")
        .modal_tx(true, move |s: &mut Studio, tx| close(s, generation, tx))
        .size(width, height)
        .absolute((w - width) / 2., (h - height) / 2.)
        .fill(t.raised)
        .border(1., t.stroke)
        .radius(6.)
        .child(
            text(title)
                .font(LABEL)
                .color(t.text)
                .w((inner - 68.).max(1.))
                .truncate_fade()
                .absolute(10., 9.),
        )
        .child(
            route_text_button(
                "mix-point-close".into(),
                "Close point editor".into(),
                "Close",
                false,
                [60., 24.],
                "Escape cancels".into(),
                t,
            )
            .on_press(move |s: &mut Studio, tx: &mut Tx| close(s, generation, tx))
            .absolute(width - 70., 5.),
        );
    if let Some(reason) = edit.unavailable(s) {
        let retired = rune::text_input(&edit.draft, NUMBER)
            .key(FIELD)
            .single_line()
            .read_only(true)
            .label(format!(
                "Retired point entry at tick {} · {reason}",
                edit.tick
            ))
            .size(inner, 26.)
            .padding(3.)
            .color(t.secondary)
            .fill(t.background)
            .border(1., t.stroke)
            .on_edit(move |s: &mut Studio| &mut s.mix.point.retired);
        return Some(
            dialog
                .child(
                    text(reason)
                        .key("mix-point-unavailable")
                        .role("alert")
                        .font(CAPTION)
                        .color(t.warning)
                        .w(inner)
                        .absolute(10., 38.),
                )
                .child(
                    el().key("mix-point-retired-entry")
                        .size(inner, 26.)
                        .child(retired)
                        .absolute(10., 60.),
                ),
        );
    }
    let mut body = el().size(inner, 222.);
    let lane_w = ((inner - 8.) / 3.).max(1.);
    for (i, (lane, label)) in LANES.into_iter().enumerate() {
        let button = route_text_button(
            format!("mix-point-lane-{i}"),
            label.into(),
            label,
            lane == edit.lane,
            [lane_w, 24.],
            "Change lane and discard unapplied text".into(),
            t,
        )
        .on_press(move |s: &mut Studio, tx: &mut Tx| {
            let state = &mut s.mix.point;
            if state.generation != generation {
                return;
            }
            let Some(edit) = &mut state.edit else { return };
            if edit.lane != lane {
                state.generation = generation.wrapping_add(1);
                edit.lane = lane;
                edit.draft = TextEdit::default();
                edit.error = None;
            }
            tx.focus(FIELD, false);
            tx.instant();
        });
        body = body.child(button.absolute(i as f32 * (lane_w + 4.), 0.));
    }
    let value = edit.point().map(|p| p.value);
    let (label, unit, hint) = match edit.lane {
        Lane::Volume => (
            "Gain offset",
            " dB",
            "Linear offset · base gain stays fixed",
        ),
        Lane::Pan => ("Pan offset", "", "Linear offset · −1 left, +1 right"),
        Lane::Filter => ("Low-pass", " Hz", "Log sweep · enter Hz or kHz"),
    };
    // The shared readout rounds for display. Show the exact stored value too;
    // an interpolated playhead value is never presented as a stored point.
    let operation = value.map_or_else(|| "Add point".to_owned(), |v| format!("Replace {v}{unit}"));
    let [gain, pan, filter] = counts(&edit.patch);
    let count = match edit.lane {
        Lane::Volume => gain,
        Lane::Pan => pan,
        Lane::Filter => filter,
    };
    let description = format!("{operation} · {count} stored · {hint}");
    let mut status = text(description.clone())
        .font(CAPTION)
        .color(t.secondary)
        .help_when_truncated(description.clone());
    if let Some(reason) = &edit.error {
        status = text(reason.clone())
            .key("mix-point-error")
            .role("alert")
            .font(CAPTION)
            .color(t.danger)
            .help(reason.clone());
    }
    let param_id = edit.id(s);
    let revision = edit.revision;
    let field = rune::text_input(&edit.draft, NUMBER)
        .key(FIELD)
        .single_line()
        .autofocus()
        .label(format!("{label} at tick {} · {description}", edit.tick))
        .size(inner, 26.)
        .padding(3.)
        .color(t.text)
        .fill(t.background)
        .border(1., t.stroke)
        .focus_ring(2., 1., t.accent)
        .on_edit(move |s: &mut Studio| {
            let state = &mut s.mix.point;
            if state.generation == generation
                && let Some(edit) = &mut state.edit
            {
                &mut edit.draft
            } else {
                &mut state.retired
            }
        })
        .on_input_change(move |s: &mut Studio, _| {
            if s.mix.point.generation == generation
                && let Some(edit) = &mut s.mix.point.edit
            {
                edit.error = None;
            }
        })
        .on_submit(move |s: &mut Studio, tx| {
            let Some(edit) = &s.mix.point.edit else {
                return;
            };
            s.automation_precision_intent(Intent::SubmitText {
                key: KEY.into(),
                param_id: param_id.clone(),
                text: edit.draft.text.clone(),
                session: generation,
                revision,
            });
            if s.mix.point.edit.is_none() {
                tx.focus("mix-bank", false);
            }
            tx.instant();
        });
    let (min, max) = edit.lane.range();
    let default_value = (value.is_some() && edit.lane != Lane::Filter).then_some(0.);
    let model = AutomationPrecisionModel {
        key: KEY.into(),
        param_id: edit.id(s),
        label: format!("{label} point at tick {}", edit.tick),
        kind: edit.kind(),
        current_value: value,
        pending_text: (!edit.draft.text.is_empty()).then(|| edit.draft.text.clone()),
        min,
        max,
        default_value,
        supports_reset: default_value.is_some(),
        missing_target: None,
        shape: None,
        overlapping_selections: vec![],
        recording: RecordingState::Unavailable {
            reason: "Manual point entry only".into(),
        },
        supports_recording: false,
        // A source freeze leaves the downstream mixer and its lanes live.
        frozen: None,
        stale_host: false,
        slow_drag: false,
        session: generation,
        revision,
    };
    let panel = state.panel.view("mix-point-panel", move |s: &Studio, cx| {
        shared::view(s, cx, t, &model, inner)
    });
    body = body
        .child(field.absolute(0., 30.))
        .child(status.w(inner).truncate_fade().absolute(0., 60.))
        .child(panel.size(inner, 140.).absolute(0., 81.));
    dialog = dialog.child(
        el().key("mix-point-scroll")
            .size(inner, (height - 40.).max(1.))
            .scroll(ScrollSpec::default())
            .child(body)
            .absolute(10., 34.),
    );
    Some(dialog)
}

#[cfg(all(test, feature = "workspace-experimental"))]
mod tests {
    use super::super::{MixerControlRow, MixerStrip, view};
    use crate::Studio;
    use rizz_engine::mix::Point;
    use rizzdaw_rune::controller::routing::MixAutomationLane as Lane;
    use rune::{Env, Key, KeyEvent, Runtime};

    fn key(rt: &mut Runtime<Studio>, key: Key) {
        let event = KeyEvent::from(key);
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
    }

    #[test]
    fn point_edit_refuses_stale_enter_after_undo_to_same_arc() -> anyhow::Result<()> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let song = crate::score::Score::load(&path, true)?;
        let mut rt = Runtime::new(
            Studio::new(song),
            |s: &Studio, _: &mut rune::Cx<Studio>| view(s, 1100.0, 430.0),
            (1100.0, 430.0),
            Env::new(true, 1.),
        );
        let id = rt.state.song.doc().tracks()[0].id();
        rt.state.mix.cursor = Some(MixerStrip::Track(id));
        rt.state.mix.control_row = MixerControlRow::Pan;
        rt.state.position = 120;
        rt.state.song.ctl.edit_mix_automation(
            id,
            Lane::Pan,
            None,
            Some(Point {
                tick: 120,
                value: -0.5,
            }),
        )?;
        rt.frame(0.);
        rt.click("mix-point-open");
        rt.frame(0.016);
        rt.paste("-0.75");
        let reset = rt.state.song.doc().clone();
        rt.state.song.ctl.set_mute(id, true)?;
        assert!(rt.state.song.ctl.undo()?);
        key(&mut rt, Key::Enter);
        assert!(std::sync::Arc::ptr_eq(&reset, rt.state.song.doc()));
        assert!(rt.find("mix-point-unavailable").is_some());
        assert!(rt.state.song.ctl.redo()?);
        Ok(())
    }
}
