//! UIW109–114. One source is already known from the send row. Keep the
//! chooser generation separate from the document revision: closing and
//! reopening the same slot also retires callbacks from the old popup.
use super::*;
use crate::workspace_ui::route_chooser::{
    MAX_MOUNTED_ROWS, RouteChooserAction as Action, RouteChooserHost, RouteChooserIntent as Intent,
    RouteChooserModel, RouteChooserUi, RouteConnection, RouteEndpoint, dispatch_route_chooser,
};

const SEARCH: &str = "mix-send-search";
const FEEDBACK: &str = "Feedback cycle";
const ROW: f32 = 25.;
const TOP: f32 = 47.;
pub(super) fn height(available: f32) -> f32 {
    TOP + ROW * ((available - TOP) / ROW).floor().clamp(1., 4.)
}

#[derive(Default)]
pub(super) struct State {
    pub ui: RouteChooserUi,
    model: Option<RouteChooserModel>,
    pub(super) generation: u64,
    cursor: Option<usize>,
    retired: TextEdit,
    requested: Option<TrackId>,
}

impl State {
    // Opening an existing send must never prime Enter to silently reroute it
    // to the first bus. A filtered list starts at the first actual match.
    fn reset_cursor(&mut self, tx: &mut Tx) {
        let Some(model) = &self.model else { return };
        self.cursor = match &model.active {
            // Imported projects can retain a dangling send. Keep it unselected
            // until an arrow, search or pointer explicitly picks a replacement.
            Some((_, id)) if self.ui.search.text.trim().is_empty() => model
                .destinations
                .iter()
                .position(|ep| &ep.endpoint_id == id),
            _ => Some(0),
        };
        tx.scroll_to_y(
            scroll_key(model),
            (self.cursor.unwrap_or(0) % MAX_MOUNTED_ROWS) as f32 * ROW,
        );
    }

    pub fn dismiss(&mut self) {
        self.model = None;
        self.requested = None;
        self.ui.pending_source = None;
        self.ui.search.replace_text("");
        self.cursor = None;
    }

    fn pick_source(&mut self) {
        if let Some(model) = &self.model {
            let action = Action::PickSource {
                chooser: model.key.clone(),
                source: model.sources[0].endpoint_id.clone(),
                revision: model.revision,
            };
            dispatch_route_chooser(self, action);
        }
    }
}

impl RouteChooserHost for State {
    fn route_chooser_ui(&self) -> &RouteChooserUi {
        &self.ui
    }
    fn route_chooser_ui_mut(&mut self) -> &mut RouteChooserUi {
        &mut self.ui
    }
    fn route_chooser_model(&self, key: &str) -> Option<&RouteChooserModel> {
        self.model.as_ref().filter(|m| m.key == key)
    }
    fn emit_route_chooser(&mut self, intent: Intent) {
        if let Intent::PairRequested { destination, .. } = intent {
            self.requested = destination.parse().ok();
        }
    }
}

// A new send closes a cycle iff its destination already feeds the source.
// Walk backwards once when opening, including control dependencies the
// mixer strip projection doesn't necessarily expose (e.g. hosted keys).
fn upstream(s: &Studio, source: TrackId) -> Result<HashSet<TrackId>, String> {
    let mut incoming: HashMap<TrackId, Vec<TrackId>> = HashMap::new();
    for track in s.song.doc().tracks() {
        let patch = v2::Patch::read(track)?;
        for dest in patch
            .output
            .into_iter()
            .chain(patch.sends.iter().map(|send| send.target))
        {
            incoming.entry(dest).or_default().push(track.id());
        }
        incoming.entry(track.id()).or_default().extend(
            patch
                .duck_from
                .into_iter()
                .chain(patch.device_keys.iter().map(|key| key.source)),
        );
    }
    let mut visited = HashSet::new();
    let mut pending = vec![source];
    while let Some(id) = pending.pop() {
        if visited.insert(id)
            && let Some(parents) = incoming.get(&id)
        {
            pending.extend_from_slice(parents);
        }
    }
    Ok(visited)
}

fn connection(s: &Studio) -> RouteConnection {
    if s.lost || s.frame.as_ref().is_some_and(|frame| frame.device_lost) {
        RouteConnection::Offline
    } else {
        RouteConnection::Connected
    }
}

