//! UIW107/108: the shared exact-entry session owns the editable text. The
//! mixer owns physical dB validation, routing identity and composite focus.
use super::*;
use crate::workspace_ui::exact_entry::{
    ExactEntryAction as Action, ExactEntryHost, ExactEntryIntent as Intent, ExactEntryModel,
    ExactEntryUi, dispatch_exact_entry,
};

#[derive(Default)]
pub(super) struct State {
    pub ui: ExactEntryUi,
    pub model: Option<ExactEntryModel>,
    // Rune may still request a writable buffer during a focus-off transition.
    // Never hand an old widget the replacement session's live draft.
    retired: TextEdit,
    reply: Option<Intent>,
}

impl ExactEntryHost for State {
    fn exact_entry_ui(&self, key: &str) -> Option<&ExactEntryUi> {
        self.exact_entry_model(key).map(|_| &self.ui)
    }
    fn exact_entry_ui_mut(&mut self, key: &str) -> Option<&mut ExactEntryUi> {
        self.exact_entry_model(key)?;
        Some(&mut self.ui)
    }
    fn exact_entry_model(&self, key: &str) -> Option<&ExactEntryModel> {
        self.model.as_ref().filter(|model| model.key == key)
    }
    fn emit_exact_entry(&mut self, intent: Intent) {
        self.reply = Some(intent);
    }
}

pub(super) fn begin(s: &mut Studio, strip: &RoutingStrip, index: usize, seed: &str) -> bool {
    let Some(slot) = strip.sends.get(index) else {
        return false;
    };
    let entry = format!("send-gain-{}-{}", strip.track, slot.target);
    let revision = s.song.ctl.document_revision();
    if strip.revision != revision {
        return false;
    }
    let state = &mut s.mix.send_entry;
    state.model = Some(ExactEntryModel {
        key: entry.clone(),
        label: sends::gain_label(strip, *slot),
        current_text: seed.to_owned(),
        parse_error: None,
        revision: strip.revision,
    });
    dispatch_exact_entry(state, Action::Begin { entry, revision });
    state.ui.draft.anchor = 0;
    state.ui.draft.focus = state.ui.draft.text.len();
    state.ui.active
}

#[derive(Clone, Copy)]
pub(super) enum Finish {
    Submit,
    Escape,
    Blur,
}

pub(super) fn clear_error(s: &mut Studio) {
    let clear = s
        .mix
        .send_entry
        .model
        .as_ref()
        .is_some_and(|model| model.parse_error.as_deref() == Some(s.notice.as_str()));
    if let Some(model) = &mut s.mix.send_entry.model {
        model.parse_error = None;
    }
    if clear {
        s.notice.clear();
    }
}

fn close_inconsistent(
    s: &mut Studio,
    target: RoutingTarget,
    generation: u64,
    how: Finish,
    tx: &mut Tx,
) {
    if s.mix.send_entry.ui.session_seq == generation
        && s.mix
            .routing_entry
            .as_ref()
            .is_some_and(|entry| entry.target == target)
    {
        s.mix.send_entry.ui.active = false;
        s.mix.routing_entry = None;
        if !matches!(how, Finish::Blur) {
            tx.focus("mix-bank", false);
        }
    }
}

pub(super) fn finish(
    s: &mut Studio,
    target: RoutingTarget,
    generation: u64,
    how: Finish,
    tx: &mut Tx,
) {
    let RoutingTarget::SendLevel { track, index } = target else {
        return;
    };
    let verified = (|| {
        let entry = s
            .mix
            .routing_entry
            .as_ref()
            .filter(|entry| entry.target == target)?;
        let binding = entry.send.as_ref()?;
        let strip = routing_strip(s, track)?;
        if binding.matches(s, &strip, index) {
            return Some((strip, None));
        }
        binding
            .draft_refreshed(s, &strip, index)
            .map(|binding| (strip, Some(binding)))
    })();
    let Some((strip, refresh)) = verified else {
        if s.mix.send_entry.ui.session_seq == generation && !matches!(how, Finish::Blur) {
            s.notice = sends::STALE.into();
        }
        close_inconsistent(s, target, generation, how, tx);
        return;
    };
    if let Some(binding) = refresh
        && let Some(entry) = s.mix.routing_entry.as_mut()
    {
        entry.send = Some(binding);
    }
    let Some(entry) = s
        .mix
        .send_entry
        .model
        .as_ref()
        .map(|model| model.key.clone())
    else {
        close_inconsistent(s, target, generation, how, tx);
        return;
    };
    let state = &mut s.mix.send_entry;
    let action = match how {
        Finish::Submit => Action::Submit { entry, generation },
        Finish::Escape | Finish::Blur => Action::Cancel { entry, generation },
    };
    dispatch_exact_entry(state, action);
    let Some(reply) = state.reply.take() else {
        close_inconsistent(s, target, generation, how, tx);
        return;
    };
    clear_error(s);
    if let Intent::SubmitText { text, .. } = reply {
        let result = if s
            .mix
            .routing_controls
            .borrow()
            .get(&target)
            .is_some_and(Control::active)
        {
            Err(EntryError::Busy)
        } else {
            Parameter::SendLevel.parse(&text)
        };
        let error = match result {
            Err(EntryError::Invalid) => {
                Some("Enter a number with an optional dB suffix".to_owned())
            }
            Err(EntryError::OutsideRange) => {
                Some("Send gain must be between −60 and +6 dB".to_owned())
            }
            Err(EntryError::Busy) => Some("Finish the active adjustment first".to_owned()),
            Ok(db) => {
                let slot = strip.sends[index];
                if slot.db == db || sends::apply(s, &strip, index, sends::Edit::Gain(db)) {
                    None
                } else if s.notice.is_empty() {
                    Some(sends::STALE.into())
                } else {
                    Some(s.notice.clone())
                }
            }
        };
        if let Some(message) = error {
            if let Some(model) = &mut s.mix.send_entry.model {
                model.parse_error = Some(message.clone());
            }
            s.notice = message;
            tx.focus(routing_entry_key(target), false);
            return;
        }
    }
    s.mix.send_entry.ui.active = false;
    s.mix.routing_entry = None;
    if !matches!(how, Finish::Blur) {
        tx.focus("mix-bank", false);
        tx.scroll_into_view(target.control_key());
    }
}

