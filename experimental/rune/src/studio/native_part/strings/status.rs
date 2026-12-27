//! Compose owns one print/apply row. The shared strip supplies score status
//! and, for an intact print without a mounted Piano Roll, the inverse action.
use super::super::{PartTarget, Studio, draft_pending, selected};
use crate::workspace::{self, Panel};
use crate::workspace_ui::native_part::{
    self, NativePartAction, NativePartHost, NativePartModel, PartIdentity, PrintState, SourceState,
};
use rizz_core::{Document, PPQ};
use rune::{Cx, El, col, text};
use std::sync::{Arc, Weak};

pub(super) struct Binding {
    target: PartTarget,
    snapshot: Weak<Document>,
    model: NativePartModel,
    rate: u32,
    backing_current: bool,
    backing_restorable: bool,
}

fn current(s: &Studio) -> Option<&Binding> {
    let b = s.native.strings.status.as_ref()?;
    (b.target.session == s.session_id
        && b.target.revision == s.song.ctl.document_revision()
        && b.rate == s.song.ctl.render_rate()
        && b.target.track == s.song.doc().tracks().get(s.track)?.id()
        && b.snapshot.as_ptr() == Arc::as_ptr(s.song.doc()))
    .then_some(b)
}

// Resolve the persisted instrument once per selection or history revision,
// not once per meter frame or pick drag. Keep no old document alive.
pub(super) fn sync(s: &mut Studio) -> bool {
    if current(s).is_some() {
        return false;
    }
    let previous = s.native.strings.status.take();
    let Some((id, part)) = selected(s) else {
        return previous.is_some();
    };
    let track = &s.song.doc().tracks()[s.track];
    let target = PartTarget::capture(s, id, part.instance());
    let identity = if part.has_backing() {
        PartIdentity::Printed {
            source_label: "Strings notes".into(),
        }
    } else if track.clips().is_empty() {
        PartIdentity::Editable
    } else if matches!(track.clips(), [clip] if crate::Controller::editable_midi_grid(track, clip).is_ok())
    {
        PartIdentity::UnrelatedMidi
    } else {
        // An arbitrary arrangement clip is neither a print nor proven MIDI.
        return previous.is_some();
    };
    let score = identity != PartIdentity::UnrelatedMidi;
    let rate = s.song.ctl.render_rate();
    let backing_current = part.backing_current(s.song.doc(), rate);
    let backing_restorable = backing_current || part.backing_restorable(s.song.doc());
    let model = NativePartModel {
        key: format!("strings-{}-{id}-{}", target.session, target.instance),
        label: track.name().to_owned(),
        identity,
        source: SourceState::Present,
        print: PrintState::Idle,
        // The shared view emits Apply/Discard even when disabled. Only the
        // native editor has the draft and its replacement/rollback guards.
        draft: None,
        note_count: score.then_some(part.notes().len()),
        extent_beats: score
            .then(|| part.notes().iter().map(|n| n.start + n.duration).max())
            .flatten()
            .map(|end| end as f64 / PPQ as f64),
        articulation: score
            .then(|| super::articulation(part.attack(), part.base().bow_pressure).into()),
        source_path: None,
        enabled: false,
        revision: target.revision,
    };
    s.native.strings.status = Some(Binding {
        target,
        snapshot: Arc::downgrade(s.song.doc()),
        model,
        rate,
        backing_current,
        backing_restorable,
    });
    true
}

pub(super) fn printed(s: &Studio) -> bool {
    current(s).is_some_and(|b| matches!(b.model.identity, PartIdentity::Printed { .. }))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RestoreBlocker {
    NotPrinted,
    StringsUnmounted,
    Printing,
    DraftPending,
    GestureInProgress,
    NewerSchema,
    Locked,
    ExtraClip,
    BackingChanged,
    ClipMetadata,
    NotesMounted,
}

impl RestoreBlocker {
    fn explanation(self) -> Option<&'static str> {
        match self {
            Self::NotPrinted | Self::Printing => None,
            Self::StringsUnmounted => Some("Open Strings to restore notes."),
            Self::DraftPending => Some("Return to the Strings track to finish its draft."),
            Self::GestureInProgress => Some("Finish the current edit before restoring notes."),
            Self::NewerSchema => {
                Some("Saved by a newer version. Restore is blocked to protect project data.")
            }
            Self::Locked => Some("Track is locked. Unlock it before restoring notes."),
            Self::ExtraClip => Some("Track has extra clips. Remove them before restoring notes."),
            Self::BackingChanged => {
                Some("Backing changed. Check the print timing and media in Piano Roll.")
            }
            Self::ClipMetadata => Some(
                "Printed clip has extra metadata. Inspect it in Piano Roll before restoring notes.",
            ),
            Self::NotesMounted => Some("Restore notes from the open Piano Roll or close it first."),
        }
    }
}

fn restore_blocker(s: &Studio, b: &Binding) -> Option<RestoreBlocker> {
    let ctl = &s.song.ctl;
    if !matches!(b.model.identity, PartIdentity::Printed { .. }) {
        return Some(RestoreBlocker::NotPrinted);
    }
    if !workspace::mounted(s, Panel::Strings) {
        return Some(RestoreBlocker::StringsUnmounted);
    }
    if s.native.job.is_some() {
        return Some(RestoreBlocker::Printing);
    }
    if draft_pending(s) {
        return Some(RestoreBlocker::DraftPending);
    }
    if ctl.undo_stack().in_gesture() {
        return Some(RestoreBlocker::GestureInProgress);
    }
    if ctl.extensions().newer_schema.is_some() {
        return Some(RestoreBlocker::NewerSchema);
    }
    if !matches!(ctl.track_locked(b.target.track), Ok(false)) {
        return Some(RestoreBlocker::Locked);
    }
    let Some(track) = s.song.doc().track(b.target.track) else {
        return Some(RestoreBlocker::BackingChanged);
    };
    if track.clips().len() > 1 {
        return Some(RestoreBlocker::ExtraClip);
    }
    if !b.backing_restorable {
        return Some(RestoreBlocker::BackingChanged);
    }
    let [clip] = track.clips() else {
        return Some(RestoreBlocker::BackingChanged);
    };
    if ctl
        .extensions()
        .clips
        .get(&clip.id())
        .is_some_and(|m| !m.is_empty())
    {
        return Some(RestoreBlocker::ClipMetadata);
    }
    if workspace::mounted(s, Panel::Notes) {
        return Some(RestoreBlocker::NotesMounted);
    }
    None
}

