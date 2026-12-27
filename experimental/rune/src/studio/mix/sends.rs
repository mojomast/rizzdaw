//! A destination is unique within a source's send list. Never identify a send
//! by its row alone: deletion shifts every following row, and undo can restore
//! the exact same document pointer under a newer revision.
use super::*;
use std::sync::Weak;

#[derive(Default)]
pub(super) struct State {
    pub picker: Option<Binding>,
    // A destination-side picker has no source anchor: the source may be
    // folded or offscreen. Keep the bank cursor on the reviewing return.
    pub from_return: bool,
    pub draft_pre: bool,
    pub gestures: HashMap<RoutingTarget, Binding>,
    #[cfg(feature = "workspace-experimental")]
    pub ui: crate::workspace_ui::send_strip::SendStripUi,
}

pub(super) struct Binding {
    doc: Weak<rizz_core::Document>,
    session: rizz_core::ProjectId,
    restoration: u64,
    address: Address,
    slot: Option<SendSlot>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Address {
    revision: u64,
    track: TrackId,
    index: usize,
    destination: Option<TrackId>,
}

impl Address {
    pub fn new(strip: &RoutingStrip, index: usize) -> Self {
        Self {
            revision: strip.revision,
            track: strip.track,
            index,
            destination: strip.sends.get(index).map(|slot| slot.target),
        }
    }
}

impl Binding {
    pub fn capture(s: &Studio, strip: &RoutingStrip, index: usize) -> Self {
        Self {
            doc: Arc::downgrade(s.song.doc()),
            session: s.session_id,
            restoration: s.song.ctl.document_restore_revision(),
            address: Address::new(strip, index),
            slot: strip.sends.get(index).copied(),
        }
    }

    pub fn current(&self, s: &Studio) -> bool {
        self.session == s.session_id
            && self.restoration == s.song.ctl.document_restore_revision()
            && self.address.revision == s.song.ctl.document_revision()
            && self.doc.as_ptr() == Arc::as_ptr(s.song.doc())
    }

    /// Rebind after an ordinary edit elsewhere in the document. Undo/redo
    /// restoration is deliberately not rebindable even when it returns the
    /// same document Arc: the draft may have been typed against a meaningfully
    /// different intermediate state.
    pub fn refreshed(&self, s: &Studio, strip: &RoutingStrip, index: usize) -> Option<Self> {
        if self.session != s.session_id
            || self.restoration != s.song.ctl.document_restore_revision()
            || strip.revision != s.song.ctl.document_revision()
            || self.address.track != strip.track
            || self.address.index != index
            || self.address.destination != strip.sends.get(index).map(|slot| slot.target)
        {
            return None;
        }
        Some(Self::capture(s, strip, index))
    }

    /// Rebind an open exact-entry draft only while the value it was typed
    /// against is still live. A same-address gain or tap edit must discard the
    /// draft rather than letting the older text silently overwrite it.
    pub fn draft_refreshed(&self, s: &Studio, strip: &RoutingStrip, index: usize) -> Option<Self> {
        if strip.sends.get(index).copied() != self.slot {
            return None;
        }
        self.refreshed(s, strip, index)
    }