pub(super) fn open(s: &mut Studio, strip: &RoutingStrip, index: usize, tx: &mut Tx) {
    s.mix.chooser.dismiss();
    refresh(s, strip, index);
    s.mix.chooser.pick_source();
    s.mix.chooser.reset_cursor(tx);
    tx.focus(SEARCH, false);
}

/// Highlight the newly created return *without* dispatching a selection.
/// The regular chooser still owns pair validation, Enter and cancellation.
pub(super) fn suggest(s: &mut Studio, target: TrackId, tx: &mut Tx) {
    let state = &mut s.mix.chooser;
    let Some(model) = &state.model else { return };
    let id = target.to_string();
    state.cursor = model
        .destinations
        .iter()
        .position(|ep| ep.endpoint_id == id);
    if let Some(i) = state.cursor {
        tx.scroll_to_y(scroll_key(model), (i % MAX_MOUNTED_ROWS) as f32 * ROW);
    }
}

pub(super) fn refresh(s: &mut Studio, strip: &RoutingStrip, index: usize) {
    let Some(owner) = s.song.doc().track(strip.track) else {
        return;
    };
    let source = strip.track.to_string();
    let ancestors = upstream(s, strip.track);
    let mut pair_blocks = Vec::new();
    let destinations = strip
        .destinations
        .iter()
        .map(|(id, name)| {
            let reason = if *id == strip.track {
                Some("Cannot send to self".into())
            } else if strip.output == Some(*id) {
                Some("Already the main output".into())
            } else if let Some((other, _)) = strip
                .sends
                .iter()
                .enumerate()
                .find(|(i, send)| *i != index && send.target == *id)
            {
                Some(format!("Already on send {}", other + 1))
            } else {
                match &ancestors {
                    Ok(ids) if ids.contains(id) => Some(FEEDBACK.into()),
                    Err(_) => Some("Invalid routing graph".into()),
                    _ => None,
                }
            };
            if let Some(reason) = &reason {
                pair_blocks.push((source.clone(), id.to_string(), reason.clone()));
            }
            RouteEndpoint {
                endpoint_id: id.to_string(),
                label: name.clone(),
                unsupported_reason: reason,
                connection: RouteConnection::Connected,
            }
        })
        .collect();
    let active = strip
        .sends
        .get(index)
        .map(|slot| (source.clone(), slot.target.to_string()));
    let endpoint = RouteEndpoint {
        endpoint_id: source,
        label: owner.name().into(),
        unsupported_reason: None,
        connection: connection(s),
    };
    let state = &mut s.mix.chooser;
    state.generation = state.generation.wrapping_add(1);
    let was_pending = state.ui.pending_source.take().is_some();
    state.model = Some(RouteChooserModel {
        key: format!("send-{}-{index}", strip.track),
        sources: vec![endpoint],
        destinations,
        active,
        pair_blocks,
        revision: state.generation,
    });
    if was_pending {
        state.pick_source();
    }
}

pub(super) fn escape(s: &mut Studio, tx: &mut Tx) -> bool {
    let state = &mut s.mix.chooser;
    let Some(model) = &state.model else {
        return false;
    };
    if state.ui.pending_source.is_some() {
        let chooser = model.key.clone();
        dispatch_route_chooser(state, Action::CancelPending { chooser });
    } else if !state.ui.search.text.is_empty() {
        state.ui.search.replace_text("");
        state.reset_cursor(tx);
    } else {
        return false;
    }
    tx.focus(SEARCH, false);
    tx.instant();
    true
}

fn matching<'a>(
    model: &'a RouteChooserModel,
    query: &str,
) -> impl Iterator<Item = &'a RouteEndpoint> {
    let query = query.trim().to_lowercase();
    model
        .destinations
        .iter()
        .filter(move |ep| query.is_empty() || ep.label.to_lowercase().contains(&query))
}

