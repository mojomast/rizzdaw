//! Return-side navigation into the source's regular, revision-bound picker.
use super::*;

pub(super) const GUIDE: &str = "mix-route-here";
const PAGE: usize = 8;

pub(super) fn key(picking: bool, row: usize) -> String {
    if picking {
        format!("mix-route-source-{row}")
    } else {
        format!("mix-route-feed-{row}")
    }
}

// Structural candidates only. The graph walk belongs to the picker, once for
// the chosen source rather than once per source on every meter frame.
fn candidate(source: &RoutingStrip, target: TrackId) -> bool {
    source.track != target
        && source.output != Some(target)
        && source.sends.len() < v2::MAX_SENDS
        && !source.sends.iter().any(|slot| slot.target == target)
}

fn page(s: &mut Studio, owner: Owner, picking: bool, start: usize, tx: &mut Tx) {
    if !owner.active(s) {
        return;
    }
    let focus = if (owner.picking && !picking)
        || (picking
            && !bank::Projection::for_view(s)
                .routes
                .iter()
                .any(|r| candidate(r, owner.track)))
    {
        GUIDE.into()
    } else {
        key(picking, start)
    };
    present(
        s,
        Owner {
            picking,
            start,
            ..owner
        },
        focus,
        tx,
    );
}

struct Row {
    source: TrackId,
    index: usize,
    saved: Option<SendSlot>,
    binding: sends::Binding,
}

impl Row {
    fn review(&self, s: &mut Studio, owner: Owner, tx: &mut Tx) {
        if !owner.active(s) || owner.picking != self.saved.is_none() {
            return;
        }
        let bank = bank::Projection::for_view(s);
        let Some(source) = bank.route(self.source).filter(|source| {
            self.binding.matches(s, source, self.index)
                && self.index < v2::MAX_SENDS
                && source.sends.get(self.index).copied() == self.saved
                && match self.saved {
                    Some(slot) => slot.target == owner.track,
                    None => {
                        self.index == source.sends.len()
                            && source.permits_send(self.index, owner.track)
                    }
                }
        }) else {
            s.notice = sends::STALE.into();
            return;
        };
        match s.song.ctl.track_locked(self.source) {
            Ok(false) => (),
            Ok(true) => {
                s.notice = "Unlock the source channel to edit this send".into();
                return;
            }
            Err(error) => {
                s.notice = error.to_string();
                return;
            }
        }
        sends::open(s, source, self.index, tx);
        s.mix.sends.from_return = true;
        if owner.picking {
            // Preselect, never confirm. The existing chooser checks upstream
            // graph dependencies, blocked pairs and the live revision again.
            chooser::suggest(s, owner.track, tx);
        }
    }
}

