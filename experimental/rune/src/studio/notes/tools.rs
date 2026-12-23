//! A single pending operation over the exact roll selection. The shared control
//! requests an entry; Studio owns the text, preview and single undo boundary.
use super::*;
use crate::workspace_ui::notes_toolbar::{
    self as ui, NotesToolbarAction as Action, NotesToolbarHost, TransformParam as Param, ValueState,
};
use anyhow::{Context, Result, ensure};
use rizzdaw_rune::controller::Grid;
use rune::{Key, TextEdit, TextStyle};

pub(super) const BUTTON: &str = "notes-transforms";
const INPUT: &str = "notes-transform-value";
const MODEL: &str = "selection";

pub(super) struct Draft {
    // The region supplies a real Cx even in the docked, context-free roll.
    region: rune::RetainedRegion,
    project: rizz_core::ProjectId,
    revision: u64,
    rate: u32,
    clip: Weak<Clip>,
    primary: usize,
    group: Vec<usize>,
    param: Option<Param>,
    edit: TextEdit,
}

pub(super) fn ready(s: &Studio) -> bool {
    !length::active(s)
        && s.notes.drag.is_none()
        && s.notes.create.is_none()
        && s.notes.stroke.is_none()
        && s.song.ctl.ensure_midi_batch_ready().is_ok()
}

pub(super) fn button(s: &Studio, p: &Palette, clip: &Arc<Clip>, primary: usize) -> El {
    let revision = s.song.ctl.document_revision();
    let project = s.session_id;
    let group = batch::indices(s, clip);
    let source = Arc::downgrade(clip);
    p.control(BUTTON, "Tools", 48., false, |_| {})
        .label("Selection transforms: velocity, gate and quantize strength")
        .disabled(!ready(s))
        .on_press(move |s: &mut Studio, tx: &mut Tx| {
            if let Some(clip) = source.upgrade()
                && project == s.session_id
                && revision == s.song.ctl.document_revision()
                && current(s).is_some_and(|c| Arc::ptr_eq(c, &clip))
                && selected_note_index(s, &clip) == Some(primary)
                && batch::indices(s, &clip) == group
            {
                open(s, tx);
            }
        })
}

pub(super) fn open(s: &mut Studio, tx: &mut Tx) {
    let Some(clip) = current(s) else { return };
    let Some(primary) = selected_note_index(s, clip) else {
        return;
    };
    let group = batch::indices(s, clip);
    if !ready(s)
        || s.notes
            .tools
            .as_ref()
            .is_some_and(|d| d.resolve(s).is_some())
        || !Controller::editable_midi_grid(&s.song.doc().tracks()[s.track], clip)
            .is_ok_and(|grid| group.iter().all(|&i| i < grid.notes.len()))
    {
        return;
    }
    s.notes.tools = Some(Draft {
        region: rune::RetainedRegion::new(),
        project: s.session_id,
        revision: s.song.ctl.document_revision(),
        rate: s.song.ctl.render_rate(),
        clip: Arc::downgrade(clip),
        primary,
        group,
        param: None,
        edit: TextEdit::default(),
    });
    tx.focus("wui-ntb-selection-velocity-entry", true);
    tx.instant();
}

impl Draft {
    fn resolve(&self, s: &Studio) -> Option<Arc<Clip>> {
        let clip = current(s)?;
        (self.project == s.session_id
            && self.revision == s.song.ctl.document_revision()
            && self.rate == s.song.ctl.render_rate()
            && ready(s)
            && Arc::ptr_eq(clip, &self.clip.upgrade()?)
            && selected_note_index(s, clip) == Some(self.primary)
            && batch::indices(s, clip) == self.group)
            .then(|| clip.clone())
    }

    fn plan(
        &self,
        s: &Studio,
        grid: &Grid,
        clip: &Clip,
        param: Param,
    ) -> Result<(u8, Vec<MidiNote>)> {
        let text = self.edit.text.trim();
        let number = if param == Param::Velocity {
            text
        } else {
            text.strip_suffix('%').unwrap_or(text).trim()
        };
        let value = number.parse::<u8>().context("Enter a whole number")?;
        let window = s.song.ctl.midi_window(clip);
        let notes = match param {
            Param::Velocity => {
                ensure!((1..=127).contains(&value), "Velocity must be 1–127");
                self.group
                    .iter()
                    .map(|&i| MidiNote {
                        velocity: value,
                        ..grid.notes[i]
                    })
                    .collect()
            }
            Param::Gate => grid.staccato_plan(&self.group, window, value)?,
            Param::QuantizeStrength => grid.quantize_plan(&self.group, window, value)?,
            _ => anyhow::bail!("Unsupported transform"),
        };
        Ok((value, notes))
    }
}

