//! Selected-strip routing stays reachable when vertical space belongs to the
//! faders. This is an index into the same send picker, not another editor.
use super::*;
#[path = "routes/incoming.rs"]
mod feeds;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Owner {
    session: rizz_core::ProjectId,
    revision: u64,
    track: TrackId,
    generation: u64,
    picking: bool,
    start: usize,
}

impl Owner {
    fn new(s: &Studio, strip: &RoutingStrip) -> Self {
        Self {
            session: s.session_id,
            revision: strip.revision,
            track: strip.track,
            generation: s.mix.route_generation,
            picking: false,
            start: 0,
        }
    }

    fn same_session(self, s: &Studio) -> bool {
        self.session == s.session_id
            && self.revision == s.song.ctl.document_revision()
            && self.generation == s.mix.route_generation
    }

    pub fn current(self, s: &Studio) -> bool {
        self.same_session(s)
            && resolve_mixer_cursor(s, &bank::Projection::for_view(s).order)
                == Some(MixerStrip::Track(self.track))
    }

    fn open_strip(self, s: &mut Studio, row: MixerControlRow, tx: &mut Tx) {
        // A fold changes order without changing the document. Never install a
        // hidden cursor and let open() fall back to an unrelated selection.
        let strip = MixerStrip::Track(self.track);
        if !self.same_session(s)
            || group::busy(s)
            || !bank::Projection::for_view(s).order.contains(&strip)
        {
            return;
        }
        s.mix.cursor = Some(strip);
        s.mix.control_row = row;
        s.mix.control_column = 0;
        open(s, tx);
    }

    fn active(self, s: &Studio) -> bool {
        s.mix.popup == Some(RoutingPopup::Routes(self)) && self.current(s)
    }
}

fn tap(slot: SendSlot) -> String {
    format!(
        "{} {:+.2} dB",
        if slot.pre { "Pre" } else { "Post" },
        slot.db
    )
}

fn destination(s: &Studio, strip: &RoutingStrip, slot: SendSlot) -> String {
    let bus = track_label(&strip.destinations, slot.target).map_or_else(
        || "Missing bus".to_owned(),
        |name| send_choice_label(s, strip, slot.target, name),
    );
    format!("{} → {bus}", tap(slot))
}

fn incoming(strip: &RoutingStrip, bank: &bank::Projection) -> Option<String> {
    let feeds = bank.incoming.get(&strip.track)?;
    let &bank::Feed { source, slot, .. } = feeds.first()?;
    let name = track_label(&strip.sources, source).unwrap_or("Missing source");
    Some(format!("{} in · {} ← {name}", feeds.len(), tap(slot)))
}

// Match the mark button even when a group moves in the bank or names repeat.
fn identity(s: &Studio, strip: &RoutingStrip) -> String {
    s.song
        .doc()
        .tracks()
        .iter()
        .enumerate()
        .find(|(_, track)| track.id() == strip.track)
        .map_or_else(
            || "Channel".into(),
            |(i, track)| format!("{:02}  {}", i + 1, track.name()),
        )
}

fn selected_send(s: &Studio, strip: &RoutingStrip) -> usize {
    match s.mix.control_row {
        MixerControlRow::Send(i) if i < strip.sends.len() => i,
        _ => 0,
    }
}

