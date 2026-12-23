//! Panel docking drop overlay (UIW21b): PASSIVE snap-preview rendering of
//! host-supplied client-space rectangles — center tab-stacking plus
//! left/right/top/bottom split zones. The host retains pointer capture:
//! this module never intercepts drags, never performs hit testing, never
//! rebuilds the solver and never mutates tabs. The selected target is
//! host-computed truth rendered as supplied. Disabled targets render with
//! their exact supplied reason. Keyboard is the accessible alternative:
//! arrows cycle the host-visible candidate order, Enter and Escape are
//! typed intents guarded by the geometry generation token — a stale
//! generation refuses everything. Self-contained behind `PanelDropHost`.
//!
//! Integration status (U07): Studio does not mount this overlay or reducer.
//! Production Compose docking lives in `studio/workspace/placement.rs` (the
//! keyboard/pointer Move chooser) and `studio/workspace/region.rs` (grip drag
//! and snap preview), both backed by `Compose::preview_drop` and
//! `Compose::placement_preview` from the real workspace solver. Only
//! [`DropZone`] and [`DropZone::label`] are shared for labels; the half-split
//! [`snap_preview`] here is not solver geometry and must not replace it.

use crate::design::{CAPTION, Tokens};
use rune::tok::space::S1;
use rune::{Cx, El, Key, col, row, text};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropZone {
    /// Center: stack as a tab in the existing group.
    Center,
    Left,
    Right,
    Top,
    Bottom,
}