impl NotesToolbarHost for Studio {
    fn notes_toolbar_intent(&mut self, action: Action) {
        let Some(draft) = &self.notes.tools else {
            return;
        };
        let (key, session, revision) = match &action {
            Action::SubmitEntry {
                key,
                session,
                revision,
                ..
            }
            | Action::Reset {
                key,
                session,
                revision,
                ..
            }
            | Action::Cancel {
                key,
                session,
                revision,
            } => (key, *session, *revision),
        };
        if key != MODEL
            || session != draft.region.id()
            || revision != draft.revision
            || draft.resolve(self).is_none()
        {
            return;
        }
        let Some(draft) = &mut self.notes.tools else {
            return;
        };
        match action {
            Action::Cancel { .. } => self.notes.tools = None,
            Action::Reset { param, .. } if draft.param == Some(param) => {
                draft.param = None;
                draft.edit = TextEdit::default();
            }
            Action::SubmitEntry { param, text, .. }
                if matches!(
                    param,
                    Param::Velocity | Param::Gate | Param::QuantizeStrength
                ) =>
            {
                draft.param = Some(param);
                draft.edit = TextEdit::default();
                draft.edit.text = text;
                draft.edit.focus = draft.edit.text.len();
            }
            _ => {}
        }
    }
}

fn submit(s: &mut Studio, tx: &mut Tx, session: u64, param: Param) {
    let Some(draft) = &s.notes.tools else { return };
    if draft.region.id() != session || draft.param != Some(param) {
        return;
    }
    let Some(clip) = draft.resolve(s) else { return };
    let Ok(grid) = Controller::editable_midi_grid(&s.song.doc().tracks()[s.track], &clip) else {
        return;
    };
    let Ok((value, notes)) = draft.plan(s, &grid, &clip, param) else {
        return;
    };
    batch::edit_selection(s, &clip, |ctl, group| {
        ctl.ensure_midi_batch_ready()?;
        match param {
            Param::Velocity => {
                let changes = group
                    .iter()
                    .copied()
                    .zip(notes.iter().map(|n| n.velocity))
                    .collect::<Vec<_>>();
                ctl.set_note_velocities(&clip, &changes)
            }
            Param::Gate => ctl.staccato_notes(&clip, group, value).map(|_| ()),
            Param::QuantizeStrength => ctl.quantize_notes(&clip, group, value),
            _ => anyhow::bail!("Unsupported transform"),
        }
    });
    if s.notice.is_empty() {
        s.notes.tools = None;
        tx.focus("notes-grid", false);
    }
}

