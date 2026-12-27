//! UIW23, mounted only on request. Use the shared reducer, with two virtual
//! lists so the pinned strips are also clickable and keyboard reachable.
use super::*;
use crate::workspace_ui::console_nav::{
    ConsoleNavAction as Action, ConsoleNavHost, ConsoleNavIntent as Intent, ConsoleNavModel,
    ConsoleNavUi, NavChannel, NavKind, dispatch_console_nav,
};

const KEY: &str = "mix-navigator";
const ROW: f32 = 24.;

#[derive(Default)]
pub(super) struct State {
    open: Option<Arc<Snapshot>>,
    revision: u64,
    ui: ConsoleNavUi,
}

impl State {
    pub(super) fn is_open(&self) -> bool {
        self.open.is_some()
    }

    pub(super) fn dismiss(&mut self) {
        self.open = None;
        self.ui.cursor = None;
    }
}

struct Snapshot {
    bank: Arc<bank::Projection>,
    model: ConsoleNavModel,
    // Visible model indices in the exact same order as bank.order.
    rows: Vec<usize>,
    members: HashMap<String, usize>,
}

impl Snapshot {
    fn channel(&self, i: usize) -> &NavChannel {
        &self.model.channels[self.rows[i]]
    }

    fn position(&self, id: &str) -> Option<usize> {
        self.rows
            .iter()
            .position(|&i| self.model.channels[i].id == id)
    }

    fn build(s: &Studio, bank: Arc<bank::Projection>, revision: u64) -> Self {
        let tracks = s.song.doc().tracks();
        let mut channels = Vec::with_capacity(tracks.len() + 1);
        let mut rows = Vec::with_capacity(bank.order.len());
        let mut members = HashMap::new();
        let folded = &s.mix.folded_groups;
        let returns = visit_channels(tracks, folded, |i, parent, hidden| {
            if !hidden {
                rows.push(channels.len());
            }
            let group = parent.map(|id| id.to_string());
            if let Some(id) = &group {
                *members.entry(id.clone()).or_default() += 1;
            }
            channels.push(NavChannel {
                id: tracks[i].id().to_string(),
                label: tracks[i].name().into(),
                kind: NavKind::Channel,
                group,
            });
        });
        for i in returns {
            rows.push(channels.len());
            channels.push(NavChannel {
                id: tracks[i].id().to_string(),
                label: tracks[i].name().into(),
                kind: NavKind::Return,
                group: None,
            });
        }
        rows.push(channels.len());
        channels.push(NavChannel {
            id: MixerStrip::Master.key_part(),
            label: "Master".into(),
            kind: NavKind::Master,
            group: None,
        });
        let model = ConsoleNavModel {
            key: KEY.into(),
            channels,
            folded: folded.iter().map(ToString::to_string).collect(),
            selected: resolve_mixer_cursor(s, &bank.order).map(MixerStrip::key_part),
            revision,
        };
        Self {
            bank,
            model,
            rows,
            members,
        }
    }
}

fn rebuild(s: &mut Studio, cursor: Option<MixerStrip>) {
    let bank = bank::Projection::for_view(s);
    let revision = s.mix.navigator.revision.wrapping_add(1);
    let data = Snapshot::build(s, bank, revision);
    let state = &mut s.mix.navigator;
    state.revision = revision;
    state.ui.cursor = cursor
        .and_then(|strip| data.bank.order.iter().position(|&item| item == strip))
        .or_else(|| {
            data.model
                .selected
                .as_deref()
                .and_then(|id| data.position(id))
        });
    state.open = Some(Arc::new(data));
}

pub(super) fn open(s: &mut Studio, tx: &mut Tx) {
    if s.mix.entry.is_some() || s.mix.routing_entry.is_some() || s.mix.popup.is_some() {
        return;
    }
    rebuild(s, None);
    tx.focus(KEY, false);
    tx.instant();
}

fn close(s: &mut Studio, tx: &mut Tx) {
    s.mix.navigator.dismiss();
    tx.focus("mix-bank", false);
    tx.instant();
}