pub(super) fn choose(
    s: &mut Studio,
    address: sends::Address,
    generation: u64,
    destination: TrackId,
    tx: &mut Tx,
) {
    if !s
        .mix
        .sends
        .picker
        .as_ref()
        .is_some_and(|binding| binding.current(s))
    {
        return;
    }
    let blocked = routing_block(s);
    let state = &mut s.mix.chooser;
    let Some(model) = state.model.as_ref().filter(|m| m.revision == generation) else {
        return;
    };
    let destination = destination.to_string();
    let start = state.cursor.unwrap_or(0) / MAX_MOUNTED_ROWS * MAX_MOUNTED_ROWS;
    let Some((row, endpoint)) = matching(model, &state.ui.search.text)
        .skip(start)
        .take(MAX_MOUNTED_ROWS)
        .enumerate()
        .find(|(_, ep)| ep.endpoint_id == destination)
    else {
        return;
    };
    // Pointer users should see the same explanation as keyboard users. A
    // blocked choice never consumes a pending pick or emits a route gesture.
    if endpoint.unsupported_reason.is_some() {
        state.cursor = Some(start + row);
        tx.focus(SEARCH, false);
        tx.instant();
        return;
    }
    if model
        .active
        .as_ref()
        .is_some_and(|(_, id)| id == &destination)
    {
        close_routing_popup(s, tx, true);
        return;
    }
    if let Some(reason) = blocked {
        s.notice = reason.into();
        tx.focus(SEARCH, false);
        return;
    }
    let chooser = model.key.clone();
    let action = if state.ui.pending_source.is_some() {
        Action::PickDestination {
            chooser,
            destination,
            revision: generation,
        }
    } else {
        Action::Pair {
            chooser,
            source: model.sources[0].endpoint_id.clone(),
            destination,
            revision: generation,
        }
    };
    dispatch_route_chooser(state, action);
    if let Some(target) = state.requested.take() {
        sends::picker_edit(s, address, sends::Edit::Destination(target), tx);
    }
}

fn row_key(track: TrackId, index: usize, id: &str) -> String {
    format!("mix-send-choice-{track}-{index}-{id}")
}

fn scroll_key(model: &RouteChooserModel) -> String {
    format!(
        "mix-send-choice-scroll-{}",
        model.key.trim_start_matches("send-")
    )
}

fn key(
    s: &mut Studio,
    event: &rune::KeyEvent,
    address: sends::Address,
    generation: u64,
    tx: &mut Tx,
) -> bool {
    let Some(RoutingPopup::Send { track, index }) = s.mix.popup else {
        return false;
    };
    let state = &mut s.mix.chooser;
    let Some(model) = state.model.as_ref().filter(|m| m.revision == generation) else {
        return false;
    };
    let count = matching(model, &state.ui.search.text).count();
    let last = count.saturating_sub(1);
    let next = match event.key {
        Key::Up => state.cursor.map_or(last, |i| i.saturating_sub(1)),
        Key::Down => state.cursor.map_or(0, |i| (i + 1).min(last)),
        Key::PageUp => state.cursor.unwrap_or(0).saturating_sub(MAX_MOUNTED_ROWS),
        Key::PageDown => state.cursor.map_or(0, |i| (i + MAX_MOUNTED_ROWS).min(last)),
        Key::Enter => {
            let Some(cursor) = state.cursor else {
                return true;
            };
            let target = matching(model, &state.ui.search.text)
                .nth(cursor)
                .and_then(|ep| ep.endpoint_id.parse().ok());
            if let Some(target) = target {
                choose(s, address, generation, target, tx);
            }
            return true;
        }
        Key::Escape => {
            if !escape(s, tx) {
                close_routing_popup(s, tx, true);
            }
            return true;
        }
        _ => return false,
    };
    state.cursor = Some(next);
    if let Some(ep) = matching(model, &state.ui.search.text).nth(next) {
        tx.scroll_into_view_in(scroll_key(model), row_key(track, index, &ep.endpoint_id));
    }
    tx.instant();
    true
}