/// When inline sends are hidden, the count is also a shortcut to this strip.
pub(super) fn badge(
    s: &Studio,
    strip: &RoutingStrip,
    bank: &bank::Projection,
    name: &str,
    t: Tokens,
) -> Option<El> {
    let owner = Owner::new(s, strip);
    let track = strip.track;
    let (caption, description) = if strip.sends.is_empty() {
        let n = bank.incoming.get(&track)?.len();
        (
            if n > 9 {
                "←9+".into()
            } else {
                format!("←{n}")
            },
            format!("Incoming sends: {n}"),
        )
    } else {
        let n = strip.sends.len();
        (format!("→{n}"), format!("Assigned sends: {n}"))
    };
    let label = format!("{name} · {description}. Open sends and returns (R)");
    let face = el()
        .key(format!("mix-route-badge-{track}"))
        .role("button")
        .label(label.clone())
        .help(label)
        .size(28., 24.)
        .center()
        .radius(4.)
        .fill(t.accent.alpha(0.12))
        .hover_fill(t.accent.alpha(0.22))
        .child(
            text(caption)
                .key(format!("mix-route-count-{track}"))
                .font(NUMBER)
                .color(t.accent)
                .a11y_hidden(),
        );
    Some(
        el().key(format!(
            "mix-route-badge-owner-{}-{}-{track}",
            owner.session, owner.revision
        ))
        .size(28., 24.)
        .child(bank_child(t.interactive_roving(face)).on_press(
            move |s: &mut Studio, tx: &mut Tx| owner.open_strip(s, MixerControlRow::Select, tx),
        )),
    )
}

pub(super) fn trigger(
    s: &Studio,
    strip: &RoutingStrip,
    bank: &bank::Projection,
    width: f32,
    t: Tokens,
) -> El {
    let owner = Owner::new(s, strip);
    let name = identity(s, strip);
    let count = strip.sends.len();
    let index = selected_send(s, strip);
    let connected = count > 0 || bank.incoming.contains_key(&strip.track);
    let summary = if let Some(&slot) = strip.sends.get(index) {
        let noun = if count == 1 { "send" } else { "sends" };
        let incoming = bank
            .incoming
            .get(&strip.track)
            .map_or_else(String::new, |feeds| format!(" · {} in", feeds.len()));
        format!("{count} {noun}{incoming} · {}", destination(s, strip, slot))
    } else if let Some(feed) = incoming(strip, bank) {
        feed
    } else if track_label(&strip.destinations, strip.track).is_some() {
        "No sends in · Send here → choose a source".into()
    } else if strip.destinations.is_empty() {
        "+ Send · create a new return".into()
    } else {
        "+ Send · existing bus or new return".into()
    };
    let label = format!("Open sends and returns (R) · {name} · {summary}");
    let (action, name_x) = if width >= 258. {
        ("Sends & returns · R", 132.)
    } else {
        ("Sends · R", 78.)
    };
    let stacked = width < 176.;
    let mut button = console::action_surface("mix-route-open", width, t)
        .label(label.clone())
        .help(label)
        .child(
            text(action)
                .key("mix-route-action")
                .font(CAPTION)
                .color(t.text)
                .absolute(8., 0.),
        )
        .child(
            text(name.clone())
                .key("mix-route-channel")
                .font(CAPTION)
                .color(t.secondary)
                .w(width - if stacked { 14. } else { name_x + 7. })
                .truncate_fade()
                .help_when_truncated(name)
                .absolute(
                    if stacked { 7. } else { name_x },
                    if stacked { 16. } else { 0. },
                ),
        );
    if !stacked {
        button = button.child(
            text(summary)
                .key("mix-route-summary")
                .font(CAPTION)
                .color(if connected { t.text } else { t.secondary })
                .w(width - 16.)
                .truncate_fade()
                .absolute(8., 16.),
        );
    }
    t.interactive_roving(button)
        .focusable(false)
        .on_press(move |s: &mut Studio, tx: &mut Tx| {
            if owner.current(s) {
                open(s, tx);
            }
        })
}

pub(super) fn first_send(s: &mut Studio, strip: &RoutingStrip, tx: &mut Tx) {
    Owner::new(s, strip).open_strip(s, MixerControlRow::SendControl, tx);
}

