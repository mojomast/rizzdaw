//! A compact strip still has all its roving controls. Give the selected
//! hidden value a real readout and editor above the bank, outside virtualization.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Binding {
    session: rizz_core::ProjectId,
    revision: u64,
    restoration: u64,
    pub(super) strip: MixerStrip,
}

impl Binding {
    pub(super) fn capture(s: &Studio, target: Target) -> Self {
        Self::for_strip(
            s,
            match target {
                Target::Pan(id) | Target::Volume(Some(id)) => MixerStrip::Track(id),
                Target::Volume(None) => MixerStrip::Master,
            },
        )
    }

    pub(super) fn for_strip(s: &Studio, strip: MixerStrip) -> Self {
        Self {
            session: s.session_id,
            revision: s.song.ctl.document_revision(),
            restoration: s.song.ctl.document_restore_revision(),
            strip,
        }
    }

    pub(super) fn current(self, s: &Studio) -> bool {
        self.session == s.session_id
            && self.revision == s.song.ctl.document_revision()
            && self.restoration == s.song.ctl.document_restore_revision()
            && resolve_mixer_cursor(s, &bank::Projection::for_view(s).order) == Some(self.strip)
    }

    pub(super) fn refreshed(self, s: &Studio, target: Target) -> Option<Self> {
        if self.session != s.session_id
            || self.restoration != s.song.ctl.document_restore_revision()
            || target.value(s).is_none()
        {
            return None;
        }
        if resolve_mixer_cursor(s, &bank::Projection::for_view(s).order) != Some(self.strip) {
            return None;
        }
        Some(Self {
            revision: s.song.ctl.document_revision(),
            ..self
        })
    }
}

pub(super) fn discard_stale(s: &mut Studio, tx: &mut Tx) {
    s.mix.entry = None;
    s.notice = "Mixer changed · select the value again".into();
    tx.focus("mix-bank", false);
    tx.instant();
}

pub(super) fn target(s: &Studio, active: Option<&ActiveControl>, height: f32) -> Option<Target> {
    let sections = Sections::for_height(height);
    let target = s
        .mix
        .entry
        .as_ref()
        .map(|entry| entry.target)
        .or_else(|| active?.item.value_target())?;
    match target {
        Target::Pan(_) if !sections.pan_visible => Some(target),
        Target::Volume(_) if !sections.readout_visible => Some(target),
        _ => None,
    }
}

pub(super) fn key(target: Target) -> String {
    format!("mix-precision-{}", target.key())
}

pub(super) fn header(s: &Studio, target: Target, width: f32, t: Tokens) -> El {
    let binding = Binding::capture(s, target);
    let name = match binding.strip {
        MixerStrip::Master => "Master",
        MixerStrip::Track(id) => s
            .song
            .doc()
            .track(id)
            .map_or("Channel", |track| track.name()),
    };
    let kind = match target {
        Target::Pan(_) => "Pan",
        Target::Volume(_) => "Gain",
    };
    let label = format!("{name} {kind}");
    let field_w = width.min(116.);
    let pan = matches!(target, Target::Pan(_));
    let offline = pan && pan_unavailable(s);
    let mut panel = el().key("mix-precision").size(width, 24.);
    if pan && width >= 224. {
        let hint = if offline {
            "Audio offline"
        } else if width >= 320. {
            "PgUp/Dn · Enter: -1…+1 · 0 resets"
        } else {
            "Enter: -1…+1"
        };
        panel = panel
            .child(
                text(label.clone())
                    .font(MICRO)
                    .color(t.text)
                    .w(width - field_w - 10.)
                    .truncate_fade()
                    .help_when_truncated(label.clone())
                    .absolute(0., 0.),
            )
            .child(
                text(hint)
                    .font(MICRO)
                    .color(if offline { t.warning } else { t.secondary })
                    .absolute(0., 12.),
            );
    } else if width >= 176. {
        panel = panel.child(
            text(label.clone())
                .font(LABEL)
                .color(t.text)
                .w(width - field_w - 10.)
                .truncate_fade()
                .help_when_truncated(label.clone())
                .absolute(0., 4.),
        );
    }
    let field = entry_field(s, target, field_w, 24., label.clone(), t).unwrap_or_else(|| {
        let readout = input_control(s, target).readout();
        let owner = format!(
            "mix-precision-owner-{}-{}-{}",
            binding.session,
            binding.revision,
            target.key()
        );
        // Rune resolves held presses by path. An undo returning the same Arc
        // must not transfer a pending press to the new document generation.
        let button = route_text_button(
            key(target),
            format!("Edit {label}: {readout}"),
            format!("{kind}  {readout}"),
            true,
            [field_w, 24.],
            if offline {
                PAN_OFFLINE
            } else if pan {
                PAN_TYPE
            } else {
                "Enter to type an exact value · Page Up/Down to adjust · Shift for fine steps"
            }
            .into(),
            t,
        )
        .focusable(false)
        .focus_selected(true)
        .focus_ring_for("mix-bank", 2., 1., t.accent);
        let button = if offline {
            button.disabled(true).opacity(0.55)
        } else {
            button.on_press(move |s: &mut Studio, tx: &mut Tx| {
                if binding.current(s) && s.mix.entry.is_none() {
                    dispatch_input(s, target, Input::Enter, tx);
                }
            })
        };
        el().key(owner).size(field_w, 24.).child(button)
    });
    panel.child(field.absolute(width - field_w, 0.))
}