pub(super) fn view(
    s: &Studio,
    strip: &RoutingStrip,
    index: usize,
    width: f32,
    height: f32,
    t: Tokens,
) -> El {
    let state = &s.mix.chooser;
    let Some(model) = &state.model else {
        return el();
    };
    let generation = model.revision;
    let address = sends::Address::new(strip, index);
    let track = strip.track;
    let query = &state.ui.search.text;
    let count = matching(model, query).count();
    let cursor = state.cursor.unwrap_or(0).min(count.saturating_sub(1));
    let start = cursor / MAX_MOUNTED_ROWS * MAX_MOUNTED_ROWS;
    let status = if connection(s) == RouteConnection::Offline {
        RouteConnection::Offline
    } else if model
        .active
        .as_ref()
        .is_none_or(|(_, id)| !model.destinations.iter().any(|ep| ep.endpoint_id == *id))
    {
        RouteConnection::Disconnected
    } else {
        RouteConnection::Connected
    };
    let (label, color) = match status {
        RouteConnection::Offline => ("Audio offline", t.warning),
        RouteConnection::Disconnected => ("Disconnected", t.secondary),
        RouteConnection::Connected => ("Connected", t.accent),
    };
    let selected_reason = state
        .cursor
        .and_then(|i| matching(model, query).nth(i))
        .and_then(|ep| ep.unsupported_reason.as_deref());
    let summary = if state.cursor.is_none() {
        "Missing bus · choose or remove".into()
    } else if selected_reason == Some(FEEDBACK) {
        "Feeds this track · pick another".into()
    } else if let Some(reason) = selected_reason {
        format!("{reason} · pick another")
    } else if model
        .destinations
        .iter()
        .all(|ep| ep.unsupported_reason.is_some())
    {
        "No compatible bus available".into()
    } else if count > MAX_MOUNTED_ROWS {
        format!(
            "{}–{} of {count} · Pg↓ or search",
            start + 1,
            (start + MAX_MOUNTED_ROWS).min(count)
        )
    } else if state.ui.pending_source.is_some() {
        format!("{count} buses · Esc cancels pick")
    } else {
        format!("{count} buses · ↑↓ Enter")
    };
    let mut search = rune::text_input(&state.ui.search, CAPTION)
        .key(SEARCH)
        .label("Search send destinations")
        .single_line()
        .placeholder("Search buses · ↑↓ and Enter", t.secondary)
        .size(width, 25.)
        .padding(4.)
        .color(t.text)
        .fill(t.background)
        .radius(3.)
        .border(HAIRLINE, t.stroke)
        .focus_ring(1., 1., t.accent)
        .on_edit(move |s: &mut Studio| {
            let state = &mut s.mix.chooser;
            if state.model.is_none() || state.generation != generation {
                return &mut state.retired;
            }
            &mut state.ui.search
        })
        .on_input_change(move |s: &mut Studio, tx| {
            let state = &mut s.mix.chooser;
            if state.model.is_some() && state.generation == generation {
                state.reset_cursor(tx);
            }
        })
        .on_key_preview(move |s: &mut Studio, ev, tx| key(s, ev, address, generation, tx));
    let viewport = height - TOP;
    let mut rows = el()
        .key(format!(
            "mix-send-choices-{track}-{index}-{viewport}-{start}"
        ))
        .role("listbox")
        .label("Send destinations");
    for (row, ep) in matching(model, query)
        .skip(start)
        .take(MAX_MOUNTED_ROWS)
        .enumerate()
    {
        let Ok(target) = ep.endpoint_id.parse::<TrackId>() else {
            continue;
        };
        let active = model
            .active
            .as_ref()
            .is_some_and(|(_, id)| id == &ep.endpoint_id);
        let selected = state.cursor == Some(start + row);
        let id = row_key(track, index, &ep.endpoint_id);
        if selected {
            search = search.active_descendant(id.clone());
        }
        let reason = ep.unsupported_reason.as_deref();
        let suffix = reason.unwrap_or(if active { "Routed" } else { "" });
        let destination = send_choice_label(s, strip, target, &ep.label);
        let mut full = format!("{} → {destination}", model.sources[0].label);
        if !suffix.is_empty() {
            full.push_str(" · ");
            full.push_str(suffix);
            if reason == Some(FEEDBACK) {
                full.push_str(" · This bus already feeds the source. Choose another bus or remove the return path first.");
            }
        }
        let mut face = el()
            .key(id)
            .role("option")
            .label(full.clone())
            .help(full)
            .size(width, ROW - 1.)
            .radius(3.)
            .checked(active)
            .fill(if selected {
                t.accent.alpha(0.14)
            } else {
                t.background.alpha(0.4)
            })
            .border(
                HAIRLINE,
                if selected {
                    t.accent
                } else {
                    t.stroke.alpha(0.5)
                },
            )
            .child(
                text(destination)
                    .font(CAPTION)
                    .color(if reason.is_some() {
                        t.secondary
                    } else {
                        t.text
                    })
                    .w((width
                        - if reason.is_some() {
                            140.
                        } else if active {
                            58.
                        } else {
                            12.
                        })
                    .max(1.))
                    .truncate_fade()
                    .absolute(6., 4.),
            );
        if !suffix.is_empty() {
            face = face.child(
                text(suffix.to_owned())
                    .font(MICRO)
                    .color(if reason.is_some() {
                        t.warning
                    } else {
                        t.accent
                    })
                    .absolute(width - if reason.is_some() { 131. } else { 49. }, 6.),
            );
        }
        face = face
            .hover_fill(if reason.is_some() {
                t.warning.alpha(0.12)
            } else {
                t.accent.alpha(0.22)
            })
            .on_press(move |s: &mut Studio, tx: &mut Tx| {
                choose(s, address, generation, target, tx);
            });
        rows = rows.child(face.absolute(0., row as f32 * ROW));
    }
    if count == 0 {
        rows = rows.child(
            text(if model.destinations.is_empty() {
                "No available buses · add a return"
            } else {
                "No matching destinations"
            })
            .key("mix-send-no-matches")
            .font(CAPTION)
            .color(t.secondary)
            .absolute(4., 6.),
        );
    }
    let content = (count - start).clamp(1, MAX_MOUNTED_ROWS) as f32 * ROW;
    let scroll = scroll_key(model);
    // A dock resize can reduce the viewport without a navigation event.
    // Re-reveal once per size/page change, never on ordinary meter frames.
    rows = rows.on_mount(move |_: &mut Studio, tx| {
        tx.scroll_to_y(scroll.clone(), (cursor - start) as f32 * ROW);
    });
    el().key(format!("wui-rc-{}", model.key))
        .size(width, height)
        .child(
            text(label)
                .key("mix-send-connection")
                .font(MICRO)
                .color(color)
                .absolute(0., 1.),
        )
        .child(
            text(summary)
                .key("mix-send-count")
                .font(MICRO)
                .color(if state.cursor.is_none() || selected_reason.is_some() {
                    t.warning
                } else {
                    t.secondary
                })
                .w((width - 86.).max(1.))
                .truncate_fade()
                .absolute(86., 1.),
        )
        .child(search.absolute(0., 16.))
        .child(
            popup_row_scroll(scroll_key(model), width, viewport, content, rows).absolute(0., TOP),
        )
}