pub(super) fn view(
    s: &Studio,
    owner: Owner,
    bank: &bank::Projection,
    width: f32,
    t: Tokens,
) -> (El, f32) {
    let mut body = el();
    let (action, help) = if owner.picking {
        (
            "← Back to routes",
            "Leave source selection without changing a send",
        )
    } else {
        (
            "+ Send here · choose source",
            "Choose a source, review its tap and confirm this destination",
        )
    };
    body = body.child(
        route_action(
            GUIDE.into(),
            action.into(),
            action,
            [width, 24.],
            help.into(),
            t,
        )
        .on_press(move |s: &mut Studio, tx: &mut Tx| page(s, owner, !owner.picking, 0, tx))
        .absolute(0., 0.),
    );
    let mut y = 28.;
    let mut rows = Vec::with_capacity(PAGE);
    let mut total = 0;
    let mut push = |source: &RoutingStrip, index: usize, saved: Option<SendSlot>| {
        if (owner.start..owner.start + PAGE).contains(&total) {
            rows.push(Row {
                source: source.track,
                index,
                saved,
                binding: sends::Binding::capture(s, source, index),
            });
        }
        total += 1;
    };
    if owner.picking {
        for source in &bank.routes {
            if candidate(source, owner.track) {
                push(source, source.sends.len(), None);
            }
        }
    } else if let Some(feeds) = bank.incoming.get(&owner.track) {
        for feed in feeds {
            if let Some(source) = bank.route(feed.source) {
                push(source, feed.index, Some(feed.slot));
            }
        }
    }
    let count = if total > PAGE {
        format!(
            "{}–{} of {total}",
            owner.start + 1,
            owner.start + rows.len()
        )
    } else {
        total.to_string()
    };
    let heading = if owner.picking && total == 0 {
        "No free source · check outputs and sends".into()
    } else if owner.picking {
        format!("Sources · {count} · review before connecting")
    } else {
        format!("Incoming sends · {count}")
    };
    body = body.child(
        text(heading)
            .key("mix-route-incoming")
            .font(CAPTION)
            .color(t.secondary)
            .w(width)
            .truncate_fade()
            .absolute(0., y),
    );
    y += 19.;
    for (i, row) in rows.into_iter().enumerate() {
        let pos = owner.start + i;
        let Some(source) = bank.route(row.source) else {
            continue;
        };
        let name = identity(s, source);
        let slot = row.index + 1;
        let caption = match row.saved {
            Some(saved) => format!("{name} · Send {slot} · {}", tap(saved)),
            None => format!("{name} · New send {slot}"),
        };
        let label = format!("Review {caption}");
        let id = key(owner.picking, pos);
        let face = el()
            .key(id.clone())
            .role("button")
            .label(label.clone())
            .help(label)
            .size(width, 24.)
            .radius(3.)
            .fill(t.raised)
            .hover_fill(t.accent.alpha(0.15))
            .focus_ring(1., 1., t.accent)
            .child(
                text(caption)
                    .key(format!("{id}-label"))
                    .font(CAPTION)
                    .color(t.text)
                    .w(width - 12.)
                    .truncate_fade()
                    .absolute(6., 4.),
            );
        body = body.child(
            t.interactive(face)
                .press_on_return()
                .on_press(move |s: &mut Studio, tx: &mut Tx| row.review(s, owner, tx))
                .on_key_preview(move |s: &mut Studio, event, tx| {
                    if !owner.active(s) {
                        return false;
                    }
                    let next = match event.key {
                        Key::Up if pos == 0 => {
                            tx.focus(GUIDE, false);
                            tx.scroll_to_y("mix-route-scroll", 0.);
                            return true;
                        }
                        Key::Up => pos - 1,
                        Key::Down => (pos + 1).min(total - 1),
                        Key::PageDown => (pos + PAGE).min(total - 1),
                        Key::PageUp => pos.saturating_sub(PAGE),
                        _ => return false,
                    };
                    let start = next / PAGE * PAGE;
                    let target = key(owner.picking, next);
                    if start != owner.start {
                        present(s, Owner { start, ..owner }, target, tx);
                    } else {
                        tx.focus(target.clone(), false);
                        tx.scroll_into_view_in("mix-route-scroll", target);
                    }
                    true
                })
                .absolute(0., y),
        );
        y += 27.;
    }
    if total > PAGE {
        let half = (width - 6.) / 2.;
        for (id, text, x, start) in [
            ("prev", "Previous", 0., owner.start.checked_sub(PAGE)),
            (
                "next",
                "Next",
                half + 6.,
                (owner.start + PAGE < total).then_some(owner.start + PAGE),
            ),
        ] {
            if let Some(start) = start {
                body = body.child(
                    route_action(
                        format!("mix-route-{id}"),
                        text.into(),
                        text,
                        [half, 24.],
                        format!("{text} page"),
                        t,
                    )
                    .on_press(move |s: &mut Studio, tx: &mut Tx| {
                        page(s, owner, owner.picking, start, tx)
                    })
                    .absolute(x, y),
                );
            }
        }
        y += 28.;
    }
    if !owner.picking {
        body = body.child(
            text("Outgoing sends")
                .font(CAPTION)
                .color(t.secondary)
                .absolute(0., y),
        );
        y += 19.;
    }
    (body.size(width, y), y)
}