    pub fn matches(&self, s: &Studio, strip: &RoutingStrip, index: usize) -> bool {
        self.current(s) && self.address == Address::new(strip, index)
    }
}

pub(super) const STALE: &str = "Routing changed · reopen the send to edit it";
pub(super) const DEFAULT_DB: f32 = -12.;

pub(super) fn gain_label(strip: &RoutingStrip, slot: SendSlot) -> String {
    let source = track_label(&strip.sources, strip.track).unwrap_or("Channel");
    let destination =
        track_label(&strip.destinations, slot.target).unwrap_or("Missing destination");
    let tap = if slot.pre { "Pre-fader" } else { "Post-fader" };
    format!("{tap} send (dB) · {source} → {destination}")
}

pub(super) fn gain_row(
    strip: &RoutingStrip,
    address: Address,
    slot: SendSlot,
    width: f32,
    t: Tokens,
) -> El {
    let key = format!("wui-send-{}-gain-{}", strip.track, slot.target);
    let route = gain_label(strip, slot);
    let tap = if slot.pre {
        "Before source fader, mute and pan"
    } else {
        "Follows source fader, mute and pan"
    };
    let mut row = el().size(width, 26.).role("group").label(route.clone());
    for (id, label, x, w, edit, help) in [
        (
            format!("{key}-down"),
            "−0.5".into(),
            0.,
            55.,
            Edit::Gain(slot.db - 0.5),
            "Lower send by 0.5 dB",
        ),
        (
            key.clone(),
            format!("{:+.2} dB", slot.db),
            59.,
            width - 118.,
            Edit::Exact,
            "Enter exact send gain from −60 to +6 dB",
        ),
        (
            format!("{key}-up"),
            "+0.5".into(),
            width - 55.,
            55.,
            Edit::Gain(slot.db + 0.5),
            "Raise send by 0.5 dB",
        ),
    ] {
        row = row.child(
            route_text_button(
                id,
                format!("{help} · {route} · {:+.2} dB", slot.db),
                label,
                matches!(edit, Edit::Exact),
                [w, 26.],
                format!("{help} · {tap}"),
                t,
            )
            .on_press(move |s: &mut Studio, tx: &mut Tx| picker_edit(s, address, edit, tx))
            .absolute(x, 0.),
        );
    }
    row
}

pub(super) fn needs_return(strip: &RoutingStrip) -> bool {
    WORKSPACE && strip.destinations.is_empty() && strip.sends.is_empty()
}

pub(super) fn open(s: &mut Studio, strip: &RoutingStrip, index: usize, tx: &mut Tx) {
    if strip.revision != s.song.ctl.document_revision()
        || index > strip.sends.len()
        || index >= v2::MAX_SENDS
    {
        s.notice = STALE.into();
        return;
    }
    // An empty destination picker cannot complete the first send. Offer
    // the same explicit return creation and separate confirmation as R.
    #[cfg(feature = "workspace-experimental")]
    if needs_return(strip) {
        routes::first_send(s, strip, tx);
        return;
    }
    s.mix.sends.picker = Some(Binding::capture(s, strip, index));
    s.mix.sends.from_return = false;
    s.mix.sends.draft_pre = false;
    open_routing_popup(
        s,
        RoutingPopup::Send {
            track: strip.track,
            index,
        },
        tx,
    );
    #[cfg(feature = "workspace-experimental")]
    chooser::open(s, strip, index, tx);
}

#[derive(Clone, Copy)]
pub(super) enum Edit {
    Destination(TrackId),
    Tap(bool),
    Gain(f32),
    Remove,
    Exact,
}

pub(super) fn picker_edit(s: &mut Studio, address: Address, edit: Edit, tx: &mut Tx) {
    let Some(RoutingPopup::Send { track, index }) = s.mix.popup else {
        return;
    };
    let Some(strip) = routing_strip(s, track).filter(|strip| {
        address == Address::new(strip, index)
            && s.mix
                .sends
                .picker
                .as_ref()
                .is_some_and(|b| b.matches(s, strip, index))
    }) else {
        s.notice = STALE.into();
        close_routing_popup(s, tx, true);
        return;
    };
    let old = strip.sends.get(index).copied();
    match edit {
        Edit::Destination(target) => {
            let slot = SendSlot {
                target,
                ..old.unwrap_or(SendSlot {
                    target,
                    db: DEFAULT_DB,
                    pre: s.mix.sends.draft_pre,
                })
            };
            if old == Some(slot)
                || apply_strip_action(
                    s,
                    &strip,
                    Action::Send {
                        index,
                        value: Some(slot),
                    },
                )
            {
                close_routing_popup(s, tx, true);
            }
        }
        Edit::Tap(pre) if old.is_none() => {
            s.mix.sends.draft_pre = pre;
            tx.instant();
        }
        Edit::Exact => {
            close_routing_popup(s, tx, false);
            dispatch_routing_input(
                s,
                RoutingTarget::SendLevel { track, index },
                Input::Enter,
                tx,
            );
        }
        _ => {
            if !apply(s, &strip, index, edit) {
                return;
            }
            if matches!(edit, Edit::Remove) {
                close_routing_popup(s, tx, true);
            } else {
                // Only this popup's own successful edit may advance its binding.
                if let Some(next) = routing_strip(s, track) {
                    s.mix.sends.picker = Some(Binding::capture(s, &next, index));
                    #[cfg(feature = "workspace-experimental")]
                    chooser::refresh(s, &next, index);
                } else {
                    close_routing_popup(s, tx, true);
                }
                tx.instant();
            }
        }
    }
}

pub(super) fn apply(s: &mut Studio, strip: &RoutingStrip, index: usize, edit: Edit) -> bool {
    let Some(slot) = strip.sends.get(index).copied() else {
        return false;
    };
    if strip.revision != s.song.ctl.document_revision() {
        return false;
    }
    if !matches!(edit, Edit::Remove) && !strip.permits_send(index, slot.target) {
        s.notice = "Choose a valid send destination first".into();
        return false;
    }
    let value = match edit {
        Edit::Gain(db) if db.is_finite() => Some(SendSlot {
            db: db.clamp(-60., 6.),
            ..slot
        }),
        Edit::Tap(pre) => Some(SendSlot { pre, ..slot }),
        Edit::Remove => None,
        _ => return false,
    };
    let action = Action::Send { index, value };
    #[cfg(feature = "workspace-experimental")]
    let action = {
        if strip.intent(action).is_none() || !routing_allowed(s) {
            return false;
        }
        let Some(action) = workspace::dispatch(&mut s.mix.sends.ui, strip, slot, value) else {
            return false;
        };
        action
    };
    apply_strip_action(s, strip, action)
}

// Like the console navigator, keep the bank's single roving focus stop and
// compact, scrollable faces. UIW99/100 owns gesture validation and semantics.
#[cfg(feature = "workspace-experimental")]
mod workspace {
    use super::*;
    use crate::workspace_ui::send_strip::{
        SendSlotModel, SendStripAction, SendStripHost, SendStripIntent, SendStripModel,
        SendStripUi, dispatch_send_strip,
    };