#[test]
fn missing_bus_needs_an_explicit_replacement_before_enter() -> anyhow::Result<()> {
    use rune::{Env, KeyEvent, Runtime};
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/afterglow/Afterglow.rizz.json");
    let mut song = crate::score::Score::load(&path, true)?;
    let source = song.doc().tracks()[0].id();
    let replacement = song.ctl.add_return(ReturnKind::Empty)?;
    let saved = song.ctl.add_return(ReturnKind::Empty)?;
    song.ctl.set_mix_send(source, Some(saved), -8.)?;
    let before = song.doc().clone();
    let mut rt = Runtime::new(
        Studio::new(song),
        |s, _| super::view(s, 1100., 430.),
        (1100., 430.),
        Env::new(true, 1.),
    );
    rt.frame(0.);
    rt.update(move |s, tx| {
        // Simulate the projection of an imported send whose target is absent.
        let mut strip = routing_strip(s, source).unwrap();
        strip.destinations = vec![(replacement, "Replacement".into())].into();
        sends::open(s, &strip, 0, tx);
    });
    rt.frame(0.016);
    let press = |rt: &mut Runtime<Studio>, key: Key| {
        let event = KeyEvent::from(key);
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
    };
    press(&mut rt, Key::Enter);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.mix.chooser.ui.gesture_seq, 0);
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.focused && e.key.as_deref() == Some(SEARCH))
    );
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Enter);
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.focused && e.key.as_deref() == Some("mix-bank"))
    );
    assert_eq!(
        routing_strip(&rt.state, source).unwrap().sends[0].target,
        replacement
    );
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}