impl DropZone {
    pub fn label(self) -> &'static str {
        match self {
            DropZone::Center => "stack as tab",
            DropZone::Left => "split left",
            DropZone::Right => "split right",
            DropZone::Top => "split top",
            DropZone::Bottom => "split bottom",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropScope {
    /// Drop moves only the dragged panel.
    Panel,
    /// Drop moves the panel's whole group.
    Group,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PanelDropTarget {
    /// Host-supplied stable target identifier.
    pub target_id: String,
    /// Client-space rectangle exactly as the host computed it — the
    /// module renders it verbatim at any nested nonzero offset.
    pub rect: [f32; 4],
    pub zone: DropZone,
    pub scope: DropScope,
    /// Honest incapability with the exact host-supplied reason. `None`
    /// means the target genuinely accepts.
    pub disabled_reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PanelDropModel {
    pub key: String,
    /// Host truth: a panel drag is genuinely in progress.
    pub active: bool,
    pub targets: Vec<PanelDropTarget>,
    /// Host-computed hit-test result — the module never derives it.
    pub selected: Option<String>,
    /// Geometry generation token: increments whenever the rectangle set
    /// changes. Keyboard intents pinned to a stale generation refuse.
    pub generation: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PanelDropUi {
    /// Keyboard candidate cursor, indexing the target list order.
    pub cursor: Option<usize>,
    pub gesture_seq: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PanelDropAction {
    Cycle { overlay: String, dir: i32, generation: u64 },
    Confirm { overlay: String, generation: u64 },
    Cancel { overlay: String, generation: u64 },
}

#[derive(Clone, Debug, PartialEq)]
pub enum PanelDropIntent {
    /// Keyboard commit request for the cursor target — the host owns the
    /// model transaction and may refuse.
    CommitRequested { overlay: String, target: String, generation: u64, gesture_id: u64 },
    CancelRequested { overlay: String, generation: u64, gesture_id: u64 },
}

pub trait PanelDropHost {
    fn panel_drop_ui(&self) -> &PanelDropUi;
    fn panel_drop_ui_mut(&mut self) -> &mut PanelDropUi;
    fn panel_drop_model(&self, key: &str) -> Option<&PanelDropModel>;
    fn emit_panel_drop(&mut self, intent: PanelDropIntent);
}

pub fn reduce<S: PanelDropHost>(s: &mut S, action: PanelDropAction) -> Vec<PanelDropIntent> {
    let (overlay, generation) = match &action {
        PanelDropAction::Cycle { overlay, generation, .. }
        | PanelDropAction::Confirm { overlay, generation }
        | PanelDropAction::Cancel { overlay, generation } => (overlay.clone(), *generation),
    };
    let Some(model) = s.panel_drop_model(&overlay) else { return vec![] };
    if !model.active || model.generation != generation {
        return vec![]; // stale generation or inactive: refuse everything
    }
    let n = model.targets.len();
    match action {
        PanelDropAction::Cycle { dir, .. } => {
            if n == 0 {
                return vec![];
            }
            let ui = s.panel_drop_ui_mut();
            let next = match ui.cursor {
                None => 0usize,
                Some(c) => (c as i32 + dir).rem_euclid(n as i32) as usize,
            };
            ui.cursor = Some(next);
            vec![]
        }
        PanelDropAction::Confirm { .. } => {
            let cursor = s.panel_drop_ui().cursor;
            let Some(c) = cursor else { return vec![] };
            let Some(target) = model.targets.get(c) else { return vec![] };
            if target.disabled_reason.is_some() {
                return vec![]; // disabled targets refuse through every path
            }
            let target_id = target.target_id.clone();
            let ui = s.panel_drop_ui_mut();
            ui.gesture_seq += 1;
            let id = ui.gesture_seq;
            vec![PanelDropIntent::CommitRequested { overlay, target: target_id, generation, gesture_id: id }]
        }
        PanelDropAction::Cancel { .. } => {
            let ui = s.panel_drop_ui_mut();
            ui.gesture_seq += 1;
            let id = ui.gesture_seq;
            ui.cursor = None;
            vec![PanelDropIntent::CancelRequested { overlay, generation, gesture_id: id }]
        }
    }
}

pub fn dispatch_panel_drop<S: PanelDropHost>(s: &mut S, action: PanelDropAction) {
    for intent in reduce(s, action) {
        s.emit_panel_drop(intent);
    }
}

/// Snap-preview rect for a target, in the same client space it was
/// supplied: center targets preview the whole rect (tab stacking keeps
/// the group's frame); split zones preview exactly the half/edge the
/// dropped panel would occupy. Pure geometry — same result for the same
/// input, at any nested nonzero offset.
pub fn snap_preview(target: &PanelDropTarget) -> [f32; 4] {
    let [x, y, w, h] = target.rect;
    match target.zone {
        DropZone::Center => [x, y, w, h],
        DropZone::Left => [x, y, w / 2.0, h],
        DropZone::Right => [x + w / 2.0, y, w / 2.0, h],
        DropZone::Top => [x, y, w, h / 2.0],
        DropZone::Bottom => [x, y + h / 2.0, w, h / 2.0],
    }
}

pub fn view<S: PanelDropHost + 'static>(s: &S, _cx: &mut Cx<S>, t: Tokens, model: &PanelDropModel) -> El {
    let key = format!("wui-pdrop-{}", model.key);
    if !model.active {
        return col().key(format!("{key}-inactive")).w(0.0).h(0.0);
    }
    let generation = model.generation;
    let okey = model.key.clone();
    let cursor = s.panel_drop_ui().cursor;

    let mut list = col()
        .key(key.clone())
        .role("group")
        .label("Panel drop targets")
        .gap(S1)
        .focusable(true)
        .on_key_preview(move |s: &mut S, ev, _tx| {
            let live = match s.panel_drop_model(&okey) {
                Some(m) => m.generation,
                None => return false,
            };
            match ev.key {
                Key::Right | Key::Down => {
                    dispatch_panel_drop(s, PanelDropAction::Cycle { overlay: okey.clone(), dir: 1, generation: live });
                    true
                }
                Key::Left | Key::Up => {
                    dispatch_panel_drop(s, PanelDropAction::Cycle { overlay: okey.clone(), dir: -1, generation: live });
                    true
                }
                Key::Enter => {
                    dispatch_panel_drop(s, PanelDropAction::Confirm { overlay: okey.clone(), generation: live });
                    true
                }
                Key::Escape => {
                    dispatch_panel_drop(s, PanelDropAction::Cancel { overlay: okey.clone(), generation: live });
                    true
                }
                _ => false,
            }
        });

    for (i, target) in model.targets.iter().enumerate() {
        let is_selected = model.selected.as_deref() == Some(&target.target_id);
        let is_cursor = cursor == Some(i);
        let scope = match target.scope {
            DropScope::Panel => "panel",
            DropScope::Group => "group",
        };
        let preview = snap_preview(target);
        let base = format!(
            "{} · {} · {} at [{:.0},{:.0} {:.0}x{:.0}]",
            target.zone.label(),
            scope,
            if is_selected { "selected" } else if is_cursor { "keyed" } else { "target" },
            preview[0], preview[1], preview[2], preview[3],
        );
        let (label, color) = match &target.disabled_reason {
            Some(reason) => (format!("{base} — unavailable: {reason}"), t.secondary),
            None => (base, if is_selected { t.accent } else { t.text }),
        };
        list = list.child(
            row()
                .key(format!("{key}-target-{}", target.target_id))
                .child(
                    text(label)
                        .font(CAPTION)
                        .color(color)
                        .key(format!("{key}-label-{i}")),
                ),
        );
    }
    let _ = generation;
    list
}
