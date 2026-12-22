//! Selected-strip routing stays reachable when vertical space belongs to the
//! faders. This is an index into the same send picker, not another editor.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Owner {
    session: rizz_core::ProjectId,
    revision: u64,
    track: TrackId,
}

impl Owner {
    fn new(s: &Studio, strip: &RoutingStrip) -> Self {
        Self {
            session: s.session_id,
            revision: strip.revision,
            track: strip.track,
        }
    }

    pub fn current(self, s: &Studio) -> bool {
        self.session == s.session_id
            && self.revision == s.song.ctl.document_revision()
            && resolve_mixer_cursor(s, &bank::Projection::for_view(s).order)
                == Some(MixerStrip::Track(self.track))
    }
}

fn tap(slot: SendSlot) -> String {
    format!(
        "{} {:+.2} dB",
        if slot.pre { "Pre" } else { "Post" },
        slot.db
    )
}

fn destination(strip: &RoutingStrip, slot: SendSlot) -> String {
    let bus = track_label(&strip.destinations, slot.target).unwrap_or("Missing bus");
    format!("{} → {bus}", tap(slot))
}

fn incoming(strip: &RoutingStrip, bank: &bank::Projection) -> Option<String> {
    let feeds = bank.incoming.get(&strip.track)?;
    let &(source, slot) = feeds.first()?;
    let name = track_label(&strip.sources, source).unwrap_or("Missing source");
    Some(format!("{} in · {} ← {name}", feeds.len(), tap(slot)))
}

pub(super) fn trigger(
    s: &Studio,
    strip: &RoutingStrip,
    bank: &bank::Projection,
    width: f32,
    t: Tokens,
) -> El {
    let owner = Owner::new(s, strip);
    let name = track_label(&strip.sources, strip.track).unwrap_or("Channel");
    let count = strip.sends.len();
    let index = match s.mix.control_row {
        MixerControlRow::Send(i) if i < count => i,
        _ => 0,
    };
    let summary = if let Some(&slot) = strip.sends.get(index) {
        let noun = if count == 1 { "send" } else { "sends" };
        format!("{count} {noun} · {}", destination(strip, slot))
    } else if let Some(feed) = incoming(strip, bank) {
        feed
    } else if track_label(&strip.destinations, strip.track).is_some() {
        "No sends in · select a source, then R → + Send".into()
    } else {
        "+ Send · choose a bus or add a wet return".into()
    };
    let label = format!("Routes (R) · {name} · {summary}");
    let button = el()
        .key("mix-route-open")
        .role("button")
        .label(label.clone())
        .help(label)
        .size(width, 28.)
        .radius(4.)
        .fill(t.raised)
        .hover_fill(t.accent.alpha(0.12))
        .child(
            text(format!("Routes · R   /   {name}"))
                .font(MICRO)
                .color(t.secondary)
                .w(width - 12.)
                .truncate_fade()
                .absolute(6., 1.),
        )
        .child(
            text(summary)
                .key("mix-route-summary")
                .font(SMALL_NUMBER)
                .color(t.accent)
                .w(width - 12.)
                .truncate_fade()
                .absolute(6., 13.),
        );
    t.interactive_roving(button)
        .focusable(false)
        .on_press(move |s: &mut Studio, tx: &mut Tx| {
            if owner.current(s) {
                open(s, tx);
            }
        })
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
    let owner = Owner::new(s, strip);
    open_routing_popup(s, RoutingPopup::Routes(owner), tx);
    if !strip.sends.is_empty() {
        tx.focus("mix-route-edit-0", false);
    } else if strip.destinations.is_empty() {
        tx.focus("mix-route-reverb", false);
    } else {
        tx.focus("mix-route-add", false);
    }
}

fn review(s: &mut Studio, owner: Owner, index: usize, wet: Option<ReturnKind>, tx: &mut Tx) {
    if s.mix.popup != Some(RoutingPopup::Routes(owner)) || !owner.current(s) {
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
    let name = track_label(&strip.sources, owner.track).unwrap_or("Channel");
    let output = strip.output.map_or("Master", |id| {
        track_label(&strip.sources, id).unwrap_or("Missing bus")
    });
    let title = format!("{name}   /   Out → {output}");
    let width = (w - 12.).clamp(216., 392.);
    let inner = width - 20.;
    let mut body = el().key(format!(
        "mix-route-owner-{}-{}-{}",
        owner.session, owner.revision, owner.track
    ));
    let mut y = 0.;
    if let Some(feeds) = incoming(strip, &bank) {
        body = body.child(
            text(feeds.clone())
                .font(SMALL_NUMBER)
                .color(t.secondary)
                .help_when_truncated(feeds)
                .w(inner)
                .truncate_fade()
                .absolute(0., y),
        );
        y += 19.;
    }
    for (i, &slot) in strip.sends.iter().enumerate() {
        let label = format!("{}. {}", i + 1, destination(strip, slot));
        let face = el()
            .key(format!("mix-route-edit-{i}"))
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
                    .font(SMALL_NUMBER)
                    .color(t.text)
                    .w(inner - 12.)
                    .truncate_fade()
                    .absolute(6., 5.),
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
            body = body.child(
                route_text_button(
                    "mix-route-add".into(),
                    format!("Choose a bus for {name}"),
                    "+ Send · choose a bus",
                    false,
                    [inner, 24.],
                    "Choose a tap, then confirm a destination.".into(),
                    t,
                )
                .on_press(move |s: &mut Studio, tx: &mut Tx| review(s, owner, index, None, tx))
                .absolute(0., y),
            );
            y += 29.;
        }
        let hint = "Add 100% wet return, then confirm send separately";
        body = body.child(
            text(hint)
                .font(MICRO)
                .color(t.secondary)
                .w(inner)
                .truncate_fade()
                .help_when_truncated(hint)
                .absolute(0., y + 3.),
        );
        y += 19.;
        let half = (inner - 6.) / 2.;
        for (kind, key, label, x) in [
            (ReturnKind::Reverb, "reverb", "+ Reverb", 0.),
            (ReturnKind::Delay, "delay", "+ Delay", half + 6.),
        ] {
            let help = "Creates a return now. Review Post-fader at -12 dB next; cancel to leave the return unconnected.";
            body = body.child(
                route_text_button(
                    format!("mix-route-{key}"),
                    format!("{label} · {hint}"),
                    label,
                    false,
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
    let height = (y + 40.).min((h - 12.).max(42.));
    popup_frame(width, height, format!("Routes · {title}"), t)
        .child(
            text(title.clone())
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