struct Host<'a> {
    s: &'a mut Studio,
    tx: &'a mut Tx,
}

impl ConsoleNavHost for Host<'_> {
    fn console_nav_ui(&self) -> &ConsoleNavUi {
        &self.s.mix.navigator.ui
    }
    fn console_nav_ui_mut(&mut self) -> &mut ConsoleNavUi {
        &mut self.s.mix.navigator.ui
    }
    fn console_nav_model(&self, key: &str) -> Option<&ConsoleNavModel> {
        let data = self.s.mix.navigator.open.as_ref()?;
        (key == KEY && Arc::ptr_eq(&data.bank, &bank::Projection::for_view(self.s)))
            .then_some(&data.model)
    }
    fn emit_console_nav(&mut self, intent: Intent) {
        let s = &mut *self.s;
        let Some(data) = &s.mix.navigator.open else {
            return;
        };
        match intent {
            Intent::Select { channel, .. } => {
                let Some(i) = data.position(&channel) else {
                    return;
                };
                let strip = data.bank.order[i];
                // The bank owns the real active descendant, never a nav row.
                // Both controls exist even at the smallest strip height.
                s.mix.control_row = if strip == MixerStrip::Master {
                    MixerControlRow::Volume
                } else {
                    MixerControlRow::Select
                };
                s.mix.control_column = 0;
                move_mixer_cursor(s, strip, self.tx);
            }
            // move_mixer_cursor already requested scrolling by stable strip key.
            Intent::Reveal { .. } => close(s, self.tx),
            Intent::GroupFold { group, folded, .. } => {
                let Some(i) = data.position(&group) else {
                    return;
                };
                let MixerStrip::Track(id) = data.bank.order[i] else {
                    return;
                };
                let selected = resolve_mixer_cursor(s, &data.bank.order);
                set_group_fold(s, id, folded);
                let bank = bank::Projection::for_view(s);
                if selected.is_some_and(|strip| !bank.order.contains(&strip)) {
                    // Retain Arrange selection but never leave the grid pointing
                    // at a strip hidden by the new fold.
                    s.mix.cursor = Some(MixerStrip::Track(id));
                    s.mix.control_row = MixerControlRow::Select;
                    s.mix.control_column = 0;
                    self.tx.scroll_into_view(format!("mix-strip-{id}"));
                }
                rebuild(s, Some(MixerStrip::Track(id)));
                self.tx.instant();
            }
        }
    }
}

fn dispatch(s: &mut Studio, tx: &mut Tx, action: Action) {
    dispatch_console_nav(&mut Host { s, tx }, action);
}

fn key(s: &mut Studio, event: &rune::KeyEvent, tx: &mut Tx, revision: u64) -> bool {
    if event.mods.cmd || event.mods.alt || event.mods.ctrl || event.mods.logo {
        return false;
    }
    let state = &s.mix.navigator;
    let Some(data) = &state.open else {
        return false;
    };
    if revision != data.model.revision || !Arc::ptr_eq(&data.bank, &bank::Projection::for_view(s)) {
        return false;
    }
    let i = state.ui.cursor.unwrap_or(0);
    let n = data.bank.channels.len();
    let last = data.rows.len() - 1;
    let channel = data.channel(i);
    match event.key {
        Key::Escape => close(s, tx),
        Key::Enter => {
            let action = if i < n {
                Action::CursorConfirm {
                    nav: KEY.into(),
                    revision,
                }
            } else {
                Action::Select {
                    nav: KEY.into(),
                    channel: channel.id.clone(),
                    revision,
                }
            };
            dispatch(s, tx, action);
        }
        Key::Left | Key::Right => {
            if data.members.contains_key(&channel.id)
                && data.model.folded.contains(&channel.id) == (event.key == Key::Right)
            {
                let group = channel.id.clone();
                dispatch(
                    s,
                    tx,
                    Action::ToggleGroup {
                        nav: KEY.into(),
                        group,
                        revision,
                    },
                );
            }
        }
        Key::Home | Key::End | Key::Up | Key::Down | Key::PageUp | Key::PageDown => {
            let next = match event.key {
                Key::Home => 0,
                Key::End => last,
                Key::Up => i.saturating_sub(1),
                Key::Down => (i + 1).min(last),
                Key::PageUp => i.saturating_sub(8),
                _ => (i + 8).min(last),
            };
            if i < n && next < n {
                dispatch(
                    s,
                    tx,
                    Action::CursorKey {
                        nav: KEY.into(),
                        dir: next as i32 - i as i32,
                        revision,
                    },
                );
            } else {
                // UIW23's channel cursor stops before the pinned section.
                s.mix.navigator.ui.cursor = Some(next);
            }
            tx.instant();
        }
        _ => return false,
    }
    true
}