// The 32 pt gain cell can disappear entirely when a floating mixer shrinks
// into the compact dock. Keep the same input mounted across that transition.
pub(super) fn overlay(s: &Studio, w: f32, h: f32, t: Tokens) -> Option<El> {
    let entry = s.mix.routing_entry.as_ref()?;
    entry.send.as_ref()?;
    let target = entry.target;
    let state = &s.mix.send_entry;
    let model = state.model.as_ref()?;
    let generation = state.ui.session_seq;
    let width = (w - 12.).clamp(1., 308.);
    let inner = (width - 20.).max(1.);
    let height = 90.;
    let field = routing_input_face(
        &state.ui.draft,
        target,
        inner,
        28.,
        model.label.clone(),
        model.parse_error.as_deref(),
        t,
    )
    .on_edit(move |s: &mut Studio| {
        if !s.mix.send_entry.ui.active || s.mix.send_entry.ui.session_seq != generation {
            return &mut s.mix.send_entry.retired;
        }
        &mut s.mix.send_entry.ui.draft
    })
    // on_edit is a buffer accessor, also called for caret and focus queries.
    // A rejected submit must stay visible until the user changes the text.
    .on_input_change(move |s: &mut Studio, _| {
        if s.mix.send_entry.ui.active && s.mix.send_entry.ui.session_seq == generation {
            clear_error(s);
        }
    })
    .on_submit(move |s: &mut Studio, tx| finish(s, target, generation, Finish::Submit, tx))
    .on_focus_change(move |s: &mut Studio, focused, tx| {
        if let Some(entry) = s
            .mix
            .routing_entry
            .as_mut()
            .filter(|entry| entry.target == target)
        {
            if focused {
                entry.blur_pending = false;
                entry.menu_suspended = false;
            } else {
                // As with precision entries, menu presses blur before their
                // open command. Let the mixer poll decide whether this is a
                // transient menu suspension or an ordinary blur cancellation.
                entry.blur_pending = true;
                return;
            }
        }
        if !focused {
            finish(s, target, generation, Finish::Blur, tx);
        }
    })
    .on_key_preview(move |s: &mut Studio, event, tx| {
        if event.key == Key::Escape {
            finish(s, target, generation, Finish::Escape, tx);
            true
        } else {
            false
        }
    });
    let hint = model
        .parse_error
        .as_deref()
        .unwrap_or("−60 to +6 dB · Enter applies · Esc cancels");
    Some(
        el().key("mix-send-editor")
            .role("group")
            .label(model.label.clone())
            .size(width, height)
            .absolute(((w - width) * 0.5).max(0.), ((h - height) * 0.5).max(0.))
            .fill(t.panel)
            .border(1., t.stroke)
            .radius(7.)
            .shadow(8., 24., t.background.alpha(0.5))
            .child(
                text(model.label.clone())
                    .font(CAPTION)
                    .color(t.text)
                    .w(inner)
                    .truncate_fade()
                    .help_when_truncated(model.label.clone())
                    .absolute(10., 7.),
            )
            .child(field.absolute(10., 29.))
            .child(
                text(hint.to_owned())
                    .key("mix-send-entry-hint")
                    .font(MICRO)
                    .color(if model.parse_error.is_some() {
                        t.warning
                    } else {
                        t.secondary
                    })
                    .w(inner)
                    .max_lines(2)
                    .absolute(10., 62.),
            ),
    )
}