fn restore_allowed(s: &Studio, b: &Binding) -> bool {
    restore_blocker(s, b).is_none()
}

impl NativePartHost for Studio {
    fn native_part_intent(&mut self, action: NativePartAction) {
        let NativePartAction::Restore { key, revision } = action else {
            return;
        };
        let Some(b) = current(self) else { return };
        if b.model.key != key || b.target.revision != revision || !restore_allowed(self, b) {
            return;
        }
        let Some(snapshot) = b.snapshot.upgrade() else {
            return;
        };
        b.target.restore(self, &snapshot);
        super::workspace_sync(self);
    }
}

pub(super) fn compact(s: &Studio, t: super::Tokens, width: f32) -> Option<El> {
    let model = &current(s)?.model;
    if model.identity != PartIdentity::Editable {
        return None;
    }
    let key = format!("wui-np-{}", model.key);
    let extent = model
        .extent_beats
        .map_or_else(String::new, |b| format!(" · {b:.1} beats"));
    let score = format!("{} notes{extent}", model.note_count?);
    let label = format!("{}: editable, source present, {score}", model.label);
    Some(
        rune::el()
            .key(key.clone())
            .role("group")
            .label(label.clone())
            .help(label)
            .size(width, 16.)
            .child(
                rune::el()
                    .key(format!("{key}-hdr"))
                    .size(60., 16.)
                    .child(
                        text("editable")
                            .key(format!("{key}-identity"))
                            .font(super::BODY)
                            .color(t.accent),
                    )
                    .absolute(4., 0.),
            )
            .child(
                text(score)
                    .key(format!("{key}-notes"))
                    .font(super::BODY)
                    .color(t.secondary)
                    .w(width - 68.)
                    .truncate_fade()
                    .absolute(68., 0.),
            ),
    )
}

fn track_label(s: &Studio, id: rizz_core::TrackId) -> Option<String> {
    let tracks = s.song.doc().tracks();
    let idx = tracks.iter().position(|t| t.id() == id)?;
    let name = tracks[idx].name();
    let duplicate = tracks.iter().filter(|t| t.name() == name).count() > 1;
    if duplicate {
        Some(format!("{name} (Track {})", idx + 1))
    } else {
        Some(name.to_owned())
    }
}

pub(super) fn draft_owner_hint(s: &Studio, viewing: Option<rizz_core::TrackId>) -> String {
    if let Some((owner_id, _, _)) = s.native.bound
        && let Some(owner_label) = track_label(s, owner_id)
    {
        if let Some(view_id) = viewing
            && view_id != owner_id
            && let Some(view_label) = track_label(s, view_id)
        {
            format!(
                "Pending draft on {owner_label} · viewing applied {view_label}. Return to {owner_label} to Apply or Discard."
            )
        } else {
            format!("Pending draft on {owner_label}. Return to {owner_label} to Apply or Discard.")
        }
    } else {
        "Pending draft owner is unavailable in this history. Discard the draft in Piano Roll to continue."
            .into()
    }
}

pub(super) fn summary(s: &Studio, cx: &mut Cx<Studio>, t: super::Tokens, width: f32) -> Option<El> {
    let b = current(s)?;
    let mut model = b.model.clone();
    let hint: Option<String> = if let Some(job) = &s.native.job {
        let job = job.target;
        if (job.track, job.owner, job.revision)
            == (b.target.track, b.target.instance, b.target.revision)
        {
            model.print = PrintState::Busy;
            None
        } else {
            Some("A different Strings score is printing.".into())
        }
    } else if draft_pending(s) {
        Some(draft_owner_hint(s, Some(b.target.track)))
    } else if model.identity == PartIdentity::UnrelatedMidi {
        Some("Open Piano Roll to move the MIDI clip to a new track.".into())
    } else if printed(s) {
        match restore_blocker(s, b) {
            None => {
                model.enabled = true;
                (!b.backing_current).then_some(
                    "Tempo or device rate changed. Restore notes and print again.".to_owned(),
                )
            }
            Some(blocker) => blocker.explanation().map(str::to_owned),
        }
    } else {
        return None;
    };
    // A held press must not follow the same part across an undo/redo.
    let mut body = col()
        .key(format!("strings-status-{}-{}", model.key, model.revision))
        .w(width)
        .gap(8.)
        .child(native_part::view(s, cx, t, &model, width).focusable(false));
    if printed(s) && b.backing_current {
        body = body.child(
            text("Play the printed audio through track FX · Restore notes to edit the score")
                .key("strings-printed-route")
                .font(super::BODY)
                .color(t.secondary)
                .w(width)
                .wrap(),
        );
    }
    if let Some(hint) = hint {
        body = body.child(
            text(hint)
                .key("strings-status-hint")
                .font(super::BODY)
                .color(t.secondary)
                .w(width)
                .wrap(),
        );
    }
    Some(body)
}