pub(super) fn shortcut(s: &mut Studio, event: &rune::KeyEvent, tx: &mut Tx) -> bool {
    if event.mods.cmd
        || event.mods.alt
        || event.mods.ctrl
        || event.mods.logo
        || s.mix.entry.is_some()
        || s.mix.routing_entry.is_some()
        || !matches!(&event.key, Key::Text(k) if k.eq_ignore_ascii_case("b"))
    {
        return false;
    }
    open(s, tx);
    true
}

pub(super) fn trigger(t: Tokens) -> El {
    route_text_button("mix-nav-open".into(), "Browse mixer channels (B)".into(),
        "Bank  B", false, [70., 24.],
        "Browse channels, returns and master. B opens from the mixer; arrows navigate and fold groups.".into(), t)
        .focusable(false).on_press(open)
}

fn row_key(ch: &NavChannel) -> String {
    format!("mix-nav-row-{}", ch.id)
}

fn item(data: &Snapshot, i: usize, cursor: usize, w: f32, t: Tokens) -> El {
    let ch = data.channel(i);
    let revision = data.model.revision;
    let selected = data.model.selected.as_deref() == Some(&ch.id);
    let active = cursor == i;
    let channel = ch.id.clone();
    let indent = if ch.group.is_some() { 20. } else { 8. };
    let label = match ch.kind {
        NavKind::Return => format!("Return  /  {}", ch.label),
        _ => ch.label.clone(),
    };
    let members = data.members.get(&ch.id);
    let width = if members.is_some() { w - 94. } else { w };
    let mut line = el()
        .key(row_key(ch))
        .size(w, ROW)
        .role("option")
        .label(label.clone())
        .focus_selected(selected)
        .fill(if active {
            t.accent.alpha(0.18)
        } else {
            Color::TRANSPARENT
        })
        .child(
            el().key(format!("mix-nav-select-{}", ch.id))
                .size(width, ROW)
                .focusable(false)
                .hover_fill(t.text.alpha(0.06))
                .on_press(move |s: &mut Studio, tx: &mut Tx| {
                    dispatch(
                        s,
                        tx,
                        Action::Select {
                            nav: KEY.into(),
                            channel: channel.clone(),
                            revision,
                        },
                    );
                })
                .child(
                    text(label.clone())
                        .font(LABEL)
                        .w(width - indent - 4.)
                        .truncate_fade()
                        .help_when_truncated(label)
                        .color(if selected { t.accent } else { t.text })
                        .absolute(indent, 4.),
                ),
        );
    if let Some(count) = members {
        let group = ch.id.clone();
        let folded = data.model.folded.contains(&group);
        let face = if folded {
            format!("+ {count} hidden")
        } else {
            "− Fold".into()
        };
        line = line.child(
            route_text_button(
                format!("mix-nav-fold-{group}"),
                format!("{}: {face}", ch.label),
                face,
                folded,
                [90., 22.],
                "Left folds a group; Right expands it.".into(),
                t,
            )
            .focusable(false)
            .on_press(move |s: &mut Studio, tx: &mut Tx| {
                dispatch(
                    s,
                    tx,
                    Action::ToggleGroup {
                        nav: KEY.into(),
                        group: group.clone(),
                        revision,
                    },
                );
            })
            .absolute(width, 1.),
        );
    }
    line
}

