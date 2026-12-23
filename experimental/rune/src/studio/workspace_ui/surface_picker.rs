//! Dockable panel catalogue (UIW27): searchable list of host-supplied
//! surfaces with honest status — open/focused are facts, disabled carries
//! the exact reason and cannot be opened through any path. Destination
//! choices (existing group, split sides, float) are host-supplied per
//! surface; the open request is a typed intent carrying the stable typed
//! surface ID plus the chosen destination — the host owns the dock
//! transaction. Search narrows the visible list exactly; keyboard picks
//! the first exact match. Self-contained behind `SurfacePickerHost`.
//! Long catalogues mount a bounded window around the keyboard cursor and
//! disclose how many matches remain above or below.

use crate::design::{CAPTION, Tokens};
use rune::tok::space::S1;
use rune::{Cx, El, Key, col, row, text, text_input};

/// Most rows mounted at once (UIW27). The keyboard window below always
/// contains the cursor; shorter catalogues mount every row unchanged.
pub const MAX_VISIBLE_ROWS: usize = 8;

#[derive(Clone, Debug, PartialEq)]
pub enum SurfaceStatus {
    /// Not currently open — can be opened.
    Closed,
    /// Open but not focused — activating focuses it rather than
    /// duplicating it.
    OpenUnfocused,
    /// Open and focused — already in front.
    OpenFocused,
    /// Cannot be opened, exact host-supplied reason.
    Disabled(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Destination {
    /// Into an existing group as a tab (host-supplied group id).
    ExistingGroup,
    SplitLeft,
    SplitRight,
    SplitTop,
    SplitBottom,
    Float,
}

impl Destination {
    pub fn label(self) -> &'static str {
        match self {
            Destination::ExistingGroup => "existing group",
            Destination::SplitLeft => "split left",
            Destination::SplitRight => "split right",
            Destination::SplitTop => "split top",
            Destination::SplitBottom => "split bottom",
            Destination::Float => "float",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SurfaceEntry {
    /// Stable typed host identifier — never synthesized.
    pub surface_id: String,
    pub title: String,
    pub status: SurfaceStatus,
    /// Destinations the host genuinely supports for this surface.
    pub destinations: Vec<Destination>,
    /// Host-supplied command aliases (UIW37): alternative names the host
    /// genuinely answers to — "Strings", "Plucked", "Compose". Search
    /// matches them exactly like the title; they are never invented.
    pub aliases: Vec<String>,
    /// Host-supplied category for grouping/annotation — display truth.
    pub category: Option<String>,
    /// Host hint: activating focuses an already-open window rather than
    /// creating a new one. Display truth only — the status facts above
    /// remain authoritative.
    pub focuses_existing: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SurfacePickerModel {
    pub key: String,
    pub surfaces: Vec<SurfaceEntry>,
    pub revision: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SurfacePickerUi {
    pub search_edit: rune::TextEdit,
    pub cursor: Option<usize>,
    /// Destination cursor within the cursor row — truthful: indexes the
    /// surface's own supplied destination list.
    pub dest_cursor: usize,
    pub gesture_seq: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SurfacePickerAction {
    /// Search text changed in the edit — reducer-owned truth.
    SearchChanged { picker: String },
    CursorKey { picker: String, dir: i32, revision: u64 },
    /// Move the destination cursor within the cursor row.
    DestKey { picker: String, dir: i32, revision: u64 },
    /// Confirm the cursor entry with a specific destination.
    Confirm { picker: String, destination: Destination, revision: u64 },
    /// Confirm the cursor entry with its currently-keyed destination.
    ConfirmKeyed { picker: String, revision: u64 },
}

#[derive(Clone, Debug, PartialEq)]
pub enum SurfacePickerIntent {
    OpenPanel { picker: String, surface: String, destination: Destination, gesture_id: u64 },
    /// Surface already open: typed focus request instead of a duplicate.
    FocusPanel { picker: String, surface: String, gesture_id: u64 },
}

pub trait SurfacePickerHost {
    fn surface_picker_ui(&self) -> &SurfacePickerUi;
    fn surface_picker_ui_mut(&mut self) -> &mut SurfacePickerUi;
    fn surface_picker_model(&self, key: &str) -> Option<&SurfacePickerModel>;
    fn emit_surface_picker(&mut self, intent: SurfacePickerIntent);
    /// Confirming a surface that is already in front emits no open/focus
    /// intent; hosts may dismiss a transient picker and return focus to
    /// their own invoker. The default leaves the picker open.
    fn surface_picker_already_focused(&mut self) {}
}

/// Exact match rule: case-insensitive substring on the title. Shared by
/// render and keyboard so they cannot disagree.
pub fn matches<'a>(model: &'a SurfacePickerModel, query: &str) -> Vec<&'a SurfaceEntry> {
    let q = query.trim().to_lowercase();
    model.surfaces.iter().filter(|s| {
        q.is_empty()
            || s.title.to_lowercase().contains(&q)
            || s.aliases.iter().any(|a| a.to_lowercase().contains(&q))
            || s.category.as_deref().is_some_and(|c| c.to_lowercase().contains(&q))
    }).collect()
}

pub fn reduce<S: SurfacePickerHost>(s: &mut S, action: SurfacePickerAction) -> Vec<SurfacePickerIntent> {
    match action {
        SurfacePickerAction::SearchChanged { picker } => {
            if s.surface_picker_model(&picker).is_none() {
                return vec![];
            }
            let ui = s.surface_picker_ui_mut();
            ui.cursor = None; // narrowing invalidates the cursor honestly
            ui.dest_cursor = 0;
            vec![]
        }
        SurfacePickerAction::CursorKey { picker, dir, revision } => {
            let Some(model) = s.surface_picker_model(&picker) else { return vec![] };
            if model.revision != revision {
                return vec![];
            }
            let query = s.surface_picker_ui().search_edit.text.clone();
            let n = matches(model, &query).len();
            if n == 0 {
                return vec![];
            }
            let ui = s.surface_picker_ui_mut();
            let next = match ui.cursor {
                None => 0usize,
                Some(c) => (c as i32 + dir).clamp(0, n as i32 - 1) as usize,
            };
            ui.cursor = Some(next);
            ui.dest_cursor = 0; // row change resets the destination cursor
            vec![]
        }
        SurfacePickerAction::DestKey { picker, dir, revision } => {
            let Some(model) = s.surface_picker_model(&picker) else { return vec![] };
            if model.revision != revision {
                return vec![];
            }
            let query = s.surface_picker_ui().search_edit.text.clone();
            let cursor = s.surface_picker_ui().cursor;
            let Some(c) = cursor else { return vec![] };
            let rows = matches(model, &query);
            let Some(entry) = rows.get(c) else { return vec![] };
            let n = entry.destinations.len();
            if n == 0 {
                return vec![];
            }
            let ui = s.surface_picker_ui_mut();
            ui.dest_cursor = ((ui.dest_cursor as i32 + dir).rem_euclid(n as i32)) as usize;
            vec![]
        }
        SurfacePickerAction::ConfirmKeyed { picker, revision } => {
            let destination = {
                let Some(model) = s.surface_picker_model(&picker) else { return vec![] };
                if model.revision != revision {
                    return vec![];
                }
                let query = s.surface_picker_ui().search_edit.text.clone();
                let cursor = s.surface_picker_ui().cursor;
                let dest = s.surface_picker_ui().dest_cursor;
                let Some(c) = cursor else { return vec![] };
                let rows = matches(model, &query);
                let Some(entry) = rows.get(c) else { return vec![] };
                let Some(destination) = entry.destinations.get(dest).copied() else { return vec![] };
                destination
            };
            reduce(s, SurfacePickerAction::Confirm { picker, destination, revision })
        }
        SurfacePickerAction::Confirm { picker, destination, revision } => {
            let Some(model) = s.surface_picker_model(&picker) else { return vec![] };
            if model.revision != revision {
                return vec![];
            }
            let query = s.surface_picker_ui().search_edit.text.clone();
            let cursor = s.surface_picker_ui().cursor;
            let Some(c) = cursor else { return vec![] };
            let rows = matches(model, &query);
            let Some(entry) = rows.get(c) else { return vec![] };
            if !entry.destinations.contains(&destination) {
                return vec![]; // unsupported destination refuses
            }
            let (surface, intent_kind) = match &entry.status {
                SurfaceStatus::Disabled(_) => return vec![],
                SurfaceStatus::Closed | SurfaceStatus::OpenUnfocused => (entry.surface_id.clone(), 0),
                SurfaceStatus::OpenFocused => return vec![], // already in front: nothing to do
            };
            let is_open = matches!(rows[c].status, SurfaceStatus::OpenUnfocused);
            let ui = s.surface_picker_ui_mut();
            ui.gesture_seq += 1;
            let id = ui.gesture_seq;
            let _ = intent_kind;
            vec![if is_open {
                SurfacePickerIntent::FocusPanel { picker, surface, gesture_id: id }
            } else {
                SurfacePickerIntent::OpenPanel { picker, surface, destination, gesture_id: id }
            }]
        }
    }
}

pub fn dispatch_surface_picker<S: SurfacePickerHost>(s: &mut S, action: SurfacePickerAction) {
    for intent in reduce(s, action) {
        s.emit_surface_picker(intent);
    }
}

pub fn view<S: SurfacePickerHost + 'static>(s: &S, _cx: &mut Cx<S>, t: Tokens, model: &SurfacePickerModel) -> El {
    let key = format!("wui-sp-{}", model.key);
    let query = s.surface_picker_ui().search_edit.text.clone();
    let cursor = s.surface_picker_ui().cursor;
    let dest_cursor = s.surface_picker_ui().dest_cursor;
    let rows = matches(model, &query);
    let spkey = model.key.clone();
    let spkey2 = model.key.clone();

    let mut panel = col()
        .key(key.clone())
        .role("group")
        .label("Surface picker")
        .gap(S1)
        .child(
            text_input(&s.surface_picker_ui().search_edit, CAPTION)
                .key(format!("{key}-search"))
                .label("search surfaces")
                .single_line()
                .h(26.0)
                .on_edit(|s: &mut S| &mut s.surface_picker_ui_mut().search_edit)
                .on_input_change(move |s: &mut S, _tx| {
                    dispatch_surface_picker(s, SurfacePickerAction::SearchChanged { picker: spkey.clone() });
                })
                .on_input_key(move |s: &mut S, ev, _tx| {
                    let live = match s.surface_picker_model(&spkey2) {
                        Some(m) => m.revision,
                        None => return false,
                    };
                    match ev.key {
                        Key::Down => {
                            dispatch_surface_picker(s, SurfacePickerAction::CursorKey { picker: spkey2.clone(), dir: 1, revision: live });
                            true
                        }
                        Key::Up => {
                            dispatch_surface_picker(s, SurfacePickerAction::CursorKey { picker: spkey2.clone(), dir: -1, revision: live });
                            true
                        }
                        Key::Right => {
                            dispatch_surface_picker(s, SurfacePickerAction::DestKey { picker: spkey2.clone(), dir: 1, revision: live });
                            true
                        }
                        Key::Left => {
                            dispatch_surface_picker(s, SurfacePickerAction::DestKey { picker: spkey2.clone(), dir: -1, revision: live });
                            true
                        }
                        Key::Enter => {
                            let focused = {
                                let Some(model) = s.surface_picker_model(&spkey2) else {
                                    return false;
                                };
                                let query = s.surface_picker_ui().search_edit.text.clone();
                                let cursor = s.surface_picker_ui().cursor;
                                let rows = matches(model, &query);
                                cursor
                                    .and_then(|c| rows.get(c))
                                    .is_some_and(|e| matches!(&e.status, SurfaceStatus::OpenFocused))
                            };
                            dispatch_surface_picker(s, SurfacePickerAction::ConfirmKeyed { picker: spkey2.clone(), revision: live });
                            if focused {
                                s.surface_picker_already_focused();
                            }
                            true
                        }
                        _ => false,
                    }
                }),
        );

    if rows.is_empty() {
        panel = panel.child(
            text("No surfaces match.")
                .font(CAPTION)
                .color(t.secondary)
                .key(format!("{key}-empty")),
        );
    }

    let total = rows.len();
    let (win_start, win_len) = if total <= MAX_VISIBLE_ROWS {
        (0, total)
    } else {
        let anchor = cursor.unwrap_or(0).min(total - 1);
        let start = anchor
            .saturating_sub(MAX_VISIBLE_ROWS / 2)
            .min(total - MAX_VISIBLE_ROWS);
        (start, MAX_VISIBLE_ROWS)
    };
    if win_start > 0 {
        panel = panel.child(
            text(format!("{win_start} more above · keep typing or use ↑ ↓"))
                .font(CAPTION)
                .color(t.secondary)
                .key(format!("{key}-above")),
        );
    }

    for (i, entry) in rows
        .iter()
        .enumerate()
        .skip(win_start)
        .take(win_len)
    {
        let status = match &entry.status {
            SurfaceStatus::Closed => "closed",
            SurfaceStatus::OpenUnfocused => "open",
            SurfaceStatus::OpenFocused => "focused",
            SurfaceStatus::Disabled(_) => "unavailable",
        };
        let mut label = format!("{} — {status}", entry.title);
        if let SurfaceStatus::Disabled(reason) = &entry.status {
            label = format!("{label}: {reason}");
        }
        // Catalogue truth (UIW37): category annotation and the honest
        // focus-existing hint — "focuses open window" vs creating new.
        if let Some(cat) = &entry.category {
            label = format!("{label} · {cat}");
        }
        if entry.focuses_existing {
            label = format!("{label} · focuses open window");
        }
        if cursor == Some(i) {
            label = format!("› {label}");
        }
        let enabled = !matches!(entry.status, SurfaceStatus::Disabled(_));
        let surface_id = entry.surface_id.clone();
        let pkey_row = model.key.clone();

        let mut rowel = row()
            .key(format!("{key}-row-{}", entry.surface_id))
            .gap(S1)
            .child(
                text(label)
                    .font(CAPTION)
                    .color(if enabled { t.text } else { t.secondary })
                    .key(format!("{key}-label-{i}")),
            );

        // Truthful destination buttons: exactly the supplied destinations,
        // clickable; disabled surfaces get none at all. The keyboard-keyed
        // destination is marked.
        if enabled {
            for (di, dest) in entry.destinations.iter().enumerate() {
                let keyed = cursor == Some(i) && dest_cursor == di;
                let dest = *dest;
                let surface_id2 = surface_id.clone();
                let pkey_d = pkey_row.clone();
                let focused_row = matches!(&entry.status, SurfaceStatus::OpenFocused);
                rowel = rowel.child(
                    row()
                        .key(format!("{key}-dest-{}-{di}", entry.surface_id))
                        .focusable(true)
                        .role("button")
                        .label(format!("{} {}", entry.title, dest.label()))
                        .press_on_return()
                        .child(
                            text(format!("{}{}", if keyed { "›" } else { "" }, dest.label()))
                                .font(CAPTION)
                                .color(if keyed { t.accent } else { t.secondary })
                                .key(format!("{key}-dest-label-{i}-{di}")),
                        )
                        .on_press(move |s: &mut S, _tx: &mut rune::Tx| {
                            let live = match s.surface_picker_model(&pkey_d) {
                                Some(m) => m.revision,
                                None => return,
                            };
                            // Pointer truth: clicking a destination keys the
                            // row+destination, then confirms it.
                            let idx = rows_index_of(s, &pkey_d, &surface_id2);
                            {
                                let ui = s.surface_picker_ui_mut();
                                ui.cursor = Some(idx);
                                ui.dest_cursor = di;
                            }
                            dispatch_surface_picker(s, SurfacePickerAction::Confirm {
                                picker: pkey_d.clone(),
                                destination: dest,
                                revision: live,
                            });
                            if focused_row {
                                s.surface_picker_already_focused();
                            }
                        }),
                );
            }
        }
        panel = panel.child(rowel);
    }
    if win_start + win_len < total {
        panel = panel.child(
            text(format!(
                "{} more below · keep typing or use ↑ ↓",
                total - (win_start + win_len)
            ))
            .font(CAPTION)
            .color(t.secondary)
            .key(format!("{key}-below")),
        );
    }
    panel
}

/// Index of a surface within the current filtered rows — pointer clicks
/// key the exact row the user sees.
fn rows_index_of<S: SurfacePickerHost>(s: &S, picker: &str, surface_id: &str) -> usize {
    let Some(model) = s.surface_picker_model(picker) else { return 0 };
    let query = s.surface_picker_ui().search_edit.text.clone();
    matches(model, &query).iter().position(|e| e.surface_id == surface_id).unwrap_or(0)
}