    struct Host<'a> {
        ui: &'a mut SendStripUi,
        model: SendStripModel,
        strip: &'a RoutingStrip,
        action: Option<Action>,
    }

    impl SendStripHost for Host<'_> {
        fn send_strip_ui(&self) -> &SendStripUi {
            self.ui
        }
        fn send_strip_ui_mut(&mut self) -> &mut SendStripUi {
            self.ui
        }
        fn send_strip_model(&self, key: &str) -> Option<&SendStripModel> {
            (self.model.key == key).then_some(&self.model)
        }
        fn emit_send_strip(&mut self, intent: SendStripIntent) {
            let (strip, send_id) = match &intent {
                SendStripIntent::GainChanged { strip, send_id, .. }
                | SendStripIntent::TapToggled { strip, send_id, .. }
                | SendStripIntent::Removed { strip, send_id, .. } => (strip, send_id),
            };
            let Some(index) = self
                .send_strip_model(strip)
                .and_then(|m| m.sends.iter().position(|send| &send.send_id == send_id))
            else {
                return;
            };
            let slot = self.strip.sends[index];
            let value = match intent {
                SendStripIntent::GainChanged { gain_db, .. } => Some(SendSlot {
                    db: gain_db,
                    ..slot
                }),
                SendStripIntent::TapToggled { pre_fader, .. } => Some(SendSlot {
                    pre: pre_fader,
                    ..slot
                }),
                SendStripIntent::Removed { .. } => None,
            };
            self.action = Some(Action::Send { index, value });
        }
    }

    pub(super) fn dispatch(
        ui: &mut SendStripUi,
        route: &RoutingStrip,
        old: SendSlot,
        value: Option<SendSlot>,
    ) -> Option<Action> {
        let strip = route.track.to_string();
        let send_id = old.target.to_string();
        let revision = route.revision;
        let model = SendStripModel {
            key: strip.clone(),
            revision,
            sends: route
                .sends
                .iter()
                .map(|send| SendSlotModel {
                    send_id: send.target.to_string(),
                    destination_label: track_label(&route.destinations, send.target)
                        .unwrap_or("Missing")
                        .into(),
                    pre_fader: send.pre,
                    gain_db: send.db,
                })
                .collect(),
        };
        let action = match value {
            Some(slot) if slot.pre != old.pre => SendStripAction::ToggleTap {
                strip,
                send_id,
                revision,
            },
            Some(slot) => SendStripAction::SetGain {
                strip,
                send_id,
                revision,
                gain_db: slot.db,
            },
            None => SendStripAction::Remove {
                strip,
                send_id,
                revision,
            },
        };
        let mut host = Host {
            ui,
            model,
            strip: route,
            action: None,
        };
        dispatch_send_strip(&mut host, action);
        host.action
    }
}