pub(super) fn open(s: &mut Studio, tx: &mut Tx) {
    if group::busy(s) {
        return;
    }
    let bank = bank::Projection::for_view(s);
    let Some(MixerStrip::Track(id)) = resolve_mixer_cursor(s, &bank.order) else {
        s.notice = "Select a source channel or bus to review sends".into();
        return;
    };
    let Some(strip) = bank.route(id) else {
        s.notice = sends::STALE.into();
        return;
    };
    let key = if !strip.sends.is_empty() {
        format!("mix-route-edit-{}", selected_send(s, strip))
    } else if bank.incoming.contains_key(&id) {
        feeds::key(false, 0)
    } else if track_label(&strip.destinations, id).is_some() {
        feeds::GUIDE.into()
    } else if strip.destinations.is_empty() {
        "mix-route-reverb".into()
    } else {
        "mix-route-add".into()
    };
    let owner = Owner::new(s, strip);
    present(s, owner, key, tx);
}

fn present(s: &mut Studio, mut owner: Owner, key: String, tx: &mut Tx) {
    // Retire held presses even when revisiting the same page without an edit.
    s.mix.route_generation = s.mix.route_generation.wrapping_add(1);
    owner.generation = s.mix.route_generation;
    open_routing_popup(s, RoutingPopup::Routes(owner), tx);
    tx.focus(key.clone(), true);
    tx.scroll_into_view_in("mix-route-scroll", key);
}

fn review(s: &mut Studio, owner: Owner, index: usize, wet: Option<ReturnKind>, tx: &mut Tx) {
    if !owner.active(s) || owner.picking {
        return;
    }
    let Some(mut strip) = routing_strip(s, owner.track) else {
        return;
    };
    if index >= v2::MAX_SENDS || index > strip.sends.len() {
        return;
    }
    let mut added = None;
    if let Some(kind) = wet {
        if index != strip.sends.len() {
            return;
        }
        // Adding a return is one explicit edit. A second, optional gesture in
        // the normal picker connects it. Never create a bus for a locked source.
        match s.song.ctl.track_locked(owner.track) {
            Ok(false) => (),
            Ok(true) => {
                s.notice = "Unlock the source before adding a wet return".into();
                return;
            }
            Err(error) => {
                s.notice = error.to_string();
                return;
            }
        }
        added = add_return(s, kind);
        if added.is_none() {
            return;
        }
        let Some(updated) = routing_strip(s, owner.track) else {
            close_routing_popup(s, tx, true);
            return;
        };
        strip = updated;
    }
    // A tall panel anchors to the actual strip row. Reveal a collapsed slot
    // first; on short panels send_popup centers itself instead.
    if index >= 2 {
        s.mix.expanded_sends.insert(owner.track);
    }
    sends::open(s, &strip, index, tx);
    if let Some(bus) = added {
        chooser::suggest(s, bus, tx);
    }
}