fn section(data: &Arc<Snapshot>, pinned: bool, cursor: usize, w: f32, h: f32, t: Tokens) -> El {
    let split = data.bank.channels.len();
    let (range, key, label) = if pinned {
        (
            split..data.rows.len(),
            "mix-nav-pinned",
            "Returns and master",
        )
    } else {
        (0..split, "mix-nav-channels", "Channels")
    };
    let selected = range
        .contains(&cursor)
        .then(|| row_key(data.channel(cursor)));
    let start = range.start;
    let keys = data.clone();
    let rows = data.clone();
    let list = rune::col()
        .key(format!("{key}-rows"))
        .w(w)
        .growth(rune::GrowthSpec::default())
        .virtual_rows(
            range.len(),
            ROW,
            move |_: &Studio, i| row_key(keys.channel(start + i)).into(),
            move |_: &Studio, i| item(&rows, start + i, cursor, w, t),
        )
        .reveal_selected(true)
        .virtual_selected_row(selected.as_deref());
    el().key(key)
        .role("group")
        .label(label)
        .size(w, h)
        .scroll(ScrollSpec::default())
        .focusable(false)
        .child(list)
}

pub(super) fn overlay(
    s: &Studio,
    bank: &Arc<bank::Projection>,
    w: f32,
    h: f32,
    top: f32,
    t: Tokens,
) -> Option<El> {
    let state = &s.mix.navigator;
    let data = state.open.as_ref().filter(|d| Arc::ptr_eq(&d.bank, bank))?;
    let cursor = state.ui.cursor?;
    let revision = data.model.revision;
    let width = (w - 2. * t.inset).min(336.);
    let inner = width - 12.;
    // Keep at least one full row in each occupied section, even at 130 pt.
    let slots = (((h - top - 40.) / ROW).floor() as usize).clamp(2, 14);
    let n = bank.channels.len();
    let pins = bank.returns.len() + 1;
    let channels = n.min(slots - pins.min((slots / 3).max(1)));
    let pinned = pins.min(slots - channels);
    let split_y = 28. + channels as f32 * ROW;
    let height = split_y + 10. + pinned as f32 * ROW;
    let mut panel = el().key(KEY).role("listbox")
        .label("Mixer bank. Up and Down browse, Left and Right fold groups, Enter reveals, Escape closes.")
        .size(width, height).fill(t.panel).border(1., t.stroke).radius(6.)
        .focusable(true).focus_ring(1., 1., t.accent).active_descendant(row_key(data.channel(cursor)))
        // Preview-only key handling doesn't make this a Rune press-focus
        // ancestor. Keep the listbox focused on row down so blur doesn't
        // dismiss its snapshot before the fold/select handler runs on up.
        .preserve_focus_on_press(true)
        .on_key_preview(move |s: &mut Studio, ev, tx| key(s, ev, tx, revision))
        .on_focus_change(|s: &mut Studio, focused, _| {
            if !focused { s.mix.navigator.dismiss(); }
        })
        .on_press(|_: &mut Studio, _: &mut Tx| {})
        .child(text("Channel bank").font(LABEL).color(t.text).absolute(10., 6.))
        .child(route_text_button("mix-nav-close".into(), "Close channel bank".into(), "Esc  ×", false,
            [54., 22.], "Return to mixer".into(), t).focusable(false).on_press(close).absolute(width - 60., 3.));
    if channels > 0 {
        panel = panel
            .child(section(data, false, cursor, inner, channels as f32 * ROW, t).absolute(6., 28.));
    }
    panel = panel
        .child(
            el().size(inner, 1.)
                .fill(t.stroke)
                .absolute(6., split_y + 1.),
        )
        .child(
            section(data, true, cursor, inner, pinned as f32 * ROW, t).absolute(6., split_y + 4.),
        );
    Some(
        el().key("mix-nav-layer")
            .size(w, h)
            .absolute(0., 0.)
            .child(
                el().key("mix-nav-scrim")
                    .size(w, h)
                    .absolute(0., 0.)
                    .press_on_down()
                    .on_press(close),
            )
            .child(panel.absolute(w - t.inset - width, top)),
    )
}