fn summarize(param: Param, notes: impl Iterator<Item = MidiNote>) -> String {
    let (label, value): (_, fn(MidiNote) -> i64) = match param {
        Param::Velocity => ("velocity", |n| i64::from(n.velocity)),
        Param::Gate => ("length ticks", |n| n.duration),
        _ => ("start ticks", |n| n.start),
    };
    let (lo, hi) = notes
        .map(value)
        .fold((i64::MAX, i64::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
    if lo == hi {
        format!("{label} {lo}")
    } else {
        format!("{label} {lo}–{hi}")
    }
}

pub(super) fn view(s: &Studio, p: &Palette, grid: &Grid, w: f32, h: f32) -> Option<El> {
    let draft = s.notes.tools.as_ref()?;
    let clip = draft.resolve(s)?;
    let first = grid.notes.get(draft.primary)?.velocity;
    let velocity = if draft
        .group
        .iter()
        .all(|&i| grid.notes.get(i).is_some_and(|n| n.velocity == first))
    {
        ValueState::Uniform(f32::from(first))
    } else {
        ValueState::Mixed
    };
    let gate = grid
        .length_limit(&draft.group, s.song.ctl.midi_window(&clip))
        .is_ok();
    let session = draft.region.id();
    let mut model = ui::NotesToolbarModel {
        key: MODEL.into(),
        note_count: draft.group.len() as u32,
        key_scale: Some(ui::KeyScale {
            root: pitch_class(grid.root).into(),
            scale: format!("{:?}", grid.scale),
        }),
        velocity,
        expression: ValueState::Unsupported,
        humanize: ValueState::Unsupported,
        humanize_seed: None,
        humanize_max_ticks: None,
        groove: ValueState::Unsupported,
        gate: if gate {
            ValueState::Uniform(100.)
        } else {
            ValueState::Unsupported
        },
        quantize_strength: ValueState::Uniform(0.),
        chord_inversion: ValueState::Unsupported,
        before_after: None,
        session,
        revision: draft.revision,
    };
    let mut hint = format!("{} notes · Tab to move · Esc cancels", draft.group.len());
    if let Some(param) = draft.param {
        hint = match param {
            Param::Velocity => "Set velocity 1–127".into(),
            Param::Gate => "Keep 1–99% of playable length".into(),
            _ => format!("Snap 1–100% · {} tick grid", grid.step),
        };
        if !draft.edit.text.is_empty() {
            match draft.plan(s, grid, &clip, param) {
                Ok((value, notes)) => {
                    let before = draft.group.iter().map(|&i| grid.notes[i]);
                    model.before_after = Some((
                        summarize(param, before),
                        summarize(param, notes.into_iter()),
                    ));
                    let setting = ValueState::Uniform(f32::from(value));
                    match param {
                        Param::Gate => model.gate = setting,
                        Param::QuantizeStrength => model.quantize_strength = setting,
                        _ => {}
                    }
                }
                Err(e) => hint = e.to_string(),
            }
        }
    }
    let width = w.clamp(120., 440.);
    let height = h.clamp(50., 310.);
    let inner = width - 20.;
    let shared = draft
        .region
        .view("notes-transform-shared", move |s: &Studio, cx| {
            ui::view(s, cx, s.direction().tokens(), &model, inner)
        })
        .w(inner);
    let mut panel = el()
        .key("notes-transform-panel")
        .role("dialog")
        .label("Transform selected notes")
        .modal_tx(true, move |s: &mut Studio, tx| {
            if s.notes
                .tools
                .as_ref()
                .is_some_and(|d| d.region.id() == session)
            {
                s.notes.tools = None;
                tx.focus("notes-toolbar", true);
            }
        })
        .on_key_preview(move |_: &mut Studio, ev, tx: &mut Tx| {
            if tx.text_focused()
                || ev.mods.cmd
                || ev.mods.ctrl
                || ev.mods.alt
                || ev.mods.logo
                || ev.mods.shift
            {
                return false;
            }
            let mut stops = vec![
                "wui-ntb-selection-velocity-entry",
                "wui-ntb-selection-velocity-reset",
            ];
            if gate {
                stops.extend([
                    "wui-ntb-selection-gate-articulation-entry",
                    "wui-ntb-selection-gate-articulation-reset",
                ]);
            }
            stops.extend([
                "wui-ntb-selection-quantize-strength-entry",
                "wui-ntb-selection-quantize-strength-reset",
                "notes-retrograde",
                "wui-ntb-selection-cancel",
            ]);
            let i = stops.iter().position(|&k| tx.focus_within(k)).unwrap_or(0);
            let next = match ev.key {
                Key::Down | Key::Right => (i + 1) % stops.len(),
                Key::Up | Key::Left => (i + stops.len() - 1) % stops.len(),
                Key::Home => 0,
                Key::End => stops.len() - 1,
                _ => return false,
            };
            tx.focus(stops[next], true);
            true
        })
        .size(width, height)
        .absolute((w - width) / 2., (h - height) / 2.)
        .fill(p.panel)
        .border(1., p.accent)
        .child(
            rune::col()
                .size(inner, height - 48.)
                .scroll(rune::ScrollSpec::default())
                .child(shared)
                .absolute(10., 40.),
        );
    let mut x = 10.;
    if let Some(param) = draft.param {
        panel = panel.child(
            el().key(format!("notes-transform-{param:?}"))
                .size(74., 24.)
                .absolute(x, 8.)
                .on_mount(|_: &mut Studio, tx| tx.focus(INPUT, false))
                .child(
                    rune::text_input(&draft.edit, TextStyle::new(12., 600.).mono().lh(15.))
                        .key(INPUT)
                        .label(format!("{hint} · Enter applies · Escape cancels"))
                        .single_line()
                        .size(74., 24.)
                        .padding(3.)
                        .fill(p.bg)
                        .color(p.ink)
                        .focus_ring(2., 1., p.accent)
                        .on_edit_opt(move |s: &mut Studio| {
                            let draft = s.notes.tools.as_mut()?;
                            (draft.region.id() == session && draft.param == Some(param))
                                .then_some(&mut draft.edit)
                        })
                        .on_submit(move |s: &mut Studio, tx| submit(s, tx, session, param)),
                ),
        );
        x += 84.;
    }
    let retro_w = 78.;
    let retro_x = (width - retro_w * p.scale - 10.).max(x + 4.);
    let hint_w = (retro_x - x - 6.).max(0.);
    let retro_btn = p
        .control("notes-retrograde", "Retrograde", retro_w, false, |_| {})
        .label("Retrograde selected notes within half-open clip source ticks [from, to) · Grid: X")
        .help("Mirror selected notes in time within explicit half-open clip source tick bounds")
        .on_press(move |s: &mut Studio, tx: &mut Tx| {
            let valid = s
                .notes
                .tools
                .as_ref()
                .is_some_and(|d| d.region.id() == session && d.resolve(s).is_some());
            if valid {
                s.notes.tools = None;
                length::retrograde_entry(s, tx);
                tx.instant();
            }
        })
        .absolute(retro_x, 8.);
    Some(
        panel
            .child(
                p.label(&hint, 12., 600., p.ink)
                    .key("notes-transform-hint")
                    .help(hint)
                    .size(hint_w, 22.)
                    .truncate()
                    .absolute(x, 12.),
            )
            .child(retro_btn),
    )
}