pub(super) fn popup(s: &Studio, owner: Owner, w: f32, h: f32, t: Tokens) -> El {
    let bank = bank::Projection::for_view(s);
    let Some(strip) = bank.route(owner.track).filter(|_| owner.current(s)) else {
        return el();
    };
    let name = identity(s, strip);
    let output = strip.output.map_or("Master", |id| {
        track_label(&strip.sources, id).unwrap_or("Missing bus")
    });
    let title = if owner.picking {
        format!("Send here → {name}")
    } else {
        format!("{name}   /   Out → {output}")
    };
    let width = (w - 12.).clamp(216., 392.);
    let inner = width - 20.;
    let mut body = el().key(format!(
        "mix-route-owner-{}-{}-{}-{}",
        owner.session, owner.revision, owner.track, owner.generation
    ));
    let mut y = 0.;
    let mut keys = Vec::new();
    if track_label(&strip.destinations, owner.track).is_some()
        || bank.incoming.contains_key(&owner.track)
    {
        let (rows, height) = feeds::view(s, owner, &bank, inner, t);
        body = body.child(rows.absolute(0., y));
        y += height;
    }
    if !owner.picking {
        for (i, &slot) in strip.sends.iter().enumerate() {
            let label = format!("{}. {}", i + 1, destination(s, strip, slot));
            let key = format!("mix-route-edit-{i}");
            keys.push(key.clone());
            let face = el()
                .key(key)
                .role("button")
                .label(format!("Edit send {label}"))
                .help(format!(
                    "{} · Edit tap, gain or destination",
                    sends::gain_label(strip, slot)
                ))
                .size(inner, 24.)
                .radius(3.)
                .fill(t.raised)
                .hover_fill(t.accent.alpha(0.15))
                .focus_ring(1., 1., t.accent)
                .child(
                    text(label)
                        .key(format!("mix-route-slot-{i}"))
                        .font(LABEL)
                        .color(t.text)
                        .w(inner - 12.)
                        .truncate_fade()
                        .absolute(6., 4.),
                );
            body = body.child(
                t.interactive(face)
                    .press_on_return()
                    .on_press(move |s: &mut Studio, tx: &mut Tx| review(s, owner, i, None, tx))
                    .absolute(0., y),
            );
            y += 27.;
        }
        let index = strip.sends.len();
        if index < v2::MAX_SENDS {
            if !strip.destinations.is_empty() {
                keys.push("mix-route-add".into());
                body = body.child(
                    route_action(
                        "mix-route-add".into(),
                        format!("Send from {name} to an existing return or bus"),
                        if inner < 260. { "Send to existing bus" } else { "Send to existing return or bus" },
                        [inner, 24.],
                        "Choose an existing destination and confirm the send. No new return is created.".into(),
                        t,
                    )
                    .on_press(move |s: &mut Studio, tx: &mut Tx| review(s, owner, index, None, tx))
                    .absolute(0., y),
                );
                y += 29.;
            }
            let hint = if inner < 260. {
                "Create a new wet return"
            } else {
                "Create a new return, then confirm the send"
            };
            body = body.child(
                text(hint)
                    .font(CAPTION)
                    .color(t.secondary)
                    .w(inner)
                    .truncate_fade()
                    .help_when_truncated(hint)
                    .absolute(0., y + 3.),
            );
            y += 19.;
            let half = (inner - 6.) / 2.;
            for (kind, key, effect, x) in [
                (ReturnKind::Reverb, "reverb", "Reverb", 0.),
                (ReturnKind::Delay, "delay", "Delay", half + 6.),
            ] {
                let label = if half < 145. {
                    format!("New {effect}")
                } else {
                    format!("New {effect} return")
                };
                let help = "Creates a 100% wet return now. Review the post-fader send at -12 dB next. Cancelling the send leaves the new return unconnected.";
                let key = format!("mix-route-{key}");
                keys.push(key.clone());
                body = body.child(
                    route_action(
                        key,
                        format!("Create a new {effect} return, then review the send from {name}"),
                        &label,
                        [half, 24.],
                        help.into(),
                        t,
                    )
                    .on_press(move |s: &mut Studio, tx: &mut Tx| {
                        review(s, owner, index, Some(kind), tx)
                    })
                    .absolute(x, y),
                );
            }
            y += 27.;
        } else {
            body = body.child(
                text("All sends used · edit or remove one")
                    .font(MICRO)
                    .color(t.secondary)
                    .absolute(0., y),
            );
            y += 16.;
        }
    }
    let height = (y + 40.).min((h - 12.).max(42.));
    let body = picker_keys(body, "mix-route-scroll", keys);
    popup_frame(width, height, format!("Routes · {title}"), t)
        .child(
            text(title.clone())
                .key("mix-route-title")
                .font(LABEL)
                .color(t.text)
                .w(inner)
                .truncate_fade()
                .help_when_truncated(title)
                .absolute(10., 8.),
        )
        .child(
            popup_row_scroll("mix-route-scroll".into(), inner, height - 40., y, body)
                .absolute(10., 32.),
        )
        .absolute((w - width) * 0.5, (h - height) * 0.5)
}
